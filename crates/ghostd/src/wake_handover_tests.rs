//! The first words after "Ghost, desktop mode": said in the same breath, or
//! while the wake was read and the microphone changed hands, they reach the
//! desktop's first capture.
use super::*;

/// A capture that hears a constant level, so a played-back frame is told
/// apart from a live one by its first sample.
struct Level(i16);

#[async_trait]
impl MediaIn for Level {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(Audio::new(vec![self.0; 320], 16_000))
    }
}

/// Records the first sample of each frame it is given.
struct Heard(Arc<Mutex<Vec<i16>>>);

#[async_trait]
impl Stage for Heard {
    fn name(&self) -> &'static str {
        "stt"
    }
    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if let Frame::AudioIn(a) = &frame {
            lock(&self.0).push(a.samples[0]);
        }
        out.forward(frame, direction).await;
    }
}

fn listener(heard: Arc<Mutex<Vec<i16>>>) -> WakeListener {
    let tmp = tempfile::tempdir().unwrap();
    let settings = Arc::new(VoiceSettings {
        cache_dir: tmp.path().into(),
        ..VoiceSettings::default()
    });
    WakeListener::new(
        settings,
        Arc::new(move |_| Box::new(Heard(heard.clone()))),
        vec!["hey ghost".into()],
        Arc::new(|| Ok(Box::new(Level(9)))),
        0.0,
        None,
    )
    .with_vad_factory(Arc::new(|_| None))
}

/// The wake's pipeline heard speech end, then three more frames.
async fn heard_after_the_wake(l: &WakeListener) {
    let mut tail = Tail(l.handover.clone());
    let (out, _rx) = Out::capture();
    let frames = [
        Frame::AudioIn(Audio::new(vec![7; 320], 16_000)),
        Frame::VadStopped { stop_secs: 0.2 },
    ]
    .into_iter()
    .chain((1..=3).map(|n| Frame::AudioIn(Audio::new(vec![n; 320], 16_000))));
    for f in frames {
        tail.process(f, Direction::Down, &out).await;
    }
}

#[tokio::test(start_paused = true)]
async fn only_desktop_mode_plays_what_was_heard_after_the_wake() {
    for (remainder, wait, want) in [
        ("desktop mode", Duration::ZERO, &[1, 2, 3][..]),
        ("Start desktop mode.", Duration::ZERO, &[1, 2, 3]),
        // A session, a note or anything else forgets it.
        ("what time is it", Duration::ZERO, &[]),
        // Too old to be the person's first words.
        ("desktop mode", HANDOVER_FOR, &[]),
    ] {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let l = listener(heard.clone());
        heard_after_the_wake(&l).await;
        l.hand_over(&WakeMatch::new("hey ghost", remainder));
        tokio::time::advance(wait).await;
        let (_rx, _partials) = l.commands_with_partials(PartialConfig::default()).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        l.stop().await;
        let got = lock(&heard).clone();
        let played: Vec<i16> = got.iter().copied().take_while(|v| *v != 9).collect();
        assert_eq!(played, want, "{remainder:?} after {wait:?}: {got:?}");
        assert!(
            got.contains(&9),
            "{remainder:?}: the live microphone follows"
        );
        assert!(
            !got.contains(&7),
            "{remainder:?}: never the wake's own words"
        );
    }
}

#[test]
fn the_entry_keeps_a_request_said_in_the_same_breath() {
    use crate::desktop::coordinator::desktop_entry;
    for (words, want) in [
        ("desktop mode", Some("")),
        ("Desktop mode.", Some("")),
        ("Start desktop mode", Some("")),
        (
            "desktop mode. Open the calculator.",
            Some("Open the calculator."),
        ),
        (
            "Desktop mode, open the calculator",
            Some("open the calculator"),
        ),
        ("Hey Ghost, desktop mode open files.", Some("open files.")),
        ("open the desktop mode settings", None),
        ("desktop modelling course", None),
        ("what time is it", None),
    ] {
        assert_eq!(desktop_entry(words).as_deref(), want, "{words:?}");
    }
}

// ---- With real speech, as the rig hears it --------------------------------------

/// A room: 20 ms frames in real time whether or not anyone listens. A
/// capture hears only what is said while it is open, like a microphone.
struct Room(tokio::sync::broadcast::Sender<Vec<i16>>);

struct RoomMic(tokio::sync::broadcast::Receiver<Vec<i16>>);

#[async_trait]
impl MediaIn for RoomMic {
    async fn next_frame(&mut self) -> Option<Audio> {
        loop {
            match self.0.recv().await {
                Ok(samples) => return Some(Audio::new(samples, 16_000)),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }
}

impl Room {
    fn play(&self, script: Vec<i16>) -> JoinHandle<()> {
        let tx = self.0.clone();
        tokio::spawn(async move {
            let mut next = tokio::time::Instant::now();
            for frame in script.chunks(320) {
                next += Duration::from_millis(20);
                tokio::time::sleep_until(next).await;
                let mut f = frame.to_vec();
                f.resize(320, 0);
                let _ = tx.send(f);
            }
        })
    }
}

/// The wake's reading, slowed as on a slower computer: each read starts
/// `by` after speech ended, audio queuing meanwhile as it does behind a
/// slow read (the clean-install VM took about two seconds).
struct Slow {
    stt: Box<dyn Stage>,
    by: Duration,
}

#[async_trait]
impl Stage for Slow {
    fn name(&self) -> &'static str {
        "stt"
    }
    async fn started(&mut self, out: &Out) {
        self.stt.started(out).await;
    }
    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if matches!(frame, Frame::VadStopped { .. }) && direction == Direction::Down {
            tokio::time::sleep(self.by).await;
        }
        self.stt.process(frame, direction, out).await;
    }
    async fn stopped(&mut self) {
        self.stt.stopped().await;
    }
}

fn silence(secs: f64) -> Vec<i16> {
    vec![0; (secs * 16_000.0) as usize]
}

/// "Hey Ghost, desktop mode." then, after a pause, "Open the calculator.",
/// rendered by the test voice and read by Silero and Parakeet. The daemon's
/// part is what it does after a wake: the entry's own words, then desktop
/// mode's first capture. Before the hand-over the request is lost when said
/// within about two seconds; after it, it is heard.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "renders speech with Kokoro and reads it with Silero and Parakeet"]
async fn first_words_after_entering_desktop_mode() {
    let voice = VoiceSettings::from_env().unwrap();
    let parakeet = ghost_infer::Parakeet::load(&voice.parakeet_paths(), voice.stt_threads)
        .unwrap()
        .english_only(voice.stt_english_only);
    let model: ghost_voice::stt::SharedRecognizer = Arc::new(Mutex::new(parakeet));
    let synth: ghost_voice::tts::SharedSynth = Arc::new(Mutex::new(
        ghost_infer::Kokoro::load(&voice.kokoro_paths()).unwrap(),
    ));
    let cache = std::env::var("GHOST_E2E_UTTERANCES")
        .unwrap_or_else(|_| "/tmp/ghost-e2e-utterances".into());
    let speaker = ghost_voice::perf::audio::Voice::new(synth, std::path::Path::new(&cache));
    let wake = speaker.render("Hey Ghost, desktop mode.").unwrap().pcm;
    let request = speaker.render("Open the calculator.").unwrap().pcm;
    // A first read is slow while the model warms; do it before measuring.
    let _ = model
        .lock()
        .unwrap()
        .transcribe(&ghost_infer::audio::to_f32(&request));
    let mut rows = vec![];
    for (slow, delay) in [0.0, 1.5]
        .into_iter()
        .flat_map(|slow| [0.3, 1.0, 2.0, 4.0].map(|d| (slow, d)))
    {
        let mut row = vec![format!("{slow} s"), format!("{delay} s")];
        for handover in [false, true] {
            let (tx, _) = tokio::sync::broadcast::channel(64);
            let room = Room(tx);
            let factory: MediaFactory = {
                let tx = room.0.clone();
                Arc::new(move || Ok(Box::new(RoomMic(tx.subscribe())) as Box<dyn MediaIn>))
            };
            // Only the wake's read is slowed; the desktop's own reads are not.
            let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stt: SttFactory = {
                let model = model.clone();
                Arc::new(move |params| {
                    let stt = Box::new(ghost_voice::stt::ParakeetStt::new(
                        model.clone(),
                        None,
                        params,
                        0.0,
                    )) as Box<dyn Stage>;
                    if builds.fetch_add(1, Ordering::SeqCst) == 0 {
                        Box::new(Slow {
                            stt,
                            by: Duration::from_secs_f64(slow),
                        })
                    } else {
                        stt
                    }
                })
            };
            let l = Arc::new(WakeListener::new(
                Arc::new(voice.clone()),
                stt,
                vec!["hey ghost".into()],
                factory,
                0.9,
                None,
            ));
            if !handover {
                l.without_handover();
            }
            let mut script = silence(0.6);
            script.extend(&wake);
            script.extend(silence(delay));
            script.extend(&request);
            script.extend(silence(5.0));
            let wake_ends = tokio::time::Instant::now()
                + Duration::from_secs_f64(0.6 + wake.len() as f64 / 16_000.0);
            let playing = room.play(script);
            let m = tokio::time::timeout(Duration::from_secs(20), l.wait(None))
                .await
                .expect("the wake was heard");
            let heard = match crate::desktop::coordinator::desktop_entry(&m.remainder) {
                // Before, only the bare entry entered desktop mode.
                Some(rest) if !rest.is_empty() => {
                    if handover {
                        format!("same breath: {rest:?}")
                    } else {
                        "dropped (not an entry)".into()
                    }
                }
                Some(_) => {
                    let opened = wake_ends.elapsed().as_secs_f64();
                    let (mut rx, _) = l.commands_with_partials(PartialConfig::default()).unwrap();
                    let mut got = None;
                    let until = tokio::time::Instant::now() + Duration::from_secs(10);
                    while let Ok(Some(u)) = tokio::time::timeout_at(until, rx.recv()).await {
                        if u.words.to_lowercase().contains("calculator") {
                            got = Some(u.words.to_string());
                            break;
                        }
                    }
                    l.stop().await;
                    match got {
                        Some(w) => {
                            format!("heard {w:?} (capture open {opened:.2} s after the wake)")
                        }
                        None => format!("dropped (capture open {opened:.2} s after the wake)"),
                    }
                }
                None => format!("not an entry: {:?}", m.remainder),
            };
            playing.abort();
            row.push(heard);
        }
        rows.push(row);
    }
    println!("| wake read slowed by | request said after | before | after |\n|---|---|---|---|");
    for r in &rows {
        println!("| {} |", r.join(" | "));
    }
    for r in &rows {
        assert!(
            r[3].starts_with("heard") || r[3].starts_with("same breath"),
            "{r:?}"
        );
    }
}
