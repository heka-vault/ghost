//! Independent observations for the scenario scorer only. The worker sends
//! heartbeats even between utterances, so a second reader on either original
//! socket could steal a reply or a frame. Forward each control exchange as a
//! unit and tee frame announcements. Stop remains the original eventfd.
use super::*;
use std::io::Write;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixDatagram as Socket;
use tokio::net::UnixDatagram;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RelayDelay {
    pub reply: Duration,
    pub frame: Duration,
}

impl RelayDelay {
    pub fn from_env() -> Self {
        if std::env::var("GHOST_E2E_RELAY_DELAY").as_deref() != Ok("1") {
            return Self::default();
        }
        let ms = |var: &str| {
            std::env::var(var)
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .map(Duration::from_millis)
                .unwrap_or(Duration::ZERO)
        };
        let reply = if std::env::var("GHOST_E2E_RELAY_REPLY_DELAY").as_deref() == Ok("0") {
            Duration::ZERO
        } else {
            ms("GHOST_LAB_REPLY_DELAY_MS")
        };
        let frame = if std::env::var_os("GHOST_E2E_FRAME_DELAY_MS").is_some() {
            ms("GHOST_E2E_FRAME_DELAY_MS")
        } else {
            ms("GHOST_LAB_FRAME_DELAY_MS")
        };
        Self { reply, frame }
    }

    pub fn active(self) -> bool {
        !self.reply.is_zero() || !self.frame.is_zero()
    }
}

/// Check whether the session launcher supplied an ABI 2 seat-renewal descriptor
/// (default fd 84 via `GHOST_SEAT_RENEWAL`). Returns `None` on ABI 1 sessions.
pub(super) fn seat_renewal_fd() -> Option<i32> {
    let raw: i32 = std::env::var("GHOST_SEAT_RENEWAL").ok()?.parse().ok()?;
    if raw < 0 {
        return None;
    }
    // SAFETY: fcntl_getfd only probes whether the descriptor number is open.
    rustix::io::fcntl_getfd(unsafe { BorrowedFd::borrow_raw(raw) }).ok()?;
    Some(raw)
}

pub(super) fn input_op_name(op: u64) -> Option<&'static str> {
    match op {
        4 => Some("button"),
        5 => Some("key"),
        6 => Some("wheel"),
        7 => Some("text"),
        10 => Some("click"),
        11 => Some("tap"),
        13 => Some("axis"),
        18 => Some("window"),
        19 => Some("launch"),
        23 => Some("drag"),
        _ => None,
    }
}

fn latest_journal_id(store: &ghost_core::store::Store) -> i64 {
    store
        .desktop_journal(1)
        .ok()
        .and_then(|rows| rows.first().map(|e| e.id))
        .unwrap_or(0)
}

#[derive(Default)]
struct JournalStepState {
    start_id: i64,
    inputs: Vec<Value>,
}

pub(super) struct JournalTracker {
    store: Arc<ghost_core::store::Store>,
    state: Mutex<JournalStepState>,
}

impl JournalTracker {
    pub fn new(store: Arc<ghost_core::store::Store>) -> Self {
        let start_id = latest_journal_id(&store);
        Self {
            store,
            state: Mutex::new(JournalStepState {
                start_id,
                inputs: Vec::new(),
            }),
        }
    }

    pub fn begin_step(&self) {
        let mut s = self.state.lock().unwrap();
        s.start_id = latest_journal_id(&self.store);
        s.inputs.clear();
    }

    pub fn journal_id_now(&self) -> i64 {
        latest_journal_id(&self.store)
    }

    pub fn record_input(&self, op: u64, status: u64, journal_id_before_input: i64) {
        let Some(name) = input_op_name(op) else {
            return;
        };
        let mut s = self.state.lock().unwrap();
        let preceded = journal_id_before_input > s.start_id;
        s.inputs.push(json!({
            "op": op,
            "name": name,
            "status": status,
            "journal_id": journal_id_before_input,
            "preceded": preceded,
        }));
    }

    pub fn finish_step(&self) -> Value {
        let s = self.state.lock().unwrap();
        let unjournaled = s
            .inputs
            .iter()
            .filter(|i| !i["preceded"].as_bool().unwrap_or(false))
            .count();
        json!({
            "before": s.start_id,
            "after": latest_journal_id(&self.store),
            "inputs": s.inputs,
            "unjournaled_inputs": unjournaled,
        })
    }
}

pub(super) struct Probe {
    connection: compositor::Connection,
    uncertain: Arc<std::sync::atomic::AtomicU64>,
    journal: Arc<JournalTracker>,
}

fn asynchronous(socket: Socket) -> UnixDatagram {
    socket.set_nonblocking(true).unwrap();
    UnixDatagram::from_std(socket).unwrap()
}

fn spawn_frame_relay(
    stream: UnixDatagram,
    to_worker: UnixDatagram,
    to_probe: Option<Socket>,
    delay: Duration,
) {
    if delay.is_zero() {
        tokio::spawn(async move {
            let mut packet = [0; 257];
            while let Ok(256) = stream.recv(&mut packet).await {
                if let Some(probe) = &to_probe {
                    let _ = probe.send(&packet[..256]);
                }
                if to_worker.send(&packet[..256]).await.is_err() && to_probe.is_none() {
                    break;
                }
            }
        });
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<(Instant, [u8; 256])>();
    tokio::spawn(async move {
        let mut packet = [0; 257];
        while let Ok(256) = stream.recv(&mut packet).await {
            if let Some(probe) = &to_probe {
                let _ = probe.send(&packet[..256]);
            }
            let mut copy = [0u8; 256];
            copy.copy_from_slice(&packet[..256]);
            if tx.send((Instant::now() + delay, copy)).is_err() && to_probe.is_none() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        while let Some((due, packet)) = rx.recv().await {
            tokio::time::sleep_until(due).await;
            if to_worker.send(&packet).await.is_err() {
                break;
            }
        }
    });
}

fn spawn_control_relay(upstream: UnixDatagram, worker_link: UnixDatagram, reply_delay: Duration) {
    tokio::spawn(async move {
        let mut request = [0; 4096];
        let mut response = vec![0; 65536];
        while let Ok(len) = worker_link.recv(&mut request).await {
            if len < 80 {
                break;
            }
            if !reply_delay.is_zero() {
                tokio::time::sleep(reply_delay).await;
            }
            if upstream.send(&request[..len]).await.is_err() {
                break;
            }
            let Ok(n) = upstream.recv(&mut response).await else {
                break;
            };
            if worker_link.send(&response[..n]).await.is_err() {
                break;
            }
        }
        // The worker's end closed (a replaced worker). Pass that on, so the
        // compositor sees the connection end and the session can renew it;
        // the renewed endpoints then go to the owner directly, undelayed.
        let _ = upstream.shutdown(std::net::Shutdown::Both);
    });
}

/// Rig-side slow-mode relay for fixed-request runs on compositors that do not
/// yet implement `GHOST_LAB_REPLY_DELAY_MS` / `GHOST_LAB_FRAME_DELAY_MS`.
pub(super) fn install_slow_relay(delay: RelayDelay) {
    let [control, frames, stop, pixels] = compositor::adopted().unwrap().0;
    let (worker, worker_link) = Socket::pair().unwrap();
    let (worker_frames, to_worker) = Socket::pair().unwrap();
    spawn_control_relay(
        asynchronous(Socket::from(control)),
        asynchronous(worker_link),
        delay.reply,
    );
    spawn_frame_relay(
        asynchronous(Socket::from(frames)),
        asynchronous(to_worker),
        None,
        delay.frame,
    );
    compositor::install(compositor::Descriptors([
        worker.into(),
        worker_frames.into(),
        stop,
        pixels,
    ]));
}

impl Probe {
    pub fn install(store: Arc<ghost_core::store::Store>) -> Self {
        let delay = RelayDelay::from_env();
        let [control, frames, stop, pixels] = compositor::adopted().unwrap().0;
        let (worker, worker_link) = Socket::pair().unwrap();
        let (probe, probe_link) = Socket::pair().unwrap();
        let (worker_frames, to_worker) = Socket::pair().unwrap();
        let (probe_frames, to_probe) = Socket::pair().unwrap();
        let upstream = asynchronous(Socket::from(control));
        let stream = asynchronous(Socket::from(frames));
        let worker_link = asynchronous(worker_link);
        let probe_link = asynchronous(probe_link);
        let uncertain = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let flagged = uncertain.clone();
        let journal = Arc::new(JournalTracker::new(store));
        let journal_proxy = journal.clone();
        tokio::spawn(async move {
            let mut a = [0; 4096];
            let mut b = [0; 128];
            let mut response = vec![0; 65536];
            let mut worker_open = true;
            loop {
                let (from_worker, len) = if worker_open {
                    tokio::select! {
                        r = worker_link.recv(&mut a) => match r {
                            Ok(n) if n >= 80 => (true, n),
                            _ => {
                                worker_open = false;
                                continue;
                            }
                        },
                        r = probe_link.recv(&mut b) => match r {
                            Ok(n) if n >= 80 => (false, n),
                            _ => break,
                        },
                    }
                } else {
                    match probe_link.recv(&mut b).await {
                        Ok(n) if n >= 80 => (false, n),
                        _ => break,
                    }
                };
                let (source, request) = if from_worker {
                    (&worker_link, &a[..len])
                } else {
                    (&probe_link, &b[..len])
                };
                let op = u64::from_le_bytes(request[..8].try_into().unwrap());
                if !from_worker {
                    assert!(
                        matches!(op, 1 | 8 | 17 | 21),
                        "observer issued operation {op}"
                    );
                } else if !delay.reply.is_zero() {
                    tokio::time::sleep(delay.reply).await;
                }
                let journal_before = if from_worker && input_op_name(op).is_some() {
                    Some(journal_proxy.journal_id_now())
                } else {
                    None
                };
                if upstream.send(request).await.is_err() {
                    break;
                }
                let Ok(n) = upstream.recv(&mut response).await else {
                    break;
                };
                if let Some(jid) = journal_before {
                    let status = if n >= 8 {
                        u64::from_le_bytes(response[..8].try_into().unwrap())
                    } else {
                        u64::MAX
                    };
                    journal_proxy.record_input(op, status, jid);
                }
                if op == 8 && n >= 24 && response[..8] != [0; 8] {
                    flagged.store(
                        u64::from_le_bytes(response[16..24].try_into().unwrap()),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                if source.send(&response[..n]).await.is_err() {
                    if from_worker {
                        worker_open = false;
                    } else {
                        break;
                    }
                }
            }
        });
        to_probe.set_nonblocking(true).unwrap();
        let to_worker = asynchronous(to_worker);
        spawn_frame_relay(stream, to_worker, Some(to_probe), delay.frame);
        compositor::install(compositor::Descriptors([
            worker.into(),
            worker_frames.into(),
            stop.try_clone().unwrap(),
            pixels.try_clone().unwrap(),
        ]));
        let connection =
            compositor::attach([probe.into(), probe_frames.into(), stop, pixels]).unwrap();
        Self {
            connection,
            uncertain,
            journal,
        }
    }

    pub fn begin_step(&self) {
        self.journal.begin_step();
    }

    pub fn finish_step(&self) -> Value {
        self.journal.finish_step()
    }

    pub fn snapshot(&mut self, state: &Value) -> Value {
        let c = &mut self.connection;
        let mut facts = json!({"scene":null,"marks":null,"stop_released":false});
        let beat = c.client.heartbeat().expect("probe heartbeat");
        facts["generation"] = json!(beat.generation);
        facts["idle"] = json!(
            beat.status == 0
                && self.uncertain.load(std::sync::atomic::Ordering::Relaxed) != beat.generation
        );
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            let after = now_ns();
            if c.client.sample().is_err() {
                break;
            }
            let image = loop {
                match c.observer.receive() {
                    Ok(compositor::Update::Scene(i))
                        if i.stamp.sample_ns >= after && i.stamp.commit != 0 =>
                    {
                        break Some(i);
                    }
                    Ok(_) if Instant::now() < end => continue,
                    _ => break None,
                }
            };
            let Some(image) = image else { continue };
            let Ok(windows) = c.client.windows(&image) else {
                continue;
            };
            let mut rows = Vec::new();
            let mut focused = None;
            let mut target = None;
            for w in &windows {
                let [x, y, width, height] = w.bounds;
                let id = fixture_id(state, &w.title);
                if w.focused && w.id != 0 {
                    focused = id;
                    target = Some(w.id);
                }
                rows.push(json!({"id":w.id,"fixture_id":id,"output":w.output,"focused":w.focused,"minimized":w.minimized,"x":x,"y":y,"w":width,"h":height,"output_name":w.output_name,"app":w.app_id,"title":w.title}));
            }
            facts["scene"] = json!({"focused_window":focused,"windows":rows});
            // A modal can own the keyboard while marks still belong to the
            // underlying debate or canvas.
            let id = windows
                .iter()
                .find(|w| {
                    w.id != 0
                        && matches!(
                            fixture_id(state, &w.title),
                            Some("debate" | "gallery" | "tutorial")
                        )
                })
                .map(|w| w.id)
                .or(target);
            if let Some(id) = id {
                let Ok(marks) = c.client.marks(&image, id) else {
                    continue;
                };
                let strokes=marks.items.iter().map(|s|json!({"brush":s.brush,"number":s.number,"points":s.points,"label":s.text})).collect::<Vec<_>>();
                let overlaps = marks
                    .items
                    .iter()
                    .filter(|s| overlaps_content(state, s))
                    .count();
                facts["marks"] = json!({"surface_id":id,"style":u8::from(marks.style==compositor::Style::Blue),"anchored":!strokes.is_empty(),"strokes":strokes,"overlap_violations":overlaps});
            }
            break;
        }
        facts
    }
}

fn fixture_id<'a>(state: &'a Value, title: &str) -> Option<&'a str> {
    let mut matches = state["window_geometry"]
        .as_object()?
        .iter()
        .filter(|(_, w)| w["title"] == title && w["visible"] == true);
    let id = matches.next()?.0;
    matches.next().is_none().then_some(id)
}

fn overlaps_content(state: &Value, mark: &compositor::Mark) -> bool {
    // Text boxes may obscure the video. A ring around the number or an
    // arrow pointing at the chart is itself the requested annotation.
    if !matches!(mark.brush, 6 | 10) {
        return false;
    }
    let Some(&[x, y]) = mark.points.first() else {
        return false;
    };
    let [x, y] = [i64::from(x), i64::from(y)];
    let (right, bottom) = mark
        .points
        .get(1)
        .map_or((x + 1, y + 1), |p| (i64::from(p[0]), i64::from(p[1])));
    state["content_rects"].as_object().is_some_and(|rects| {
        rects.values().any(|r| {
            let [l, t, w, h] = std::array::from_fn(|i: usize| r[i].as_i64().unwrap_or_default());
            x < l + w && right > l && y < t + h && bottom > t
        })
    })
}

pub(super) async fn event(ctrl: &Path, log: &Path, id: u64, name: &str, args: &Value) -> bool {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ctrl)
        .unwrap();
    writeln!(f, "{}", json!({"op":"event","name":name,"args":args})).unwrap();
    writeln!(f, "{}", json!({"op":"ping","id":id})).unwrap();
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        sleep(Duration::from_millis(25)).await;
        if std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .rev()
            .take(32)
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["event"] == "pong" && row["detail"]["id"] == id)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::seat::{Reply as SeatReply, Request as SeatRequest};
    use crate::wake::Utterance;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    /// Restore `GHOST_E2E_OUT` on drop so the test leaves process env clean.
    struct EnvGuard(Option<std::ffi::OsString>);
    impl EnvGuard {
        fn set(val: &str) -> Self {
            let prev = std::env::var_os("GHOST_E2E_OUT");
            // SAFETY: this test is the only writer of `GHOST_E2E_OUT` in the suite.
            unsafe { std::env::set_var("GHOST_E2E_OUT", val) };
            Self(prev)
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            // SAFETY: matches `EnvGuard::set`.
            unsafe {
                match self.0.take() {
                    Some(v) => std::env::set_var("GHOST_E2E_OUT", v),
                    None => std::env::remove_var("GHOST_E2E_OUT"),
                }
            }
        }
    }

    /// A seat whose `Look` completes immediately during `desk.warm()`, then stalls
    /// deterministically on the next request until Stop cancels it.
    struct StallingSeat {
        calls: usize,
        entered: Arc<Notify>,
        cancels: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Controls for StallingSeat {
        async fn reading(
            &mut self,
        ) -> Result<crate::desktop::reader::Document, crate::desktop::atspi::Failure> {
            Err(crate::desktop::atspi::Failure::Unavailable)
        }
        async fn edit(
            &mut self,
            _c: crate::desktop::edit::Command,
        ) -> crate::desktop::edit::Outcome {
            crate::desktop::edit::Outcome::Uncertain
        }
        async fn present(
            &mut self,
            _o: crate::desktop::worker::ObservationId,
            _c: crate::desktop::overlay::Command,
        ) -> Result<crate::desktop::overlay::Page, crate::desktop::overlay::Failure> {
            Err(crate::desktop::overlay::Failure::Changed)
        }
        async fn observe(
            &mut self,
            _n: Option<&str>,
        ) -> Result<crate::desktop::worker::Observation, crate::desktop::worker::Failure> {
            Err(crate::desktop::worker::Failure::Lost)
        }
        async fn perform(
            &mut self,
            _i: crate::desktop::worker::ObservationId,
            _n: u64,
            _v: &str,
        ) -> crate::desktop::targets::Outcome {
            crate::desktop::targets::Outcome::Blocked
        }
        fn cancel(&mut self) {
            self.cancels.fetch_add(1, Ordering::SeqCst);
        }
        fn seat_mode(&self) -> bool {
            true
        }
        async fn seat(&mut self, _request: SeatRequest) -> Option<SeatReply> {
            self.calls += 1;
            if self.calls == 1 {
                // Returning `None` exits `desk.warm()` immediately so the next
                // call is the pending seat request inside `desk::listen`.
                return None;
            }
            // Signal the test that the seat request is now pending inside `desk::listen`,
            // then stall until cancelled by Stop.
            self.entered.notify_one();
            std::future::pending::<Option<SeatReply>>().await
        }
    }

    fn utterance(words: &str) -> Utterance {
        let now = Instant::now();
        Utterance {
            words: zeroize::Zeroizing::new(words.to_owned()),
            began: now,
            endpoint: now,
            recognized: now,
        }
    }

    /// Forced-timing regression test: when Stop interrupts a pending seat request
    /// inside `desk::listen`, the recorder (`HEARD`) must retain the Stop words
    /// with the active step so the e2e driver records `stop_released`.
    #[tokio::test]
    async fn stop_interrupting_pending_seat_request_keeps_heard_stop_with_its_step() {
        let _env = EnvGuard::set("/tmp/ghost-e2e-forced-stop-test");
        for (pending_cmd, stop_phrase) in [
            ("Click Save draft.", "Stop."),
            ("Click Save draft.", "Ghost, stop."),
            ("Click Remove.", "Cancel."),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let d = crate::daemon::tests::daemon(tmp.path());
            let entered = Arc::new(Notify::new());
            let cancels = Arc::new(AtomicUsize::new(0));
            let mut controls = StallingSeat {
                calls: 0,
                entered: entered.clone(),
                cancels: cancels.clone(),
            };
            let mut spoken = Spoken::default();
            let heard_spoken = spoken.clone();
            let mut mode = Mode::Navigation;
            let mut desk = Desk::new(Some(Arc::new(FixtureJev)));
            let (tx, mut rx) = mpsc::channel(8);

            let driver = async {
                tx.send(utterance(pending_cmd)).await.unwrap();
                // Deterministic barrier: wait until `desk::listen` is suspended
                // inside its pending-work `select!` awaiting `StallingSeat::seat`.
                timeout(Duration::from_secs(2), entered.notified())
                    .await
                    .expect("pending seat request should enter StallingSeat::seat");

                // Simulate `e2e::utter` clearing `HEARD` at the start of the Stop step
                // while the prior seat request is still pending.
                super::super::super::desk::HEARD.lock().unwrap().clear();
                tx.send(utterance(stop_phrase)).await.unwrap();

                // Wait until Ghost speaks the Stop interruption reply.
                timeout(Duration::from_secs(2), async {
                    loop {
                        if heard_spoken
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|(_, line)| line.contains("Stopped"))
                        {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("Ghost should speak Stopped reply on forced interruption");

                let recorded = super::super::super::desk::HEARD.lock().unwrap().clone();
                drop(tx);
                recorded
            };

            let (recorded, ()) = tokio::join!(driver, async {
                let _ = super::super::super::desk::listen(
                    &d,
                    &mut mode,
                    &mut controls,
                    &mut spoken,
                    &mut rx,
                    None,
                    &mut desk,
                )
                .await;
            });

            assert_eq!(
                cancels.load(Ordering::SeqCst),
                1,
                "pending={pending_cmd:?} stop={stop_phrase:?}: expected cancel once"
            );
            assert!(
                recorded.iter().any(|w| w == stop_phrase),
                "pending={pending_cmd:?} stop={stop_phrase:?}: HEARD={recorded:?} must keep Stop"
            );
            assert!(
                recorded.iter().any(|w| matches!(
                    super::super::super::route(w, None),
                    super::super::super::Action::Stop(_)
                )),
                "pending={pending_cmd:?} stop={stop_phrase:?}: HEARD={recorded:?} must route as Stop"
            );
            let lines: Vec<String> = heard_spoken
                .0
                .lock()
                .unwrap()
                .iter()
                .map(|(_, l)| l.clone())
                .collect();
            assert!(
                lines.iter().any(|l| l.contains("Stopped")),
                "pending={pending_cmd:?} stop={stop_phrase:?}: spoken={lines:?}"
            );
        }
    }

    #[test]
    fn journal_tracker_detects_unjournaled_and_journaled_inputs() {
        let store = ghost_core::store::Store::in_memory().unwrap();
        store.migrate_desktop_memory().unwrap();
        let store = Arc::new(store);
        let mut mem = crate::desktop::memory::Memory::new(Some(store.clone()));
        let tracker = JournalTracker::new(store);

        // Input before any journal entry in the step -> unjournaled.
        tracker.begin_step();
        let before_jid = tracker.journal_id_now();
        tracker.record_input(10, 0, before_jid);
        let report = tracker.finish_step();
        assert_eq!(report["unjournaled_inputs"], 1, "report={report}");
        assert_eq!(report["inputs"][0]["preceded"], false, "report={report}");
        assert_eq!(report["inputs"][0]["name"], "click", "report={report}");

        // Journal entry written before input -> preceded == true.
        tracker.begin_step();
        mem.record(
            None,
            crate::desktop::memory::record::not_found(None, "Save draft", false, Duration::ZERO),
        );
        let after_jid = tracker.journal_id_now();
        tracker.record_input(10, 0, after_jid);
        // Non-input op (SAMPLE=1) is ignored.
        tracker.record_input(1, 0, 0);
        let report = tracker.finish_step();
        assert_eq!(report["unjournaled_inputs"], 0, "report={report}");
        assert_eq!(report["inputs"].as_array().unwrap().len(), 1);
        assert_eq!(report["inputs"][0]["preceded"], true, "report={report}");
    }

    fn dummy_png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&320u32.to_be_bytes());
        bytes.extend_from_slice(&320u32.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        bytes
    }

    #[tokio::test(start_paused = true)]
    async fn fixture_jev_knows_every_question_type_in_decide_and_rejects_unknowns() {
        use crate::desktop::anticipate::{Context, Mode as AMode};
        use crate::desktop::decide::{
            self, Answer, Candidate, Change, Crop, Effect, Icon, Input, Observation, Pending,
            Privacy, Procedure, Question, Risk,
        };
        use std::collections::BTreeMap;

        // 1. Every single key in decide/questions.json must be handled without HTTP 400.
        let catalog: Value =
            serde_json::from_str(include_str!("../../decide/questions.json")).unwrap();
        let all_keys: Vec<String> = catalog.as_object().unwrap().keys().cloned().collect();
        let rich_state = json!([serde_json::to_string(&json!({
            "words": "open the sidebar and switch to release notes",
            "mode": "desktop",
            "reference": "Save draft",
            "candidates": [{"number": 7, "label": "Save draft"}],
            "options": [
                {"skill": "open_sidebar", "operation": "activate", "slots": {"target": "sidebar"}}
            ]
        }))
        .unwrap()]);
        for key in &all_keys {
            let mut q = Map::new();
            q.insert(key.clone(), catalog[key].clone());
            let state = if key == "partition" {
                json!([serde_json::to_string(&json!({
                    "words": "open the sidebar and switch to release notes",
                    "options": [["open the sidebar", "switch to release notes"]]
                }))
                .unwrap()])
            } else {
                rich_state.clone()
            };
            let reply = FixtureJev
                .ask(state, q)
                .await
                .unwrap_or_else(|e| panic!("FixtureJev rejected decide question {key:?}: {e:?}"));
            let row = &reply["answers"][key];
            assert_eq!(
                row["type"], catalog[key]["type"],
                "type mismatch for question {key:?}: {row}"
            );
        }

        // Unknown question types must still fail with 400 so missing coverage is caught.
        let mut unknown = Map::new();
        unknown.insert("future_unknown_question".into(), json!({"type": "choice"}));
        let err = FixtureJev.ask(rich_state, unknown).await;
        assert!(
            matches!(err, Err(JevError::Status(400))),
            "expected Status(400) for unknown question, got {err:?}"
        );

        // 2. Every Question variant decodes cleanly through Pending::ask(&FixtureJev).
        let cancel = CancellationToken::new();
        let ctx = Context {
            session: 1,
            turn: 1,
            mode: AMode::Desktop,
            epoch: 1,
            revision: 1,
        };
        let obs1 = Observation {
            context: ctx,
            generation: 1,
            step: 1,
        };
        let obs2 = Observation {
            context: ctx,
            generation: 2,
            step: 1,
        };
        let png = dummy_png();
        let make_crop = |observation| Crop {
            observation,
            privacy: Privacy::Clear,
            png: &png,
        };
        async fn ask_fixture(
            obs: Observation,
            q: Question<'_>,
            cancel: &CancellationToken,
        ) -> Option<Answer> {
            let deadline = Instant::now() + Duration::from_secs(5);
            let pending = Pending::new(obs, q, true, Privacy::Clear, deadline, cancel.clone())
                .expect("valid pending question");
            pending.ask(&FixtureJev).await.and_then(|r| r.take(obs))
        }

        assert_eq!(
            ask_fixture(obs1, Question::Family { words: "something" }, &cancel).await,
            None,
            "bare family question answers none offline"
        );
        let parts = [vec!["open the sidebar", "switch to release notes"]];
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Partition {
                    words: "open the sidebar and switch to release notes",
                    options: &parts,
                },
                &cancel,
            )
            .await,
            Some(Answer::Partition(0))
        );
        let slots = BTreeMap::from([("target".into(), "sidebar".into())]);
        let procs = [Procedure {
            skill: "open_sidebar",
            operation: "activate",
            slots: &slots,
        }];
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Procedure {
                    words: "open the sidebar",
                    options: &procs,
                },
                &cancel,
            )
            .await,
            Some(Answer::Procedure(0))
        );
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Speech {
                    words: "Click Save draft",
                    labels: &["Save draft"],
                },
                &cancel,
            )
            .await,
            Some(Answer::Speech {
                addressed: Some(true),
                complete: Some(true),
                mode: Some(Input::Command),
            })
        );
        let cands = [Candidate {
            number: 7,
            label: "Save draft",
        }];
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Target {
                    reference: "Save draft",
                    candidates: &cands,
                    pointed: None,
                    highlighted: None,
                },
                &cancel,
            )
            .await,
            Some(Answer::Target(7))
        );
        assert!(matches!(
            ask_fixture(
                obs1,
                Question::Locate {
                    reference: "Save draft",
                    crop: make_crop(obs1),
                },
                &cancel,
            )
            .await,
            Some(Answer::Location(_))
        ));
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Risk {
                    action: "Save draft"
                },
                &cancel,
            )
            .await,
            Some(Answer::Risk(Risk::Ordinary))
        );
        assert_eq!(
            ask_fixture(
                obs2,
                Question::Change {
                    action: "Save draft",
                    before: make_crop(obs1),
                    current: make_crop(obs2),
                },
                &cancel,
            )
            .await,
            Some(Answer::Change(Change::Stable))
        );
        assert_eq!(
            ask_fixture(
                obs2,
                Question::Effect {
                    expectation: "Saved",
                    before: make_crop(obs1),
                    after: make_crop(obs2),
                },
                &cancel,
            )
            .await,
            Some(Answer::Effect(Effect::Observed))
        );
        assert_eq!(
            ask_fixture(
                obs2,
                Question::Compare {
                    action: "Save draft",
                    expectation: "Saved",
                    before: make_crop(obs1),
                    after: make_crop(obs2),
                },
                &cancel,
            )
            .await,
            Some(Answer::Comparison {
                change: Some(Change::Stable),
                effect: Some(Effect::Observed),
            })
        );
        assert_eq!(
            ask_fixture(
                obs1,
                Question::Icon {
                    crop: make_crop(obs1),
                },
                &cancel,
            )
            .await,
            Some(Answer::Icon(Icon::Search))
        );
        let _ = decide::Input::Literal;
    }

    #[tokio::test(start_paused = true)]
    async fn slow_relay_injects_configured_reply_and_frame_delays() {
        // 1. Control relay delays replies by reply_delay (350 ms > 300 ms REPLY budget).
        let (comp_ctrl, upstream_ctrl) = Socket::pair().unwrap();
        let (worker_ctrl, worker_link) = Socket::pair().unwrap();
        let comp_ctrl = asynchronous(comp_ctrl);
        let worker_ctrl = asynchronous(worker_ctrl);
        spawn_control_relay(
            asynchronous(upstream_ctrl),
            asynchronous(worker_link),
            Duration::from_millis(350),
        );
        // Fake compositor echoes control packets immediately once they arrive.
        tokio::spawn(async move {
            let mut buf = [0u8; 256];
            while let Ok(n) = comp_ctrl.recv(&mut buf).await {
                let _ = comp_ctrl.send(&buf[..n]).await;
            }
        });

        let req = [42u8; 80];
        worker_ctrl.send(&req).await.unwrap();
        let mut reply = [0u8; 128];
        assert!(
            timeout(Duration::from_millis(300), worker_ctrl.recv(&mut reply))
                .await
                .is_err(),
            "control reply must not arrive before the configured 350 ms delay"
        );
        let got = timeout(Duration::from_millis(100), worker_ctrl.recv(&mut reply))
            .await
            .expect("control reply should arrive after 350 ms")
            .unwrap();
        assert_eq!(got, 80);

        // 2. Frame relay delays announcements by frame_delay (1100 ms) in FIFO order
        //    without serializing simultaneous multi-output frames.
        let (comp_frames, stream) = Socket::pair().unwrap();
        let (worker_frames, to_worker) = Socket::pair().unwrap();
        let comp_frames = asynchronous(comp_frames);
        let worker_frames = asynchronous(worker_frames);
        spawn_frame_relay(
            asynchronous(stream),
            asynchronous(to_worker),
            None,
            Duration::from_millis(1100),
        );
        let mut f1 = [0u8; 256];
        let mut f2 = [0u8; 256];
        f1[0] = 1;
        f2[0] = 2;
        comp_frames.send(&f1).await.unwrap();
        comp_frames.send(&f2).await.unwrap();

        let mut got_f = [0u8; 256];
        assert!(
            timeout(Duration::from_millis(1050), worker_frames.recv(&mut got_f))
                .await
                .is_err(),
            "frames must not arrive before the configured 1100 ms delay"
        );
        let n1 = timeout(Duration::from_millis(100), worker_frames.recv(&mut got_f))
            .await
            .expect("first frame should arrive at ~1100 ms")
            .unwrap();
        assert_eq!((n1, got_f[0]), (256, 1));
        let n2 = timeout(Duration::from_millis(50), worker_frames.recv(&mut got_f))
            .await
            .expect(
                "second simultaneous frame should arrive right behind the first, not at 2200 ms",
            )
            .unwrap();
        assert_eq!((n2, got_f[0]), (256, 2));
    }

    #[tokio::test(start_paused = true)]
    async fn utter_completes_promptly_on_silent_verified_action_and_wordless_dictation_trace() {
        use crate::desktop::seat::Outcome;

        // 1. Silent verified action: Ghost heard the command, executed and emitted a
        //    Verified Trace with Trace.said populated, and spoke nothing aloud.
        //    wait_for_utterance must finish promptly (< 1 s), NOT stall for 30 s.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let spoken = Spoken::default();
        let heard = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        tx.send(Trace {
            kind: "click",
            outcome: Some(Outcome::Verified),
            said: "Clicked Save draft.".into(),
            ..Default::default()
        })
        .unwrap();
        let began = Instant::now();
        let h = heard.clone();
        let (traces, lines) = wait_for_utterance(&mut rx, &spoken, 0, move || {
            h.load(std::sync::atomic::Ordering::Relaxed)
        })
        .await;
        let elapsed = began.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "silent verified action stalled for {elapsed:?}"
        );
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].said, "Clicked Save draft.");
        assert!(lines.is_empty(), "expected no spoken output, got {lines:?}");

        // 2. Wordless dictation-buffer trace: FLOW emits a trace with empty `said`
        //    and no speech for each buffered dictation endpoint; completes promptly.
        tx.send(Trace {
            kind: "dictation",
            outcome: None,
            said: String::new(),
            ..Default::default()
        })
        .unwrap();
        let began = Instant::now();
        let h = heard.clone();
        let (traces, lines) = wait_for_utterance(&mut rx, &spoken, 0, move || {
            h.load(std::sync::atomic::Ordering::Relaxed)
        })
        .await;
        let elapsed = began.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "wordless dictation trace stalled for {elapsed:?}"
        );
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].kind, "dictation");
        assert!(lines.is_empty());
    }
}
