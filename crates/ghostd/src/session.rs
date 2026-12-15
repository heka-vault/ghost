//! One session, from wake to end (`Daemon._conversation`): the line it opens in, the
//! first utterance, the typed turn, the chime and ducking around it, the record, and the
//! phone's helpers beside the media (ADR 0016).
//!
//! With a phone the audio is the phone's: no ducking, no desk chime, the thinking sound in
//! its track, and the session's events go to it over RTVI. `start_in` is the agent the
//! session opens in: Ghost, or the one the phone called directly. With `raised` Ghost
//! started it (ADR 0032): it greets with the operator's phrase, the items wait in the
//! context, and a reply within the window is the acknowledgment; silence ends it with
//! nothing kept.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::future::BoxFuture;
use ghost_api::models::{SessionOrigin, TurnRole, TurnVia};
use ghost_api::{Phase, status_snapshot};
use ghost_core::conversations::{GHOST, Profile};
use ghost_core::routes::{Delivery, SpokenDigest};
use ghost_core::source::EventKind;
use ghost_infer::wake::parse_phrases;
use ghost_rtc::{ClientMessage, Link, Media as RtcMedia, Outbound};
use ghost_voice::conversation::OnSwitch;
use ghost_voice::intercept::SessionAction;
use ghost_voice::level::OnLevel;
use ghost_voice::pipeline::{GhostSession, Greeting, SessionHooks, SessionParams, build_session};
use ghost_voice::tap::{OnPhase, OnTurn, SessionPhase};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

use crate::daemon::{Daemon, DeskMediaRequest, Heard, PendingPhone, SessionStart, lock};
use crate::phone::routes::{
    PHONE_CONNECT_SECS, PHONE_GREETING_LEAD_SECS, PHONE_PING_GRACE_SECS, PHONE_READY_SECS,
    PHONE_WIND_DOWN_HARD_SECS, PHONE_WIND_DOWN_SECS, PhoneEvents, forward_events, watchdog,
};
use crate::phone_host::{PhoneEventsSink, PhoneRtvi, phone_media};
use crate::routes::{
    GREETING_SECS, REPLY_WINDOW_SECS, Raised, ReplySession, context_note, digest_note,
    reply_window, ring_greeting, ring_note,
};
use crate::wake::Event;

/// The running session, as desk voice's window ends it on silence.
struct Ending(Arc<GhostSession>);

#[async_trait]
impl ReplySession for Ending {
    async fn cancel(&self) {
        self.0.cancel().await;
    }
}

fn role_of(role: &str) -> Option<TurnRole> {
    match role {
        "user" => Some(TurnRole::User),
        "assistant" => Some(TurnRole::Assistant),
        "system" => Some(TurnRole::System),
        _ => None,
    }
}

fn phase_of(phase: SessionPhase) -> Phase {
    match phase {
        SessionPhase::Listening => Phase::Listening,
        SessionPhase::Thinking => Phase::Thinking,
        SessionPhase::Speaking => Phase::Speaking,
        SessionPhase::Hold => Phase::Hold,
    }
}

/// What desk voice answers the route with, once: the window's result when it has one,
/// `not_heard` when the session ended first.
struct Answer(Mutex<Option<oneshot::Sender<Delivery>>>);

impl Answer {
    fn settle(&self, d: Delivery) {
        if let Some(tx) = lock(&self.0).take() {
            let _ = tx.send(d);
        }
    }
}

/// The realtime voice for this session, when the operator chose it (ADR 0063): the desk's
/// session with its microphone open only (the phone's call and a typed turn while not
/// listening keep the voice on this machine), under the day's cap, with its password in
/// the vault. Anything missing is a note on the waiting list and a local session; Ghost
/// never changes the mode itself.
pub(crate) fn realtime_for(
    d: &Arc<Daemon>,
    desk_with_mic: bool,
) -> Option<ghost_voice::realtime::stage::RealtimeParams> {
    use ghost_voice::realtime::Failure;
    use ghost_voice::realtime::spend::today;
    let settings = d.realtime_settings();
    if !settings.on || !desk_with_mic {
        return None;
    }
    let note = |d: &Arc<Daemon>, text: String| {
        *lock(&d.realtime_note) = Some(text);
        d.refresh_waiting_now();
    };
    let ledger = Arc::new(d.realtime_ledger());
    if ledger.over(&today(), settings.daily_cap_usd) {
        info!("voice: the realtime voice's cap for today is reached; this session is local");
        note(d, Failure::Cap.note());
        return None;
    }
    let env = d.env();
    let provider = match ghost_voice::realtime::provider(&settings, |k| env.get(k).cloned()) {
        Ok(p) => p,
        Err(e) => {
            info!("voice: {e}; this session is local");
            note(
                d,
                format!(
                    "The realtime voice is on, but {e}; Ghost used the voice on this machine. Add it in Settings › Passwords."
                ),
            );
            return None;
        }
    };
    if let Some(vault) = d.passwords() {
        vault.note_used(&[settings.password.as_str()]);
    }
    ledger.session_started(&today());
    let cap = settings.daily_cap_usd;
    let on_usage: ghost_voice::realtime::stage::OnUsage = {
        let ledger = ledger.clone();
        let weak = Arc::downgrade(d);
        Arc::new(move |_usage, usd| {
            let spent = ledger.add(&today(), usd);
            if let Some(d) = weak.upgrade() {
                // It answers: whatever went wrong before is past.
                let had = lock(&d.realtime_note).take().is_some();
                if had {
                    d.refresh_waiting_now();
                }
            }
            cap.is_some_and(|c| spent.usd >= c)
        })
    };
    let on_fallback: ghost_voice::realtime::stage::OnFallback = {
        let weak = Arc::downgrade(d);
        Arc::new(move |f| {
            if let Some(d) = weak.upgrade() {
                *lock(&d.realtime_note) = Some(f.note());
                d.refresh_waiting_now();
            }
        })
    };
    Some(ghost_voice::realtime::stage::RealtimeParams {
        provider,
        on_usage: Some(on_usage),
        on_fallback: Some(on_fallback),
        connect_timeout: std::time::Duration::from_secs(4),
    })
}

/// Whether a session at the desk opens the microphone: never for a typed one (2026-11-13),
/// never while listening is off (ADR 0057).
pub fn opens_mic(typed: bool, not_listening: bool) -> bool {
    !typed && !not_listening
}

pub async fn conversation(d: &Arc<Daemon>, start: SessionStart) {
    let SessionStart {
        first_utterance,
        phone,
        start_in,
        raised,
        typed,
        end,
    } = start;
    // The wake said twice ("Hey ghost. Hey ghost.") leaves the name as the first
    // utterance: a bare wake, opened with the canned greeting (or what is waiting), not a
    // request for the model (2026-11-12: 1.5 to 2.8 s for a made-up opening).
    let first_utterance =
        first_utterance.filter(|first| typed || !ghost_voice::intents::only_the_name(first));
    // The first run's moment (ADR 0059 as amended 2026-11-14): the first desk session with
    // Ghost after the first run armed it takes it, once, and opens with Ghost's own line.
    let meeting = crate::first_meeting::takes(phone.is_some(), &start_in, raised.is_some())
        && d.state.take_first_meeting();
    let model_ready = !meeting || d.model_ready();
    if meeting {
        info!("session: the first meeting (model ready: {model_ready})");
    }
    let first_utterance =
        first_utterance.filter(|_| crate::first_meeting::keeps_request(model_ready));
    let origin = if phone.is_some() {
        SessionOrigin::Phone
    } else {
        SessionOrigin::Desk
    };
    let origin_name = match origin {
        SessionOrigin::Phone => "phone",
        SessionOrigin::Desk => "desk",
    };
    d.note_passwords_in_use();
    let cfg = d.cfg();
    let voice = {
        // The first sound waits on this connection's own first word (`acks::FirstSound`).
        let voice = d.voice();
        // A desk session's echo filter keeps its warm-up rule only where the microphone's
        // path leaks Ghost's onset (ADR 0064); the phone's own canceller leaks, so it keeps
        // it there.
        let warmup = voice
            .echo_warmup
            .or_else(|| phone.is_none().then(|| d.mic_plan().echo_warmup()));
        // The person or the room (ADR 0072): a desk session's, by its microphone; never
        // the phone's, whose own gain control and canceller flatten the levels it rests on.
        let room_gate = voice
            .room_gate
            .or_else(|| phone.is_none().then(|| d.mic_plan().room_gate()));
        // How loud the person is, from the segment that woke Ghost, when the wake heard the
        // same input as the session will.
        let wake_level = d.take_wake_level();
        let room_person_db = (room_gate == Some(true) && phone.is_none() && !typed && {
            let plan = d.mic_plan();
            plan.session == plan.wake
        })
        .then_some(wake_level)
        .flatten();
        if voice.first_sound_secs.is_none()
            || typed
            || warmup != voice.echo_warmup
            || room_gate != voice.room_gate
            || room_person_db.is_some()
        {
            let mut v = (*voice).clone();
            v.echo_warmup = warmup;
            v.room_gate = room_gate;
            v.room_person_db = room_person_db;
            if v.first_sound_secs.is_none() {
                v.first_word_secs = d.first_word_secs();
            }
            if typed {
                // Read on screen, and heard: it ends a short while after the reply unless
                // the operator types again.
                v.idle_timeout_secs = v.typed_idle_secs;
            }
            Arc::new(v)
        } else {
            voice
        }
    };
    let mic = phone.is_none() && opens_mic(typed, d.mic.is_off());
    let ducker = lock(&d.ducker).clone();
    let already_chimed = d.chimed.swap(false, Ordering::SeqCst);
    // A typed session lowers the music only while its reply plays (`reply_duck`); a voice
    // session holds it from start to end.
    let reply_duck = (typed && phone.is_none()).then(|| {
        crate::reply_duck::ReplyDuck::new(
            ducker.clone(),
            d.ports.players.clone(),
            cfg.pause_players,
        )
    });
    let ducker = if reply_duck.is_some() { None } else { ducker };
    let (media, phone) = match phone {
        None => {
            if let Some(rd) = &reply_duck {
                rd.take().await; // the reply is coming
            } else if !already_chimed && let Some(du) = &ducker {
                du.duck();
                if cfg.pause_players {
                    d.ports.players.pause_playing().await;
                }
            }
            // ADR 0077: the session's microphone counted with every desk capture, from before
            // its open until after it is gone. Counting only: nothing here waits on it.
            let token = mic.then(|| d.captures.take(ghost_audio::live::Holder::Session));
            let opened = (d.ports.desk_media)(DeskMediaRequest {
                audio: d.audio_settings(false), // ducked here, not by the devices
                thinking_sound: voice.thinking_sound,
                // The chime says Ghost is listening: not for a typed session.
                chime: cfg.chime && !already_chimed && !typed,
                // A typed session, or listening off (ADR 0057): the speaker only.
                mic,
            })
            .await;
            let opened = opened.map(|mut m| {
                if let Some(token) = token {
                    m.input = Box::new(crate::wake::CountedIn::new(m.input, token));
                }
                m
            });
            match opened {
                Ok(m) => (m, None),
                Err(e) => {
                    error!("session: the desk's devices did not open: {e}");
                    if let Some(du) = &ducker {
                        du.restore();
                    }
                    if let Some(rd) = &reply_duck {
                        rd.release().await;
                    }
                    d.ports.players.resume().await;
                    return;
                }
            }
        }
        Some(p) => match phone_media(&p.media, &voice) {
            Some(m) => (m, Some(p)),
            None => {
                error!("session: the phone's media was already taken");
                p.media.close().await;
                return;
            }
        },
    };

    // ADR 0031: a bare wake in Ghost opens with what is waiting, said before anything
    // else (the digest); a request in the same breath is answered instead. The greeting
    // going out delivers them; the operator's answer acknowledges only the titles said
    // (ADR 0029), so a voice that failed or "and two more" leaves them alerting.
    let routes = d.routes();
    let waiting_now = match &routes {
        Some(r)
            if !meeting && start_in == GHOST && first_utterance.is_none() && raised.is_none() =>
        {
            r.digest(None).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let digest: Arc<Mutex<Option<SpokenDigest>>> =
        Arc::new(Mutex::new(match (&routes, waiting_now.is_empty()) {
            (Some(r), false) => Some(SpokenDigest::new(r.clone(), &waiting_now)),
            _ => None,
        }));
    // A call the phone made because Ghost rang it (ADR 0051): it opens with the item, a
    // question put in its asker's words.
    let rang_for = phone
        .as_ref()
        .and_then(|p| p.item.as_deref())
        .and_then(|key| d.waiting().and_then(|w| w.items.get(key).ok().flatten()))
        .filter(|i| i.resolved_at.is_none());
    let (greeting, context_note) = if meeting {
        (
            crate::first_meeting::greeting(model_ready, first_utterance.is_some()),
            None,
        )
    } else if let Some(r) = &raised {
        (
            Greeting::Text(r.policy.greeting.clone()),
            Some(context_note(&r.items)),
        )
    } else if let Some(item) = &rang_for {
        (Greeting::Text(ring_greeting(item)), Some(ring_note(item)))
    } else if let Some(dg) = lock(&digest).as_ref() {
        (
            Greeting::Text(dg.text.clone()),
            Some(digest_note(&dg.questions())),
        )
    } else {
        (Greeting::Varied, None)
    };
    let replied = Arc::new(Event::new());
    let first_reply: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let heard: Heard = {
        let d = Arc::downgrade(d);
        let digest = digest.clone();
        let replied = replied.clone();
        let first_reply = first_reply.clone();
        let raised = raised.is_some();
        Arc::new(move |role: &'static str, text: String| {
            let d = d.clone();
            let digest = digest.clone();
            let replied = replied.clone();
            let first_reply = first_reply.clone();
            Box::pin(async move {
                if let Some(dg) = lock(&digest).as_mut() {
                    let _ = dg.on_turn(role, &text, None); // the greeting went out; the operator answered
                }
                if role == "user" {
                    if let Some(d) = d.upgrade() {
                        d.refresh_pending();
                    }
                    if raised && !replied.is_set() {
                        *lock(&first_reply) = Some(text);
                        replied.set();
                    }
                }
            })
        })
    };
    let on_turn: OnTurn = {
        let d = Arc::downgrade(d);
        let heard = heard.clone();
        Arc::new(move |role, text| {
            let d = d.clone();
            let heard = heard.clone();
            Box::pin(async move {
                if let Some(d) = d.upgrade()
                    && let Some(r) = role_of(role)
                {
                    d.state.add_turn(r, &text, TurnVia::Voice);
                }
                heard(role, text).await;
            })
        })
    };
    let on_phase: OnPhase = {
        let d = Arc::downgrade(d);
        let reply_duck = reply_duck.clone();
        Arc::new(move |phase| {
            let d = d.clone();
            let reply_duck = reply_duck.clone();
            Box::pin(async move {
                if let Some(rd) = &reply_duck {
                    rd.on_phase(phase).await;
                }
                if let Some(d) = d.upgrade() {
                    if phase != SessionPhase::Speaking && d.state.phase() == Phase::Speaking {
                        *lock(&d.spoke_at) = Some(Instant::now()); // Daemon::own_voice_now
                    }
                    if phase == SessionPhase::Speaking {
                        d.wake_first_sound(); // #197: the wake's path ends at Ghost's voice
                    }
                    let id = d.state.session_id();
                    d.state.set_phase(phase_of(phase), id.as_deref(), None);
                    if phase == SessionPhase::Listening {
                        d.refresh_pending();
                    }
                }
            })
        })
    };
    // Ghost's own voice as it plays: the desktop's waveform. Never the microphone.
    let on_level: OnLevel = {
        let d = Arc::downgrade(d);
        Arc::new(move |level| {
            if let Some(d) = d.upgrade() {
                d.state.publish_voice(level);
            }
        })
    };
    // What the session is doing, by name, never in words (ADR 0055): the desktop's screen.
    let on_activity: ghost_voice::activity::OnActivity = {
        let d = Arc::downgrade(d);
        let reply_duck = reply_duck.clone();
        Arc::new(move |a| {
            if let Some(rd) = &reply_duck {
                rd.on_activity(&a);
            }
            if let Some(d) = d.upgrade() {
                let view = activity_view(a);
                // Kept beside the transcript, so a reload and history show the calls, a
                // handover, a cut (ADR 0058); off the pipeline's task.
                if let (Some(kind), Some(store), Some(session_id)) = (
                    ghost_api::calls::kept(view.kind),
                    d.late.store.get().cloned(),
                    d.state.session_id(),
                ) {
                    let row = ghost_core::store::ActivityRow {
                        session_id,
                        kind: kind.to_string(),
                        at: view.at,
                        name: view.name.clone(),
                        call_id: view.id.clone(),
                        names: view.names.clone(),
                        secs: view.secs,
                    };
                    tokio::task::spawn_blocking(move || {
                        if let Err(e) = store.add_activity(&row) {
                            tracing::warn!("session: activity not kept: {e}");
                        }
                    });
                }
                d.state.publish_activity(view);
            }
        })
    };
    // The operator's turn as it closed, with the words the model was given (ADR 0058).
    let on_heard: ghost_voice::tap::OnTurnRecord = {
        let d = Arc::downgrade(d);
        Arc::new(move |record| {
            if let Some(d) = d.upgrade() {
                match record {
                    ghost_voice::tap::TurnRecord::Closed(text) => {
                        d.state.publish_heard(Some(&text))
                    }
                    ghost_voice::tap::TurnRecord::Reopened => d.state.publish_heard(None),
                }
            }
            Box::pin(async {})
        })
    };
    // Each read of the desk's microphone, as numbers (ADR 0064): a loud segment read as
    // nothing in a session is the symptom the passive check watches for. The phone's
    // audio is the phone's, not this microphone's.
    let on_read: Option<ghost_voice::stt::OnRead> = mic.then(|| {
        let health = d.mic_health.clone();
        Arc::new(move |dbfs: f64, words: usize| {
            lock(&health).check(dbfs as f32, words, true, std::time::Instant::now());
        }) as ghost_voice::stt::OnRead
    });
    // The room too loud to tell the person from it (ADR 0072): the microphone's note.
    let on_too_loud: Option<ghost_voice::stt::OnTooLoud> = mic.then(|| {
        let d = Arc::downgrade(d);
        Arc::new(move || {
            if let Some(d) = d.upgrade() {
                lock(&d.mic_health).noisy(std::time::Instant::now());
                // Off the audio's task: the waiting list is SQLite.
                tokio::task::spawn_blocking(move || d.refresh_waiting_now());
            }
        }) as ghost_voice::stt::OnTooLoud
    });
    // Which words of the reply are heard now (ADR 0058), in step with the voice level.
    let on_said: ghost_voice::level::OnSaid = {
        let d = Arc::downgrade(d);
        Arc::new(move |s| {
            if let Some(d) = d.upgrade() {
                d.state.publish_saying(s.reply, s.from, s.to);
            }
        })
    };
    // What each call returned, for the desktop's preview of an opened call (ADR 0058).
    let on_result: ghost_voice::tools::OnResult = {
        let d = Arc::downgrade(d);
        Arc::new(move |c| {
            if let Some(d) = d.upgrade() {
                d.state
                    .keep_call(&c.id, &c.name, c.read, &Value::Object(c.result));
            }
        })
    };
    let on_conversation: OnSwitch = {
        let d = Arc::downgrade(d);
        Arc::new(move |p: Profile| {
            let d = d.clone();
            Box::pin(async move {
                if let Some(d) = d.upgrade() {
                    d.state.set_conversation(Some(&p.slug), None);
                    d.refresh_pending();
                }
            })
        })
    };
    let on_hang_up: SessionAction = {
        let d = Arc::downgrade(d);
        Arc::new(move || {
            let d = d.clone();
            Box::pin(async move {
                if let Some(d) = d.upgrade() {
                    d.state.set_ending(); // the phone and the desktop app show "Hanging up"
                }
            })
        })
    };
    // A first meeting with no model connected: every turn is answered with Ghost's own
    // sentence about the model, never a call that fails.
    let no_model = meeting && !model_ready;
    let model = match if no_model {
        Ok(crate::first_meeting::no_model())
    } else {
        d.model()
    } {
        Ok(m) => m,
        Err(e) => {
            error!("session: no model client: {e}");
            if let Some(du) = &ducker {
                du.restore();
            }
            if let Some(rd) = &reply_duck {
                rd.release().await;
            }
            d.ports.players.resume().await;
            if let Some(p) = phone {
                p.media.close().await;
            }
            return;
        }
    };
    // Hearing alone (ghost-voice-refactor M1) is the wake and dictation, never a session
    // that cannot speak: the waiting list says why the voice is not loaded.
    let (Some(gate), Some(models)) = (d.gate(), d.models().filter(|_| d.speaks())) else {
        error!("session: the daemon is not running, or Ghost's voice is not loaded");
        if let Some(du) = &ducker {
            du.restore();
        }
        if let Some(rd) = &reply_duck {
            rd.release().await;
        }
        d.ports.players.resume().await;
        if let Some(p) = phone {
            p.media.close().await;
        }
        return;
    };
    let mut sources = d.apps().map(|a| a.sources()).unwrap_or_default();
    if let Some(s) = d.late.skills.get() {
        sources.push(s.source());
    }
    let events = d.events();
    let fast_model = if no_model { None } else { d.fast_model() };
    let on_latency = timing_sink(
        d,
        (!no_model).then(|| d.voice().llm_connection().provider),
        fast_model.as_ref().map(|m| m.model_name()),
    );
    let session = Arc::new(build_session(SessionParams {
        settings: voice.clone(),
        models,
        model,
        fast_model,
        sources,
        gate: gate.clone(),
        events: Some(events.clone()),
        media,
        greeting,
        first_utterance: first_utterance.clone(),
        // Typed in the desktop app (ADR 0052): the reply may be written.
        first_typed: first_utterance.is_some() && typed,
        hooks: SessionHooks {
            on_turn: Some(on_turn),
            on_phase: Some(on_phase),
            on_hang_up: Some(on_hang_up),
            on_conversation: Some(on_conversation),
            on_latency: Some(on_latency),
            on_level: Some(on_level),
            on_activity: Some(on_activity),
            on_heard: Some(on_heard),
            on_said: Some(on_said),
            on_result: Some(on_result),
            on_read,
            on_too_loud,
        },
        wake_phrases: Some(parse_phrases(Some(&cfg.wake_phrases))),
        wake_fuzzy: cfg.wake_fuzzy,
        conversations: d.conversations(),
        start_in: start_in.clone(),
        latency_log: Some(cfg.latency_path()),
        reach: d.reach(),
        context_note,
        realtime: realtime_for(d, mic),
    }));
    if let Some(p) = &phone {
        session.set_rtvi(Arc::new(PhoneRtvi(p.media.clone())));
    }
    let session_id = session.session_id.clone();
    *lock(&d.session) = Some(session.clone());
    *lock(&d.heard) = Some(heard);
    if origin == SessionOrigin::Desk {
        *lock(&d.last_desk_session) = Some(Instant::now());
    }
    *lock(&d.origin) = Some(origin);
    d.state.set_session_typed(typed);
    d.state
        .set_phase(Phase::Listening, Some(&session_id), Some(origin));
    d.state.set_conversation(Some(&start_in), None);
    if let Some(first) = &first_utterance {
        let via = if typed { TurnVia::Text } else { TurnVia::Voice };
        d.state.add_turn(TurnRole::User, first, via);
    }
    *lock(&d.first_via) = TurnVia::Voice;
    let kind = if typed {
        "typed, no microphone"
    } else {
        origin_name
    };
    info!("session {session_id} start ({kind})");
    d.wake_session_opened(); // #197: a wake's session is open
    let mut data = Map::new();
    data.insert("session_id".into(), json!(session_id));
    data.insert("origin".into(), json!(origin_name));
    events.emit(EventKind::SessionStart, data).await;

    let mut helpers: Vec<JoinHandle<()>> = Vec::new();
    let mut waits: Vec<BoxFuture<'static, ()>> = vec![
        {
            let stop = d.stop.clone();
            Box::pin(async move { stop.cancelled().await })
        },
        // Called by name during a typed session: the voice session takes over.
        Box::pin(async move { end.cancelled().await }),
    ];
    let peer_gone = Arc::new(Event::new());
    if let Some(p) = &phone {
        helpers = phone_helpers(d, &session, &p.media, peer_gone.clone());
        let gone = peer_gone.clone();
        waits.push(Box::pin(async move { gone.wait().await }));
        let d2 = d.clone();
        waits.push(Box::pin(async move { d2.phone_end.wait().await }));
    }
    let answer = Arc::new(Answer(Mutex::new(None)));
    if let Some(raised) = raised {
        d.state
            .set_phase(Phase::Asking, Some(&session_id), Some(origin));
        let Raised {
            items,
            policy,
            reply,
        } = raised;
        *lock(&answer.0) = Some(reply);
        let (inner_tx, inner_rx) = oneshot::channel();
        let window = Duration::from_secs_f64(REPLY_WINDOW_SECS + GREETING_SECS);
        let waiting = d.waiting();
        let s = Ending(session.clone());
        let replied_words = {
            let replied = replied.clone();
            let first_reply = first_reply.clone();
            async move {
                replied.wait().await;
                lock(&first_reply).clone().unwrap_or_default()
            }
        };
        helpers.push(tokio::spawn(async move {
            reply_window(
                &s,
                Raised {
                    items,
                    policy,
                    reply: inner_tx,
                },
                replied_words,
                waiting.as_ref().map(|w| &w.items),
                window,
            )
            .await;
        }));
        helpers.push(tokio::spawn({
            let answer = answer.clone();
            async move {
                if let Ok(r) = inner_rx.await {
                    answer.settle(r);
                }
            }
        }));
    }

    session.start(phone.is_none()).await;
    let mut run_task = {
        let s = session.clone();
        tokio::spawn(async move { s.run().await })
    };
    let ran = tokio::select! {
        _ = &mut run_task => true,
        _ = futures::future::select_all(waits) => false,
    };
    if !ran {
        if phone.is_some() && !d.stop.is_cancelled() {
            let why = if d.phone_end.is_set() {
                "phone ended it"
            } else {
                "phone went away"
            };
            info!("session {session_id}: {why}");
        }
        // Cancel rather than end: for the phone an end would wait on writes to a dead
        // peer. Safe because each session forks its own stages from the models, so a
        // cancelled one can't leave the next one mute.
        session.cancel().await;
        stop_winding_down(
            run_task,
            Duration::from_secs_f64(PHONE_WIND_DOWN_SECS),
            Duration::from_secs_f64(PHONE_WIND_DOWN_HARD_SECS),
            &session_id,
        )
        .await;
    }

    for h in helpers {
        h.abort();
    }
    answer.settle(Delivery::NotHeard);
    match &phone {
        Some(p) => {
            p.media.close().await; // the session ending closes the peer
            d.phone_end.clear();
            *lock(&d.live_phone) = None;
        }
        None => {
            if cfg.chime && !typed {
                let play = d.ports.play.clone();
                if let Err(e) = play(
                    ghost_audio::chime(false),
                    ghost_audio::CHIME_RATE,
                    voice.output_device.clone(),
                )
                .await
                {
                    tracing::warn!("chime failed: {e}");
                }
            }
        }
    }
    if let Some(du) = &ducker {
        du.restore();
    }
    if let Some(rd) = &reply_duck {
        rd.release().await;
    }
    d.ports.players.resume().await;
    // A change the session was still waiting on stays on the waiting list (ADR 0030).
    if gate
        .set_aside(&session_id, "session ended")
        .ok()
        .flatten()
        .is_some()
    {
        d.refresh_waiting_now();
    }
    *lock(&d.session) = None;
    d.state.set_session_typed(false);
    // ADR 0056: the operator's own turns say whether the connection is slow.
    d.refresh_slow_note();
    *lock(&d.heard) = None;
    *lock(&d.origin) = None;
    if origin == SessionOrigin::Desk {
        *lock(&d.last_desk_session) = Some(Instant::now());
    }
    info!("session {session_id} end");
    let mut data = Map::new();
    data.insert("session_id".into(), json!(session_id));
    data.insert("origin".into(), json!(origin_name));
    events.emit(EventKind::SessionEnd, data).await;
}

/// Wait `soft` for a cancelled session's run to end. Past it the desk moves on, so it is
/// free for the next Start, and the run is let finish behind it for `hard` more, then
/// aborted (#195): a pipeline that never drains to a dead peer would otherwise keep the
/// whole session alive. The watcher that does that, when the run outlived `soft`.
async fn stop_winding_down(
    mut run: JoinHandle<()>,
    soft: Duration,
    hard: Duration,
    session_id: &str,
) -> Option<JoinHandle<()>> {
    if tokio::time::timeout(soft, &mut run).await.is_ok() {
        return None;
    }
    // The pipeline is still draining to a dead peer.
    info!("session {session_id}: still winding down; moving on");
    let id = session_id.to_string();
    Some(tokio::spawn(async move {
        if tokio::time::timeout(hard, &mut run).await.is_err() {
            run.abort();
            let _ = run.await;
            warn!("session {id}: did not wind down in {hard:?} more; stopped");
        }
    }))
}

/// Greet once the phone's audio is up, forward the desk's events to it once its data
/// channel says client-ready, notice when its keepalive stops, and take the data
/// channel's own messages (client-ready, disconnect-bot).
fn phone_helpers(
    d: &Arc<Daemon>,
    session: &Arc<GhostSession>,
    media: &Arc<dyn RtcMedia>,
    peer_gone: Arc<Event>,
) -> Vec<JoinHandle<()>> {
    let connected = Arc::new(Event::new());
    let ready = Arc::new(Event::new());
    let mut tasks = Vec::new();
    // the link: connected once, gone when the peer left
    tasks.push(tokio::spawn({
        let media = media.clone();
        let connected = connected.clone();
        let peer_gone = peer_gone.clone();
        async move {
            let mut link = media.link();
            loop {
                match *link.borrow_and_update() {
                    Link::Connected => {
                        if !connected.is_set() {
                            let path = media.stats().path;
                            info!(
                                "phone: connected{}",
                                path.map(|p| format!(" over {p}")).unwrap_or_default()
                            );
                            connected.set();
                        }
                    }
                    Link::Gone => {
                        peer_gone.set();
                        return;
                    }
                    Link::Waiting => {}
                }
                if link.changed().await.is_err() {
                    peer_gone.set();
                    return;
                }
            }
        }
    }));
    // the data channel's messages (docs/phone-protocol.md)
    if let Some(mut messages) = media.take_messages() {
        tasks.push(tokio::spawn({
            let media = media.clone();
            let ready = ready.clone();
            let d = d.clone();
            async move {
                while let Some(m) = messages.next().await {
                    match m {
                        ClientMessage::ClientReady { id, version } => {
                            let _ = media.send(&Outbound::BotReady {
                                id,
                                version: ghost_rtc::rtvi::bot_ready_version(version.as_deref()),
                            });
                            ready.set();
                        }
                        ClientMessage::DisconnectBot { .. } => d.phone_end.set(),
                    }
                }
            }
        }));
    }
    // greet: the phone says client-ready once its speaker route and the remote track are
    // up; greeting on the bare connection lost the first half-second. An older app that
    // never says it still gets greeted.
    tasks.push(tokio::spawn({
        let session = session.clone();
        let connected = connected.clone();
        let ready = ready.clone();
        async move {
            connected.wait().await;
            if tokio::time::timeout(Duration::from_secs_f64(PHONE_READY_SECS), ready.wait())
                .await
                .is_err()
            {
                info!("phone: no client-ready; greeting anyway");
            }
            tokio::time::sleep(Duration::from_secs_f64(PHONE_GREETING_LEAD_SECS)).await;
            session.open().await;
        }
    }));
    // forward the desk's events: the same JSON the control API's WebSocket sends; never
    // logged, and the log events are not sent at all
    tasks.push(tokio::spawn({
        let d = d.clone();
        let media = media.clone();
        let ready = ready.clone();
        let events = d.state.bus.subscribe();
        async move {
            let sink = PhoneEventsSink(media);
            forward_events(
                events,
                async move { ready.wait().await },
                || match d.deps() {
                    Some(deps) => status_snapshot(&deps),
                    None => d.state.bare_status(),
                },
                &sink,
            )
            .await;
        }
    }));
    // the keepalive
    tasks.push(tokio::spawn({
        let media = media.clone();
        let connected = connected.clone();
        let peer_gone = peer_gone.clone();
        async move {
            let why = watchdog(
                async move { connected.wait().await },
                || media.is_connected(),
                Duration::from_secs_f64(PHONE_CONNECT_SECS),
                Duration::from_secs(1),
                PHONE_PING_GRACE_SECS,
            )
            .await;
            info!("phone: {why:?}");
            peer_gone.set();
        }
    }));
    tasks
}

/// The phone's media, with `origin` for the latency records, as `conversation` takes it.
pub fn pending_phone(media: Arc<dyn RtcMedia>, line: &str) -> PendingPhone {
    PendingPhone {
        media,
        line: line.to_string(),
        item: None,
    }
}

#[async_trait]
impl PhoneEvents for PhoneEventsSink {
    async fn send_server_message(&self, data: &Value) {
        if let Some(out) = Outbound::server_message(data.clone()) {
            let _ = self.0.send(&out);
        }
    }
}

/// Each turn's latency record as Developer's timing overlay shows it (`Event::Timing`, ADR
/// 0073 amended 2026-11-14): numbers, the model's name and provider, fast or main. Made at
/// the turn's end, off the turn's path, and only while the desktop is open to see it.
pub fn timing_sink(
    d: &Arc<Daemon>,
    provider: Option<String>,
    fast_model: Option<String>,
) -> ghost_voice::latency::Sink {
    let d = Arc::downgrade(d);
    Arc::new(move |record| {
        let Some(d) = d.upgrade() else { return };
        if d.state.bus.subscribers() == 0 {
            return;
        }
        if let Some(t) =
            ghost_api::live::timing_of(record, provider.as_deref(), fast_model.as_deref())
        {
            d.state.publish_timing(t);
        }
    })
}

/// The pipeline's activity as the event stream carries it (`Event::Activity`, ADR 0055).
pub(crate) fn activity_view(a: ghost_voice::activity::Activity) -> ghost_api::models::ActivityView {
    use ghost_api::models::{ActivityKind, ActivityView};
    use ghost_voice::activity::Activity;
    let mut v = ActivityView {
        kind: ActivityKind::Error,
        session_id: String::new(), // filled in by the state, from the live session
        at: chrono::Utc::now(),
        name: None,
        id: None,
        names: Vec::new(),
        secs: None,
    };
    match a {
        Activity::YouStarted => v.kind = ActivityKind::YouStarted,
        Activity::YouStopped => v.kind = ActivityKind::YouStopped,
        Activity::Call { name, id } => {
            v.kind = ActivityKind::Call;
            v.name = Some(name);
            v.id = Some(id);
        }
        Activity::Result { name, id } => {
            v.kind = ActivityKind::Result;
            v.name = Some(name);
            v.id = Some(id);
        }
        Activity::HandOver { names, secs } => {
            v.kind = ActivityKind::Handover;
            v.names = names;
            v.secs = Some(secs);
        }
        Activity::Cut => v.kind = ActivityKind::Cut,
        Activity::Error => v.kind = ActivityKind::Error,
    }
    v
}

#[cfg(test)]
mod stop_winding_down_tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// Set when the run's state is dropped.
    struct Held(Arc<AtomicBool>);

    impl Drop for Held {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_that_will_not_wind_down_is_stopped_at_the_hard_deadline_and_one_that_does_is_left()
     {
        let gone = Arc::new(AtomicBool::new(false));
        let held = Held(gone.clone());
        let run = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        });
        let soft = Duration::from_secs(3);
        let hard = Duration::from_secs(30);
        let watcher = stop_winding_down(run, soft, hard, "s1")
            .await
            .expect("still running past the first deadline");
        assert!(
            !gone.load(Ordering::SeqCst),
            "let run behind the desk a while"
        );
        watcher.await.unwrap();
        assert!(gone.load(Ordering::SeqCst), "aborted, its state dropped");
        // One that winds down in time is left to end.
        let run = tokio::spawn(tokio::time::sleep(Duration::from_secs(1)));
        let soft = Duration::from_secs(3);
        let watcher = stop_winding_down(run, soft, Duration::from_secs(30), "s1").await;
        assert!(watcher.is_none());
    }
}

#[cfg(test)]
mod realtime_tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::daemon::tests::daemon;

    fn set(d: &Arc<Daemon>, pairs: &[(&str, &str)]) {
        let values: BTreeMap<String, Option<String>> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Some(v.to_string())))
            .collect();
        d.apply_realtime(&values);
    }

    #[tokio::test]
    async fn the_realtime_voice_is_used_only_when_chosen_for_the_desk_with_its_mic_and_key() {
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        // The default: the voice on this machine, nothing noted.
        assert!(realtime_for(&d, true).is_none());
        assert!(lock(&d.realtime_note).is_none());
        // Chosen, but its password is not in the vault: local, with a note saying so.
        set(
            &d,
            &[
                ("GHOST_VOICE_MODE", "realtime"),
                ("GHOST_REALTIME_PASSWORD", "RT_TEST_KEY_NOT_SET"),
            ],
        );
        assert!(realtime_for(&d, true).is_none());
        let note = lock(&d.realtime_note).clone().expect("a note");
        assert!(note.contains("RT_TEST_KEY_NOT_SET"), "{note}");
        // With the key: the desk's session gets it; the phone's or a mic-less one never.
        lock(&d.environ).insert("RT_TEST_KEY_NOT_SET".into(), "sk-test".into());
        assert!(realtime_for(&d, true).is_some());
        assert!(realtime_for(&d, false).is_none());
        // Today's cap reached: local, noted.
        set(&d, &[("GHOST_REALTIME_DAILY_CAP_USD", "0.10")]);
        d.realtime_ledger()
            .add(&ghost_voice::realtime::spend::today(), 0.25);
        assert!(realtime_for(&d, true).is_none());
        assert!(lock(&d.realtime_note).clone().unwrap().contains("cap"));
        // Back to this machine: the note goes.
        set(&d, &[("GHOST_VOICE_MODE", "local")]);
        assert!(lock(&d.realtime_note).is_none());
        assert!(realtime_for(&d, true).is_none());
    }

    #[test]
    fn a_setting_that_does_not_read_is_refused_and_the_old_one_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        set(&d, &[("GHOST_VOICE_MODE", "realtime")]);
        let values: BTreeMap<String, Option<String>> = [(
            "GHOST_REALTIME_VOICE".to_string(),
            Some("nobody".to_string()),
        )]
        .into();
        assert!(d.apply_realtime(&values).is_empty());
        assert_eq!(d.realtime_settings().voice, "marin");
        assert!(d.realtime_settings().on);
    }
}
