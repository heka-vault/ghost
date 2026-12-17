//! Independent observations for the scenario scorer only. The worker sends
//! heartbeats even between utterances, so a second reader on either original
//! socket could steal a reply or a frame. Forward each control exchange as a
//! unit and tee frame announcements. Stop remains the original eventfd.
use super::*;
use std::fs::File;
use std::io::Write;
use std::os::fd::{BorrowedFd, OwnedFd};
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

#[derive(Default)]
struct DrawnAnswerLog {
    step_items: Vec<Value>,
    active_tokens: std::collections::HashSet<u64>,
    carryover_tokens: std::collections::HashSet<u64>,
}

enum AnswerEvent {
    Show(Value),
    Retire { mode: i64, seen_ns: u64 },
}

fn drawn_kind_name(code: u64) -> Option<&'static str> {
    match code {
        1 => Some("note"),
        2 => Some("question"),
        3 => Some("answer"),
        4 => Some("receipt"),
        5 => Some("point"),
        6 => Some("items"),
        7 => Some("applications"),
        _ => None,
    }
}

fn parse_answer_request(request: &[u8], response: &[u8], seen_ns: u64) -> Option<AnswerEvent> {
    if request.len() < 80 || response.len() < 96 || response[..8] != [0; 8] {
        return None;
    }
    let kind_arg = i64::from_le_bytes(request[48..56].try_into().ok()?);
    if kind_arg <= 0 {
        return Some(AnswerEvent::Retire {
            mode: kind_arg,
            seen_ns,
        });
    }
    let kind = drawn_kind_name(kind_arg as u64)?;
    let output = u64::from_le_bytes(request[8..16].try_into().ok()?);
    let anchor = u64::from_le_bytes(request[64..72].try_into().ok()?);
    let token = u64::from_le_bytes(response[80..88].try_into().ok()?);
    let payload = &request[80..];
    let text = if payload.is_empty() {
        ""
    } else {
        let count = usize::from(payload[0]);
        let start = 1 + 8 * count;
        payload
            .get(start..)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("")
    };
    Some(AnswerEvent::Show(json!({
        "kind": kind,
        "text": text,
        "anchor": anchor,
        "output": output,
        "ink": [0, 0, 0, 0],
        "showing": true,
        "token": token,
        "first_seen_ns": seen_ns,
        "last_seen_ns": seen_ns,
    })))
}

fn parse_world_drawn_answers(response: &[u8]) -> Option<Vec<Value>> {
    const REPLY_HDR: usize = 96;
    const HEAD: usize = 64;
    const OUTPUT: usize = 128;
    const WINDOW: usize = 320;
    const ANSWER: usize = 3064;
    if response.len() < REPLY_HDR + HEAD || response[..8] != [0; 8] {
        return None;
    }
    let bytes = &response[REPLY_HDR..];
    let word = |b: &[u8], i: usize| -> Option<u64> {
        Some(u64::from_le_bytes(
            b.get(i * 8..i * 8 + 8)?.try_into().ok()?,
        ))
    };
    let outputs = word(bytes, 4)? as usize;
    let windows = (word(bytes, 5)? as usize).min(64);
    if outputs > 4 {
        return None;
    }
    let extended = HEAD + outputs * OUTPUT + windows * (WINDOW + 8);
    if bytes.len() <= extended {
        return Some(Vec::new());
    }
    let tail = &bytes[extended..];
    let (answers, rest) = tail.as_chunks::<ANSWER>();
    if !rest.is_empty() || answers.len() > 2 {
        return None;
    }
    let mut out = Vec::new();
    for r in answers {
        let Some(kind) = drawn_kind_name(word(r, 0)?) else {
            continue;
        };
        let anchor = word(r, 1)?;
        let output = word(r, 2)?;
        let showing = word(r, 3)? == 1;
        let ink: [u32; 4] = std::array::from_fn(|i| {
            let at = 32 + i * 4;
            u32::from_le_bytes(r[at..at + 4].try_into().unwrap())
        });
        let text_buf = &r[48..ANSWER - 8];
        let end = text_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(text_buf.len());
        let text = std::str::from_utf8(&text_buf[..end]).unwrap_or("");
        let token = word(r, ANSWER / 8 - 1)?;
        out.push(json!({
            "kind": kind,
            "text": text,
            "anchor": anchor,
            "output": output,
            "ink": ink,
            "showing": showing,
            "token": token,
        }));
    }
    Some(out)
}

impl DrawnAnswerLog {
    fn begin_step(&mut self) {
        self.carryover_tokens = self.active_tokens.clone();
        self.step_items.clear();
    }

    fn clear_all(&mut self) {
        self.step_items.clear();
        self.active_tokens.clear();
        self.carryover_tokens.clear();
    }

    fn find_match(
        &mut self,
        token: u64,
        kind: &str,
        text: &str,
        anchor: u64,
        output: u64,
    ) -> Option<usize> {
        self.step_items.iter().position(|item| {
            let item_tok = item["token"].as_u64().unwrap_or(0);
            if token != 0 && item_tok != 0 {
                item_tok == token
            } else {
                item["kind"].as_str() == Some(kind)
                    && item["text"].as_str() == Some(text)
                    && item["anchor"].as_u64() == Some(anchor)
                    && item["output"].as_u64() == Some(output)
            }
        })
    }

    fn record_answer_op(&mut self, request: &[u8], response: &[u8], seen_ns: u64) {
        let Some(evt) = parse_answer_request(request, response, seen_ns) else {
            return;
        };
        match evt {
            AnswerEvent::Show(item) => {
                let token = item["token"].as_u64().unwrap_or(0);
                let kind = item["kind"].as_str().unwrap_or("");
                let text = item["text"].as_str().unwrap_or("");
                let anchor = item["anchor"].as_u64().unwrap_or(0);
                let output = item["output"].as_u64().unwrap_or(0);
                if token != 0 {
                    self.carryover_tokens.remove(&token);
                    self.active_tokens.insert(token);
                }
                if let Some(idx) = self.find_match(token, kind, text, anchor, output) {
                    self.step_items[idx]["showing"] = json!(true);
                    self.step_items[idx]["last_seen_ns"] = json!(seen_ns);
                    if token != 0 {
                        self.step_items[idx]["token"] = json!(token);
                    }
                } else {
                    self.step_items.push(item);
                }
            }
            AnswerEvent::Retire { mode, seen_ns } => {
                for item in &mut self.step_items {
                    let is_q = item["kind"].as_str() == Some("question");
                    let retires = match mode {
                        -1 => true,
                        -2 => is_q,
                        0 => !is_q,
                        _ => false,
                    };
                    if retires && item["showing"].as_bool().unwrap_or(false) {
                        item["showing"] = json!(false);
                        item["last_seen_ns"] = json!(seen_ns);
                        if let Some(tok) = item["token"].as_u64().filter(|&t| t != 0) {
                            self.active_tokens.remove(&tok);
                        }
                    }
                }
                if mode == -1 {
                    self.active_tokens.clear();
                    self.carryover_tokens.clear();
                }
            }
        }
    }

    fn record_world_reply(&mut self, response: &[u8], seen_ns: u64) {
        let Some(world_answers) = parse_world_drawn_answers(response) else {
            return;
        };
        let mut showing_tokens = std::collections::HashSet::new();
        for ans in world_answers {
            let token = ans["token"].as_u64().unwrap_or(0);
            let showing = ans["showing"].as_bool().unwrap_or(false);
            if showing && token != 0 {
                showing_tokens.insert(token);
            }
            if token != 0 && self.carryover_tokens.contains(&token) {
                continue;
            }
            let kind = ans["kind"].as_str().unwrap_or("");
            let text = ans["text"].as_str().unwrap_or("");
            let anchor = ans["anchor"].as_u64().unwrap_or(0);
            let output = ans["output"].as_u64().unwrap_or(0);
            if let Some(idx) = self.find_match(token, kind, text, anchor, output) {
                self.step_items[idx]["ink"] = ans["ink"].clone();
                self.step_items[idx]["anchor"] = json!(anchor);
                self.step_items[idx]["output"] = json!(output);
                self.step_items[idx]["showing"] = json!(showing);
                self.step_items[idx]["last_seen_ns"] = json!(seen_ns);
                if token != 0 {
                    self.step_items[idx]["token"] = json!(token);
                }
            } else if showing {
                let mut entry = ans;
                entry["first_seen_ns"] = json!(seen_ns);
                entry["last_seen_ns"] = json!(seen_ns);
                self.step_items.push(entry);
            }
        }
        for item in &mut self.step_items {
            if item["showing"].as_bool().unwrap_or(false) {
                let tok = item["token"].as_u64().unwrap_or(0);
                if (tok != 0 && !showing_tokens.contains(&tok)) || showing_tokens.is_empty() {
                    item["showing"] = json!(false);
                }
            }
        }
        self.active_tokens = showing_tokens;
        self.carryover_tokens
            .retain(|t| self.active_tokens.contains(t));
    }

    fn snapshot_items(&self) -> Vec<Value> {
        self.step_items.clone()
    }
}

pub(super) struct Probe {
    connection: compositor::Connection,
    uncertain: Arc<std::sync::atomic::AtomicU64>,
    journal: Arc<JournalTracker>,
    find_marks: Arc<Mutex<Vec<Value>>>,
    draw_marks: Arc<Mutex<Option<Value>>>,
    launcher: Arc<Mutex<Option<Value>>>,
    drawn_answers: Arc<Mutex<DrawnAnswerLog>>,
    tracked_window_pids: Mutex<std::collections::HashSet<u32>>,
}

const PROTECTED_WINDOW_COMMS: &[&str] = &[
    "ghostd",
    "sway",
    "swayfx",
    "dbus-daemon",
    "dbus-run-session",
    "Xwayland",
    "Xvfb",
    "mutter",
    "pipewire",
    "wireplumber",
];

fn ancestor_pids() -> std::collections::HashSet<u32> {
    let mut set = std::collections::HashSet::new();
    let mut cur = std::process::id();
    for _ in 0..64 {
        if cur <= 1 || !set.insert(cur) {
            break;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{cur}/stat")) else {
            break;
        };
        let Some(rparen) = stat.rfind(')') else {
            break;
        };
        let mut fields = stat[rparen + 1..].split_whitespace();
        let _state = fields.next();
        let Some(ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            break;
        };
        cur = ppid;
    }
    set
}

fn proc_uid(pid: u32) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(format!("/proc/{pid}"))
        .ok()
        .map(|m| m.uid())
}

fn proc_comm(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_owned())
}

fn safe_window_pids_to_signal<FUid, FComm>(
    candidates: &[u32],
    current_uid: u32,
    ancestors: &std::collections::HashSet<u32>,
    uid_of: FUid,
    comm_of: FComm,
) -> Vec<u32>
where
    FUid: Fn(u32) -> Option<u32>,
    FComm: Fn(u32) -> Option<String>,
{
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &pid in candidates {
        if pid <= 1 || ancestors.contains(&pid) || !seen.insert(pid) {
            continue;
        }
        if uid_of(pid) != Some(current_uid) {
            continue;
        }
        if let Some(comm) = comm_of(pid)
            && PROTECTED_WINDOW_COMMS.iter().any(|p| *p == comm)
        {
            continue;
        }
        out.push(pid);
    }
    out
}

fn parse_find_request(request: &[u8]) -> Option<Value> {
    if request.len() < 80 {
        return None;
    }
    let output = u64::from_le_bytes(request[8..16].try_into().ok()?);
    let generation = u64::from_le_bytes(request[32..40].try_into().ok()?);
    let first = i64::from_le_bytes(request[48..56].try_into().ok()?);
    let (chunks, extra) = request[80..].as_chunks::<8>();
    if !extra.is_empty() {
        return None;
    }
    let mut boxes = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let x = u16::from_le_bytes([chunk[0], chunk[1]]);
        let y = u16::from_le_bytes([chunk[2], chunk[3]]);
        let w = u16::from_le_bytes([chunk[4], chunk[5]]);
        let h = u16::from_le_bytes([chunk[6], chunk[7]]);
        boxes.push(json!([x, y, w, h]));
    }
    Some(json!({"output": output, "generation": generation, "first": first, "boxes": boxes}))
}

fn parse_draw_request(request: &[u8]) -> Option<Value> {
    if request.len() < 80 {
        return None;
    }
    let output = u64::from_le_bytes(request[8..16].try_into().ok()?);
    let generation = u64::from_le_bytes(request[32..40].try_into().ok()?);
    let mut rest = &request[80..];
    let mut strokes = Vec::new();
    while !rest.is_empty() {
        if rest.len() < 4 {
            return None;
        }
        let brush = rest[0];
        let count = usize::from(rest[1]);
        let number = rest[2];
        let bytes = usize::from(rest[3]);
        rest = &rest[4..];
        let pts_len = count.checked_mul(4)?;
        if rest.len() < pts_len + bytes {
            return None;
        }
        let (pts_raw, after_pts) = rest.split_at(pts_len);
        let (text_raw, next) = after_pts.split_at(bytes);
        let (pt_chunks, _) = pts_raw.as_chunks::<4>();
        let points: Vec<Value> = pt_chunks
            .iter()
            .map(|c| {
                json!([
                    u16::from_le_bytes([c[0], c[1]]),
                    u16::from_le_bytes([c[2], c[3]])
                ])
            })
            .collect();
        let label = String::from_utf8_lossy(text_raw).into_owned();
        strokes.push(json!({"brush": brush, "number": number, "points": points, "label": label}));
        rest = next;
    }
    Some(json!({"output": output, "generation": generation, "strokes": strokes}))
}

fn parse_launcher_request(request: &[u8]) -> Option<Value> {
    if request.len() < 80 {
        return None;
    }
    let output = u64::from_le_bytes(request[8..16].try_into().ok()?);
    let page = i64::from_le_bytes(request[48..56].try_into().ok()?);
    let pages = i64::from_le_bytes(request[56..64].try_into().ok()?);
    let tail = &request[80..];
    if tail.is_empty() {
        return Some(json!({
            "shown": false,
            "output": 0,
            "page": 0,
            "pages": 0,
            "entries": [],
            "running": [],
        }));
    }
    if page < 0 || pages < 1 || page >= pages {
        return None;
    }
    let text = std::str::from_utf8(tail).ok()?;
    let mut entries = Vec::new();
    let mut running = Vec::new();
    for line in text.split('\n') {
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('\u{0001}') {
            if !name.is_empty() {
                entries.push(name);
                running.push(name);
            }
        } else {
            entries.push(line);
        }
    }
    if entries.is_empty() {
        return None;
    }
    Some(json!({
        "shown": true,
        "output": output,
        "page": page,
        "pages": pages,
        "entries": entries,
        "running": running,
    }))
}

fn update_cached_overlays(
    op: u64,
    request: &[u8],
    find_marks: &Mutex<Vec<Value>>,
    draw_marks: &Mutex<Option<Value>>,
    launcher: &Mutex<Option<Value>>,
) {
    if op == 15
        && let Some(entry) = parse_draw_request(request)
    {
        let mut dm = draw_marks.lock().unwrap();
        if entry["strokes"].as_array().is_some_and(|s| !s.is_empty()) {
            *dm = Some(entry);
            find_marks.lock().unwrap().clear();
        } else {
            *dm = None;
        }
    } else if op == 28 {
        *draw_marks.lock().unwrap() = None;
    } else if op == 22
        && let Some(entry) = parse_find_request(request)
    {
        let out = entry["output"].as_u64().unwrap_or(0);
        let mut fm = find_marks.lock().unwrap();
        fm.retain(|e| e["output"].as_u64() != Some(out));
        if entry["boxes"].as_array().is_some_and(|b| !b.is_empty()) {
            fm.push(entry);
        }
    } else if matches!(op, 2 | 9) {
        find_marks.lock().unwrap().clear();
        *draw_marks.lock().unwrap() = None;
    } else if matches!(op, 6 | 13 | 18 | 20 | 29) {
        // Scroll (6 wheel, 13 axis), window ops (18), anchored marks (20) and
        // explicit hide-find (29) invalidate cached output-level FIND boxes.
        find_marks.lock().unwrap().clear();
    } else if op == 32
        && let Some(entry) = parse_launcher_request(request)
    {
        *launcher.lock().unwrap() = Some(entry);
    }
}

fn prune_stale_overlays(
    generation: u64,
    rendered_layers: Option<u64>,
    world_marks: Option<u32>,
    has_anchored_strokes: bool,
    find_marks: &Mutex<Vec<Value>>,
    draw_marks: &Mutex<Option<Value>>,
) -> (Vec<Value>, Option<Value>) {
    // Note: OVERLAY_RENDER's `rendered_painted` counts only window-anchored ANCHOR
    // strokes (`overlay->ink[].count`), never output-level FIND or DRAW marks, so it
    // must NOT be used to drop FIND or DRAW. Use compositor WORLD's `marks` count
    // (`world_head.visible` bits 0-15) and `rendered_layers` instead.
    let find_retired = world_marks == Some(0) || rendered_layers == Some(0) || has_anchored_strokes;
    let find_list = {
        let mut fm = find_marks.lock().unwrap();
        if find_retired {
            fm.clear();
        } else {
            fm.retain(|e| e["generation"].as_u64() == Some(generation));
        }
        fm.clone()
    };
    let draw_val = {
        let mut dm = draw_marks.lock().unwrap();
        if dm
            .as_ref()
            .is_some_and(|e| e["generation"].as_u64() != Some(generation))
        {
            *dm = None;
        }
        dm.clone()
    };
    (find_list, draw_val)
}

fn find_marks_by_output(find_list: &[Value], preferred_output: u64) -> (Vec<Value>, Value) {
    let mut ordered = Vec::with_capacity(find_list.len());
    let mut by_output = serde_json::Map::new();
    for entry in find_list {
        let out_id = entry["output"].as_u64().unwrap_or(0);
        if preferred_output != 0 && out_id == preferred_output {
            ordered.push(entry.clone());
        }
    }
    for entry in find_list {
        let out_id = entry["output"].as_u64().unwrap_or(0);
        if preferred_output == 0 || out_id != preferred_output {
            ordered.push(entry.clone());
        }
        by_output
            .entry(out_id.to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(entry.clone());
    }
    (ordered, Value::Object(by_output))
}

fn asynchronous(socket: Socket) -> UnixDatagram {
    socket.set_nonblocking(true).unwrap();
    UnixDatagram::from_std(socket).unwrap()
}

fn control_pair() -> (Socket, Socket) {
    use nix::sys::socket::{AddressFamily, SockFlag, SockType, socketpair};
    let (worker, relay) = socketpair(
        AddressFamily::Unix,
        SockType::SeqPacket,
        None,
        SockFlag::SOCK_CLOEXEC,
    )
    .unwrap();
    (worker.into(), relay.into())
}

fn delayed_pixels(source: &OwnedFd, delay: Duration) -> (OwnedFd, Option<(File, File)>) {
    if delay.is_zero() {
        return (source.try_clone().unwrap(), None);
    }
    let worker =
        rustix::fs::memfd_create(c"ghost-lab-frames", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let live = File::from(source.try_clone().unwrap());
    let delayed = File::from(worker.try_clone().unwrap());
    delayed.set_len(live.metadata().unwrap().len()).unwrap();
    (worker, Some((live, delayed)))
}

fn spawn_frame_relay(
    stream: UnixDatagram,
    to_worker: UnixDatagram,
    to_probe: Option<Socket>,
    delay: Duration,
    pixels: Option<(File, File)>,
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
    let (live, delayed) = pixels.expect("a private pixel file for delayed frames");
    let (tx, mut rx) = mpsc::channel(32);
    tokio::spawn(async move {
        let mut packet = [0; 257];
        while let Ok(256) = stream.recv(&mut packet).await {
            if let Some(probe) = &to_probe {
                let _ = probe.send(&packet[..256]);
            }
            let mut copy = [0u8; 256];
            copy.copy_from_slice(&packet[..256]);
            let due = Instant::now() + delay;
            if let Ok(pixels) = compositor::RelayPixels::read(&live, &copy) {
                match tx.try_send((due, copy, pixels)) {
                    Err(mpsc::error::TrySendError::Closed(_)) if to_probe.is_none() => break,
                    _ => {}
                }
            }
        }
    });
    tokio::spawn(async move {
        while let Some((due, packet, pixels)) = rx.recv().await {
            tokio::time::sleep_until(due).await;
            if pixels.publish(&delayed).is_err() || to_worker.send(&packet).await.is_err() {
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
    let (worker, worker_link) = control_pair();
    let (worker_frames, to_worker) = Socket::pair().unwrap();
    spawn_control_relay(
        asynchronous(Socket::from(control)),
        asynchronous(worker_link),
        delay.reply,
    );
    let (worker_pixels, relay_pixels) = delayed_pixels(&pixels, delay.frame);
    spawn_frame_relay(
        asynchronous(Socket::from(frames)),
        asynchronous(to_worker),
        None,
        delay.frame,
        relay_pixels,
    );
    compositor::install(compositor::Descriptors([
        worker.into(),
        worker_frames.into(),
        stop,
        worker_pixels,
    ]));
}

impl Probe {
    pub fn install(store: Arc<ghost_core::store::Store>) -> Self {
        let delay = RelayDelay::from_env();
        let [control, frames, stop, pixels] = compositor::adopted().unwrap().0;
        let (worker, worker_link) = control_pair();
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
        let find_marks: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let find_proxy = find_marks.clone();
        let draw_marks: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let draw_proxy = draw_marks.clone();
        let launcher: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let launcher_proxy = launcher.clone();
        let drawn_answers: Arc<Mutex<DrawnAnswerLog>> =
            Arc::new(Mutex::new(DrawnAnswerLog::default()));
        let answers_proxy = drawn_answers.clone();
        tokio::spawn(async move {
            let mut a = [0; 4096];
            let mut b = [0; 128];
            let mut response = vec![0; 65536];
            loop {
                let (from_worker, len) = tokio::select! {
                    r = worker_link.recv(&mut a) => match r {
                        Ok(n) if n >= 80 => (true, n),
                        _ => break,
                    },
                    r = probe_link.recv(&mut b) => match r {
                        Ok(n) if n >= 80 => (false, n),
                        _ => break,
                    },
                };
                let (source, request) = if from_worker {
                    (&worker_link, &a[..len])
                } else {
                    (&probe_link, &b[..len])
                };
                let op = u64::from_le_bytes(request[..8].try_into().unwrap());
                if !from_worker {
                    assert!(
                        matches!(op, 1 | 8 | 17 | 18 | 21 | 25 | 30 | 31),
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
                if n >= 96 && response[..8] == [0; 8] {
                    let seen_ns = now_ns();
                    if from_worker && op == 37 {
                        answers_proxy.lock().unwrap().record_answer_op(
                            request,
                            &response[..n],
                            seen_ns,
                        );
                    } else if op == 31 {
                        answers_proxy
                            .lock()
                            .unwrap()
                            .record_world_reply(&response[..n], seen_ns);
                    }
                }
                if from_worker && n >= 8 && response[..8] == [0; 8] {
                    update_cached_overlays(op, request, &find_proxy, &draw_proxy, &launcher_proxy);
                }
                if source.send(&response[..n]).await.is_err() {
                    break;
                }
            }
            let _ = upstream.shutdown(std::net::Shutdown::Both);
        });
        to_probe.set_nonblocking(true).unwrap();
        let to_worker = asynchronous(to_worker);
        let (worker_pixels, relay_pixels) = delayed_pixels(&pixels, delay.frame);
        spawn_frame_relay(stream, to_worker, Some(to_probe), delay.frame, relay_pixels);
        compositor::install(compositor::Descriptors([
            worker.into(),
            worker_frames.into(),
            stop.try_clone().unwrap(),
            worker_pixels,
        ]));
        let connection =
            compositor::attach([probe.into(), probe_frames.into(), stop, pixels]).unwrap();
        Self {
            connection,
            uncertain,
            journal,
            find_marks,
            draw_marks,
            launcher,
            drawn_answers,
            tracked_window_pids: Mutex::new(std::collections::HashSet::new()),
        }
    }

    fn record_world_pids(&self, world: &compositor::World) {
        let mut set = self.tracked_window_pids.lock().unwrap();
        for (w, &pid) in world.windows.iter().zip(world.pids.iter()) {
            if w.id != 0 && pid > 1 {
                set.insert(pid);
            }
        }
    }

    pub fn begin_step(&self) {
        self.journal.begin_step();
        self.drawn_answers.lock().unwrap().begin_step();
    }

    pub fn finish_step(&self) -> Value {
        self.journal.finish_step()
    }

    /// Snapshot all currently open compositor windows `(id, app, title)` including
    /// minimized ones, used to verify a clean session before each scenario starts.
    pub fn open_windows(&mut self) -> Vec<(u64, String, String)> {
        let Ok(world) = self.connection.client.world() else {
            return Vec::new();
        };
        world
            .windows
            .into_iter()
            .filter(|w| w.id != 0)
            .map(|w| (w.id, w.app_id, w.title))
            .collect()
    }

    /// Close every open window between scenarios (including minimized ones,
    /// stand-in windows started by the compositor launcher, and late-appearing
    /// windows), terminating only exact compositor-reported window PIDs if
    /// polite close fails, and verify the session stays empty across two
    /// consecutive clean polls before the next scenario starts.
    pub async fn close_all_windows(&mut self) -> bool {
        let ancestors = ancestor_pids();
        let current_uid = proc_uid(std::process::id()).unwrap_or(u32::MAX);
        let polite_deadline = Instant::now() + Duration::from_millis(1600);
        let hard_deadline = Instant::now() + Duration::from_millis(5000);
        let mut clean_polls = 0u8;
        let mut sent_sigterm = false;
        let mut sent_sigkill = false;
        while Instant::now() < hard_deadline {
            let Ok(world) = self.connection.client.world() else {
                break;
            };
            self.record_world_pids(&world);
            let open_wins: Vec<(u64, String, String, u32)> = world
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| w.id != 0)
                .map(|(idx, w)| {
                    let pid = world.pids.get(idx).copied().unwrap_or(0);
                    (w.id, w.app_id.clone(), w.title.clone(), pid)
                })
                .collect();
            if open_wins.is_empty() {
                clean_polls += 1;
                if clean_polls >= 2 {
                    self.find_marks.lock().unwrap().clear();
                    *self.draw_marks.lock().unwrap() = None;
                    *self.launcher.lock().unwrap() = None;
                    self.drawn_answers.lock().unwrap().clear_all();
                    self.tracked_window_pids.lock().unwrap().clear();
                    return true;
                }
                sleep(Duration::from_millis(200)).await;
                continue;
            }
            clean_polls = 0;
            if Instant::now() < polite_deadline {
                if let Some((wid, _, _, _)) = open_wins.first() {
                    let _ = self.connection.client.window_on(
                        world.epoch,
                        world.generation,
                        *wid,
                        compositor::WindowOp::Close,
                    );
                }
                sleep(Duration::from_millis(80)).await;
                continue;
            }
            // Polite close did not clear these windows (e.g. launcher-spawned stand-ins
            // such as org.ghost.calculator). Terminate ONLY the exact PIDs reported by
            // the compositor for these leftover windows (never broad matching).
            let mut candidate_pids: Vec<u32> = open_wins
                .iter()
                .map(|(_, _, _, pid)| *pid)
                .filter(|&p| p > 1)
                .collect();
            candidate_pids.extend(self.tracked_window_pids.lock().unwrap().iter().copied());
            let target_pids = safe_window_pids_to_signal(
                &candidate_pids,
                current_uid,
                &ancestors,
                proc_uid,
                proc_comm,
            );
            if !sent_sigterm && !target_pids.is_empty() {
                sent_sigterm = true;
                for pid in &target_pids {
                    let desc = open_wins
                        .iter()
                        .find(|(_, _, _, p)| p == pid)
                        .map(|(wid, app, title, _)| {
                            format!("wid={wid} app={app:?} title={title:?}")
                        })
                        .unwrap_or_else(|| "tracked scenario window".to_owned());
                    eprintln!("e2e cleanup: SIGTERM leftover window pid={pid} ({desc})");
                    let _ = nix::sys::signal::kill(
                        nix::unistd::Pid::from_raw(*pid as i32),
                        nix::sys::signal::Signal::SIGTERM,
                    );
                }
                sleep(Duration::from_millis(450)).await;
                continue;
            }
            if !sent_sigkill && !target_pids.is_empty() {
                sent_sigkill = true;
                for pid in &target_pids {
                    eprintln!("e2e cleanup: SIGKILL leftover window pid={pid}");
                    let _ = nix::sys::signal::kill(
                        nix::unistd::Pid::from_raw(*pid as i32),
                        nix::sys::signal::Signal::SIGKILL,
                    );
                }
                sleep(Duration::from_millis(250)).await;
                continue;
            }
            sleep(Duration::from_millis(120)).await;
        }
        self.find_marks.lock().unwrap().clear();
        *self.draw_marks.lock().unwrap() = None;
        *self.launcher.lock().unwrap() = None;
        self.drawn_answers.lock().unwrap().clear_all();
        self.tracked_window_pids.lock().unwrap().clear();
        self.open_windows().is_empty()
    }

    pub fn snapshot(&mut self, state: &Value) -> Value {
        let c = &mut self.connection;
        let mut facts = json!({"scene":null,"marks":null,"launcher":null,"world":null,"drawn_answers":[],"stop_released":false});
        let beat = c.client.heartbeat().expect("probe heartbeat");
        facts["generation"] = json!(beat.generation);
        facts["idle"] = json!(
            beat.status == 0
                && self.uncertain.load(std::sync::atomic::Ordering::Relaxed) != beat.generation
        );
        let world_snap = c.client.world().ok();
        let world_marks = world_snap.as_ref().map(|w| w.marks);
        let world_marks_zero = world_marks == Some(0);
        let mut preferred_output = 0u64;
        let mut expected_outputs = 1usize;
        let mut output_scales = serde_json::Map::new();
        if let Some(w) = &world_snap {
            expected_outputs = w.outputs.len().max(1);
            for out in &w.outputs {
                output_scales.insert(out.id.to_string(), json!(out.scale_milli));
            }
            // Prefer the output hosting the primary markable fixture window (debate/gallery/
            // tutorial/chat), falling back to the focused window's output or focused_output.
            preferred_output = w
                .windows
                .iter()
                .find(|win| {
                    win.id != 0
                        && matches!(
                            fixture_id(state, &win.title),
                            Some("debate" | "gallery" | "tutorial" | "chat")
                        )
                })
                .or_else(|| w.windows.iter().find(|win| win.id != 0 && win.focused))
                .map(|win| win.output)
                .filter(|&o| o != 0)
                .unwrap_or(w.focused_output);
            {
                let mut set = self.tracked_window_pids.lock().unwrap();
                for (win, &pid) in w.windows.iter().zip(w.pids.iter()) {
                    if win.id != 0 && pid > 1 {
                        set.insert(pid);
                    }
                }
            }
            facts["world"] = json!({
                "marks": w.marks,
                "list_drawn": w.list,
                "focused_output": w.focused_output,
                "field": w.field,
                "field_flags": w.field_flags,
            });
        }
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            let after = now_ns();
            if c.client
                .request_paired_all(beat.generation)
                .or_else(|_| c.client.sample())
                .is_err()
            {
                break;
            }
            let mut frames: Vec<Box<compositor::Image>> = Vec::new();
            let mut seen_outputs = std::collections::HashSet::new();
            let collect_end = (Instant::now() + Duration::from_millis(500)).min(end);
            while Instant::now() < collect_end {
                match c.observer.receive() {
                    Ok(compositor::Update::Scene(i))
                        if i.stamp.sample_ns >= after && i.stamp.commit != 0 =>
                    {
                        let out_id = i.stamp.output;
                        output_scales
                            .entry(out_id.to_string())
                            .or_insert_with(|| json!(i.stamp.scale_milli));
                        seen_outputs.insert(out_id);
                        frames.push(i);
                        if (preferred_output != 0 && out_id == preferred_output)
                            || seen_outputs.len() >= expected_outputs
                        {
                            break;
                        }
                    }
                    Ok(_) if Instant::now() < collect_end => continue,
                    _ => break,
                }
            }
            let image = if preferred_output != 0 {
                frames
                    .iter()
                    .position(|f| f.stamp.output == preferred_output)
                    .map(|idx| frames.swap_remove(idx))
                    .or_else(|| frames.pop())
            } else {
                frames.pop()
            };
            let Some(image) = image else { continue };
            let Ok(windows) = c.client.windows(&image) else {
                continue;
            };
            let content_by_id: std::collections::HashMap<u64, [i32; 4]> =
                image.windows.iter().map(|g| (g.id, g.content)).collect();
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
                let mut row = json!({"id":w.id,"fixture_id":id,"output":w.output,"focused":w.focused,"minimized":w.minimized,"x":x,"y":y,"w":width,"h":height,"output_name":w.output_name,"app":w.app_id,"title":w.title});
                if let Some(&[cx, cy, cw, ch]) = content_by_id.get(&w.id)
                    && let Some(obj) = row.as_object_mut()
                {
                    obj.insert("content_x".into(), json!(cx));
                    obj.insert("content_y".into(), json!(cy));
                    obj.insert("content_w".into(), json!(cw));
                    obj.insert("content_h".into(), json!(ch));
                }
                rows.push(row);
            }
            facts["scene"] = json!({"focused_window":focused,"windows":rows});
            // A modal can own the keyboard while marks still belong to the
            // underlying debate, chat or canvas.
            let target_win = windows
                .iter()
                .find(|w| {
                    w.id != 0
                        && matches!(
                            fixture_id(state, &w.title),
                            Some("debate" | "gallery" | "tutorial" | "chat")
                        )
                })
                .or_else(|| target.and_then(|tid| windows.iter().find(|w| w.id == tid)));
            let id = target_win.map(|w| w.id);
            let target_output = target_win
                .map(|w| w.output)
                .filter(|&o| o != 0)
                .unwrap_or(image.stamp.output);
            let rendered = c.client.rendered_marks(image.stamp, id.unwrap_or(0)).ok();
            let rendered_layers = if world_marks_zero && rendered.is_none() {
                Some(0)
            } else {
                rendered.map(|[layers, _]| layers)
            };
            let rendered_painted = rendered.map(|[_, painted]| painted);
            if let Some(id) = id {
                let Ok(marks) = c.client.marks(&image, id) else {
                    continue;
                };
                let strokes=marks.items.iter().map(|s|json!({"brush":s.brush,"number":s.number,"points":s.points,"label":s.text})).collect::<Vec<_>>();
                let (raw_find_list, draw_val) = prune_stale_overlays(
                    beat.generation,
                    rendered_layers,
                    world_marks,
                    !strokes.is_empty(),
                    &self.find_marks,
                    &self.draw_marks,
                );
                let (find_list, find_by_output) =
                    find_marks_by_output(&raw_find_list, target_output);
                let overlaps = marks
                    .items
                    .iter()
                    .filter(|s| overlaps_content(state, s))
                    .count();
                facts["marks"] = json!({"surface_id":id,"output":image.stamp.output,"output_scale_milli":image.stamp.scale_milli,"output_scales":Value::Object(output_scales.clone()),"style":u8::from(marks.style==compositor::Style::Blue),"anchored":!strokes.is_empty(),"strokes":strokes,"find":find_list,"find_by_output":find_by_output,"drawing":draw_val,"rendered_layers":rendered_layers,"rendered_painted":rendered_painted,"overlap_violations":overlaps});
            } else {
                let (raw_find_list, draw_val) = prune_stale_overlays(
                    beat.generation,
                    rendered_layers,
                    world_marks,
                    false,
                    &self.find_marks,
                    &self.draw_marks,
                );
                let (find_list, find_by_output) =
                    find_marks_by_output(&raw_find_list, target_output);
                if !find_list.is_empty() || draw_val.is_some() || rendered_layers.unwrap_or(0) > 0 {
                    facts["marks"] = json!({"surface_id":0,"output":image.stamp.output,"output_scale_milli":image.stamp.scale_milli,"output_scales":Value::Object(output_scales.clone()),"style":0,"anchored":false,"strokes":[],"find":find_list,"find_by_output":find_by_output,"drawing":draw_val,"rendered_layers":rendered_layers,"rendered_painted":rendered_painted,"overlap_violations":0});
                }
            }
            break;
        }
        let cached_launcher = self.launcher.lock().unwrap().clone();
        facts["launcher"] = launcher_from_world(
            cached_launcher.as_ref(),
            world_snap.as_ref().map(|w| w.list),
        );
        facts["drawn_answers"] = json!(self.drawn_answers.lock().unwrap().snapshot_items());
        facts
    }

    fn sample_live_scene(&mut self, timeout_ms: u64) -> Option<Box<compositor::Image>> {
        let beat = self.connection.client.heartbeat().ok()?;
        let after = now_ns();
        self.connection
            .client
            .request_paired_all(beat.generation)
            .or_else(|_| self.connection.client.sample())
            .ok()?;
        let end = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < end {
            match self.connection.observer.receive() {
                Ok(compositor::Update::Scene(img))
                    if img.stamp.sample_ns >= after && img.stamp.commit != 0 =>
                {
                    return Some(img);
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        None
    }

    /// Hash the focused window's content-region pixels before a step so post-step
    /// frame polling can verify that new content actually painted before capturing.
    pub fn capture_content_hash(&mut self) -> Option<u64> {
        let img = self.sample_live_scene(500)?;
        let region = focused_content_rect(&mut self.connection.client, &img);
        let pixels = img.plain.as_deref().unwrap_or(&img.pixels);
        Some(content_region_pixel_hash(
            pixels,
            img.stride,
            img.stamp.size,
            region,
        ))
    }

    /// Poll live compositor frames until the focused window's text/content region
    /// changes relative to `before_hash` (or `limit_ms` elapses), then save a PNG
    /// of the painted frame. Returns `(saved_paths, wait_ms, changed)`.
    pub async fn wait_for_paint_and_capture(
        &mut self,
        before_hash: Option<u64>,
        frames_dir: Option<&Path>,
        limit_ms: u64,
    ) -> (Vec<String>, u64, bool) {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(limit_ms);
        let mut last_img: Option<Box<compositor::Image>> = None;
        let mut changed = false;
        let mut stable_changed_frames = 0u8;
        let mut prev_hash: Option<u64> = None;

        loop {
            if let Some(img) = self.sample_live_scene(400) {
                let region = focused_content_rect(&mut self.connection.client, &img);
                let pixels = img.plain.as_deref().unwrap_or(&img.pixels);
                let h = content_region_pixel_hash(pixels, img.stride, img.stamp.size, region);
                let differs = before_hash.is_none_or(|b| b != h);
                if differs {
                    changed = true;
                    if prev_hash == Some(h) {
                        stable_changed_frames += 1;
                    } else {
                        stable_changed_frames = 1;
                    }
                }
                prev_hash = Some(h);
                last_img = Some(img);
                if changed && stable_changed_frames >= 2 {
                    break;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(Duration::from_millis(120)).await;
        }

        let elapsed_ms = start.elapsed().as_millis() as u64;
        let mut saved = Vec::new();
        if let (Some(dir), Some(img)) = (frames_dir, last_img) {
            let _ = std::fs::create_dir_all(dir);
            let pixels = img.plain.as_deref().unwrap_or(&img.pixels);
            let out_path = dir.join(format!(
                "after-paint-{}-{}.png",
                now_ns() / 1_000_000,
                img.stamp.output
            ));
            if save_bgrx_png(
                pixels,
                img.stride,
                img.stamp.size[0],
                img.stamp.size[1],
                &out_path,
            ) {
                saved.push(out_path.display().to_string());
            }
        }
        (saved, elapsed_ms, changed)
    }
}

fn focused_content_rect(
    client: &mut compositor::Client,
    img: &compositor::Image,
) -> Option<[u32; 4]> {
    let windows = client.windows(img).ok()?;
    let focused_id = windows.iter().find(|w| w.focused && w.id != 0)?.id;
    let geom = img.windows.iter().find(|g| g.id == focused_id)?;
    let [cx, cy, cw, ch] = geom.content;
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let scale = f64::from(img.stamp.scale_milli.max(1)) / 1000.0;
    let lx = (f64::from(cx - img.stamp.origin[0]) * scale).max(0.0) as u32;
    let ly = (f64::from(cy - img.stamp.origin[1]) * scale).max(0.0) as u32;
    let lw = (f64::from(cw) * scale).max(1.0) as u32;
    let lh = (f64::from(ch) * scale).max(1.0) as u32;
    Some([lx, ly, lw, lh])
}

/// Deterministic FNV-1a hash of BGRx pixels inside `region` (clamped to frame size).
fn content_region_pixel_hash(
    pixels: &[u8],
    stride: usize,
    size: [u32; 2],
    region: Option<[u32; 4]>,
) -> u64 {
    let [fw, fh] = size;
    if fw == 0 || fh == 0 || stride < fw as usize * 4 {
        return 0;
    }
    let [rx, ry, rw, rh] = region.unwrap_or([0, 0, fw, fh]);
    let x0 = rx.min(fw);
    let y0 = ry.min(fh);
    let x1 = rx.saturating_add(rw).min(fw);
    let y1 = ry.saturating_add(rh).min(fh);
    let mut hash: u64 = 0xcbf29ce484222325;
    for y in y0..y1 {
        let row_start = y as usize * stride + x0 as usize * 4;
        let row_end = y as usize * stride + x1 as usize * 4;
        let Some(slice) = pixels.get(row_start..row_end) else {
            break;
        };
        for px in slice.as_chunks::<4>().0 {
            for &b in &px[..3] {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x100000001b3);
            }
        }
    }
    hash
}

fn save_bgrx_png(pixels: &[u8], stride: usize, width: u32, height: u32, path: &Path) -> bool {
    if width == 0 || height == 0 || stride < width as usize * 4 {
        return false;
    }
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height as usize {
        let row_start = y * stride;
        let row_end = row_start + width as usize * 4;
        let Some(row) = pixels.get(row_start..row_end) else {
            return false;
        };
        for px in row.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    let Ok(file) = File::create(path) else {
        return false;
    };
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let Ok(mut writer) = encoder.write_header() else {
        return false;
    };
    writer.write_image_data(&rgb).is_ok()
}

fn launcher_from_world(cached: Option<&Value>, list_drawn: Option<[u32; 3]>) -> Value {
    match list_drawn {
        Some([rows, page, pages]) if rows > 0 && pages > 0 => {
            let entries = cached
                .and_then(|c| c.get("entries"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            let running = cached
                .and_then(|c| c.get("running"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            let output = cached
                .and_then(|c| c.get("output"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            json!({
                "shown": true,
                "rows": rows,
                "page": page,
                "pages": pages,
                "list_drawn": [rows, page, pages],
                "output": output,
                "entries": entries,
                "running": running,
            })
        }
        Some([0, _, _]) => json!({
            "shown": false,
            "rows": 0,
            "page": 0,
            "pages": 0,
            "list_drawn": [0, 0, 0],
            "output": 0,
            "entries": [],
            "running": [],
        }),
        _ => cached.cloned().unwrap_or(Value::Null),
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

/// Resolve an optional human-recorded WAV file under `dir` (`GHOST_E2E_AUDIO_DIR`)
/// for a scenario utterance. Lookup order:
/// 1. `manifest.json` (`steps["<scenario>/step-<NN>-<UU>"]`, `steps["<scenario>/step-<NN>"]`,
///    `steps["<scenario>/step-<NN>-recover-<UU>"]`, or `utterances["<exact text>"]`).
/// 2. `<dir>/<scenario>/step-<NN>-<UU>.wav` (or `step-<NN>-recover-<UU>.wav`).
/// 3. `<dir>/<scenario>/step-<NN>.wav` (or `step-<NN>-recover.wav`) when `utt_index == 0`.
pub(super) fn resolve_recorded_wav(
    dir: &Path,
    scenario: &str,
    step_index: usize,
    recover: bool,
    utt_index: usize,
    text: &str,
) -> Option<PathBuf> {
    let manifest_path = dir.join("manifest.json");
    if let Ok(raw) = std::fs::read_to_string(&manifest_path)
        && let Ok(manifest) = serde_json::from_str::<Value>(&raw)
    {
        let kind = if recover { "-recover" } else { "" };
        let key_full = format!("{scenario}/step-{step_index:02}{kind}-{:02}", utt_index + 1);
        let key_short = format!("{scenario}/step-{step_index:02}{kind}");
        if let Some(steps) = manifest.get("steps").and_then(Value::as_object) {
            for k in [&key_full, &key_short] {
                if k == &key_short && utt_index > 0 {
                    continue;
                }
                if let Some(rel) = steps.get(k).and_then(Value::as_str) {
                    let cand = dir.join(rel);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        if let Some(rel) = manifest
            .get("utterances")
            .and_then(Value::as_object)
            .and_then(|u| u.get(text))
            .and_then(Value::as_str)
        {
            let cand = dir.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    let scen_dir = dir.join(scenario);
    let kind = if recover { "-recover" } else { "" };
    let full = scen_dir.join(format!(
        "step-{step_index:02}{kind}-{:02}.wav",
        utt_index + 1
    ));
    if full.is_file() {
        return Some(full);
    }
    if utt_index == 0 {
        let short = scen_dir.join(format!("step-{step_index:02}{kind}.wav"));
        if short.is_file() {
            return Some(short);
        }
    }
    None
}

/// Read an uncompressed PCM (16-bit signed or 32-bit float) WAV file, mix down to mono,
/// and linearly resample to 16,000 Hz `i16` samples for Parakeet recognition.
pub(super) fn load_wav_pcm_16k(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{}: not a RIFF/WAVE file", path.display()));
    }
    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        let chunk = &bytes[pos..end];
        if id == b"fmt " {
            if chunk.len() < 16 {
                return Err(format!("{}: truncated fmt chunk", path.display()));
            }
            audio_format = Some(u16::from_le_bytes([chunk[0], chunk[1]]));
            channels = Some(u16::from_le_bytes([chunk[2], chunk[3]]));
            sample_rate = Some(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            bits_per_sample = Some(u16::from_le_bytes([chunk[14], chunk[15]]));
        } else if id == b"data" {
            data_slice = Some(chunk);
        }
        pos = end + (size & 1);
    }

    let fmt = audio_format.ok_or_else(|| format!("{}: missing fmt chunk", path.display()))?;
    let ch = channels.unwrap_or(0) as usize;
    let sr = sample_rate.unwrap_or(0);
    let bps = bits_per_sample.unwrap_or(0);
    let data = data_slice.ok_or_else(|| format!("{}: missing data chunk", path.display()))?;
    if ch == 0 || sr == 0 {
        return Err(format!(
            "{}: invalid channels ({ch}) or sample rate ({sr})",
            path.display()
        ));
    }

    let mono: Vec<f32> = match (fmt, bps) {
        (1, 16) => {
            let frame_bytes = ch * 2;
            let frames = data.len() / frame_bytes;
            let mut out = Vec::with_capacity(frames);
            for f in 0..frames {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let off = f * frame_bytes + c * 2;
                    let s = i16::from_le_bytes([data[off], data[off + 1]]);
                    sum += f32::from(s) / 32768.0;
                }
                out.push(sum / ch as f32);
            }
            out
        }
        (3, 32) => {
            let frame_bytes = ch * 4;
            let frames = data.len() / frame_bytes;
            let mut out = Vec::with_capacity(frames);
            for f in 0..frames {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let off = f * frame_bytes + c * 4;
                    let s = f32::from_le_bytes([
                        data[off],
                        data[off + 1],
                        data[off + 2],
                        data[off + 3],
                    ]);
                    sum += s.clamp(-1.0, 1.0);
                }
                out.push(sum / ch as f32);
            }
            out
        }
        _ => {
            return Err(format!(
                "{}: unsupported WAV format={fmt} bits={bps} (expected 16-bit PCM or 32-bit float)",
                path.display()
            ));
        }
    };

    if mono.is_empty() {
        return Ok(Vec::new());
    }

    const TARGET_SR: u32 = 16_000;
    let resampled: Vec<f32> = if sr == TARGET_SR {
        mono
    } else {
        let ratio = sr as f64 / TARGET_SR as f64;
        let out_len = ((mono.len() as f64) / ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_len);
        let last = mono.len() - 1;
        for i in 0..out_len {
            let src = (i as f64) * ratio;
            let idx = (src.floor() as usize).min(last);
            let next = (idx + 1).min(last);
            let frac = (src - idx as f64) as f32;
            out.push(mono[idx] * (1.0 - frac) + mono[next] * frac);
        }
        out
    };

    Ok(resampled
        .into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect())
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
            crate::daemon::lock(&d.cfg).desktop_read_answers_aloud = true;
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
        let (comp_ctrl, upstream_ctrl) = control_pair();
        let (worker_ctrl, worker_link) = control_pair();
        let comp_ctrl = asynchronous(comp_ctrl);
        let worker_ctrl = asynchronous(worker_ctrl);
        spawn_control_relay(
            asynchronous(upstream_ctrl),
            asynchronous(worker_link),
            Duration::from_millis(350),
        );
        // Fake compositor echoes control packets immediately once they arrive.
        let echoed = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            while let Ok(n @ 1..) = comp_ctrl.recv(&mut buf).await {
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
        worker_ctrl.shutdown(std::net::Shutdown::Both).unwrap();
        timeout(Duration::from_millis(1), echoed)
            .await
            .expect("worker shutdown reaches the compositor")
            .unwrap();

        // 2. Frame relay delays announcements by frame_delay (1100 ms) in FIFO order
        //    without serializing simultaneous multi-output frames.
        let (comp_frames, stream) = Socket::pair().unwrap();
        let (worker_frames, to_worker) = Socket::pair().unwrap();
        let comp_frames = asynchronous(comp_frames);
        let worker_frames = asynchronous(worker_frames);
        let delay = Duration::from_millis(1100);
        let live =
            rustix::fs::memfd_create(c"ghost-test-live", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
        let file = File::from(live.try_clone().unwrap());
        file.set_len(8 * 36 * 1024 * 1024).unwrap();
        let (worker_pixels, relay_pixels) = delayed_pixels(&live, delay);
        let worker_pixels = File::from(worker_pixels);
        spawn_frame_relay(
            asynchronous(stream),
            asynchronous(to_worker),
            None,
            delay,
            relay_pixels,
        );
        use std::os::unix::fs::FileExt;
        file.write_all_at(&[1, 0, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0], 0)
            .unwrap();
        let mut f1 = [0u8; 256];
        f1[0] = 1;
        f1[16] = 1;
        f1[88] = 1;
        f1[112] = 4;
        let mut f2 = [0u8; 256];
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
        file.write_all_at(&[2, 0, 0, 0, 0, 0, 0, 0, 99, 0, 0, 0], 0)
            .unwrap();
        let n1 = timeout(Duration::from_millis(100), worker_frames.recv(&mut got_f))
            .await
            .expect("first frame should arrive at ~1100 ms")
            .unwrap();
        assert_eq!((n1, got_f[0]), (256, 1));
        let mut copied = [0; 12];
        worker_pixels.read_exact_at(&mut copied, 0).unwrap();
        assert_eq!((copied[0], copied[8]), (1, 42));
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
        let (traces, lines, late) = wait_for_utterance(&mut rx, &spoken, 0, 1000, 1, move || {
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
        assert!(late.is_empty());

        // 2. Single-endpoint wordless dictation-buffer trace completes promptly.
        tx.send(Trace {
            kind: "dictating",
            outcome: None,
            said: String::new(),
            endpoint_ns: 2000,
            final_ns: 2100,
            ..Default::default()
        })
        .unwrap();
        let began = Instant::now();
        let h = heard.clone();
        let (traces, lines, late) = wait_for_utterance(&mut rx, &spoken, 0, 1500, 1, move || {
            h.load(std::sync::atomic::Ordering::Relaxed)
        })
        .await;
        let elapsed = began.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "wordless dictation trace stalled for {elapsed:?}"
        );
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].kind, "dictating");
        assert!(lines.is_empty());
        assert!(late.is_empty());

        // 3. Two-endpoint dictation utterance (e.g. poc-258 step 3: "Write this down for me.
        //    Ghost types every word I say.") whose first endpoint emitted a wordless dictation
        //    trace before playback finished, while the second endpoint arrives 800 ms later
        //    (> 350 ms TRACE_SETTLE). Must wait for both endpoints before snapshotting HEARD.
        assert_eq!(
            expected_sentence_endpoints("Write this down for me. Ghost types every word I say."),
            2
        );
        let heard2 = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        tx.send(Trace {
            kind: "dictating",
            outcome: None,
            said: String::new(),
            endpoint_ns: 5100,
            final_ns: 5200,
            ..Default::default()
        })
        .unwrap();
        let tx_later = tx.clone();
        let heard_later = heard2.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(800)).await;
            heard_later.store(2, std::sync::atomic::Ordering::Relaxed);
            tx_later
                .send(Trace {
                    kind: "dictating",
                    outcome: None,
                    said: String::new(),
                    endpoint_ns: 5900,
                    final_ns: 6000,
                    ..Default::default()
                })
                .unwrap();
        });
        let began = Instant::now();
        let h2 = heard2.clone();
        let (traces, lines, late) = wait_for_utterance(&mut rx, &spoken, 0, 5000, 2, move || {
            h2.load(std::sync::atomic::Ordering::Relaxed)
        })
        .await;
        let elapsed = began.elapsed();
        assert_eq!(
            heard2.load(std::sync::atomic::Ordering::Relaxed),
            2,
            "must capture the second recognizer endpoint before snapshotting HEARD"
        );
        assert_eq!(traces.len(), 2, "must collect both dictation traces");
        assert!(lines.is_empty());
        assert!(late.is_empty());
        assert!(
            elapsed >= Duration::from_millis(1100) && elapsed < Duration::from_secs(2),
            "two-endpoint wait finished at unexpected elapsed {elapsed:?}"
        );

        // 4. Two-sentence utterance merged into a single recognizer endpoint settles
        //    after ENDPOINT_SETTLE (~2 s) rather than stalling until MAX_WAIT (30 s).
        let heard_merged = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        tx.send(Trace {
            kind: "dictating",
            outcome: None,
            said: String::new(),
            endpoint_ns: 7100,
            final_ns: 7200,
            ..Default::default()
        })
        .unwrap();
        let began = Instant::now();
        let hm = heard_merged.clone();
        let (traces, _, late) = wait_for_utterance(&mut rx, &spoken, 0, 7000, 2, move || {
            hm.load(std::sync::atomic::Ordering::Relaxed)
        })
        .await;
        let elapsed = began.elapsed();
        assert_eq!(traces.len(), 1);
        assert!(late.is_empty());
        assert!(
            elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
            "merged-endpoint settle elapsed {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn late_wordless_trace_from_previous_utterance_is_attributed_back_not_to_current_step() {
        use crate::desktop::seat::Outcome;

        // Reproduces VERIFY's slow-profile bug: step k+1 ("Ghost, stop dictating.")
        // begins at step_started_ns = 10_000_000_000. A leftover wordless dictation
        // trace from step k (endpoint_ns = 9_200_000_000 < step_started_ns) arrives
        // at t = 50 ms, while the real Type (Verified) trace for step k+1 arrives at
        // t = 2_000 ms (> 1.5 s drain, well inside the 15 s limit).
        let step_started_ns = 10_000_000_000u64;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let tx_bg = tx.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(50)).await;
            tx_bg
                .send(Trace {
                    kind: "dictating",
                    outcome: None,
                    bubbles: 1,
                    endpoint_ns: 9_200_000_000,
                    final_ns: 9_800_000_000,
                    ..Default::default()
                })
                .unwrap();
            sleep(Duration::from_millis(1950)).await;
            tx_bg
                .send(Trace {
                    kind: "type",
                    outcome: Some(Outcome::Verified),
                    said: "Typed dictation.".into(),
                    endpoint_ns: 11_100_000_000,
                    final_ns: 11_900_000_000,
                    ..Default::default()
                })
                .unwrap();
        });

        let (collected, late) = collect_step_trace(
            &mut rx,
            step_started_ns,
            Duration::from_secs(15),
            Duration::from_millis(1500),
        )
        .await;
        let got = collected.expect("must wait for current step's own Type trace");
        assert_eq!(got.kind, "type");
        assert_eq!(got.outcome, Some(Outcome::Verified));
        assert_eq!(late.len(), 1, "late wordless trace must be separated");
        assert_eq!(late[0].kind, "dictating");

        // Attributing `late` attaches it back to the previous step in `results`.
        let mut results = vec![(
            "The quick brown fox.".to_string(),
            Trace {
                kind: "dictating",
                bubbles: 1,
                ..Default::default()
            },
            9_000_000_000,
            Ok(()),
        )];
        attribute_late_traces(&mut results, &late);
        assert_eq!(results[0].1.bubbles, 2);

        // Same invariant in wait_for_utterance: a late previous-step trace never
        // triggers early exit before the current step's own trace arrives.
        let spoken = Spoken::default();
        let heard = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tx_bg2 = tx.clone();
        let h_bg2 = heard.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(50)).await;
            tx_bg2
                .send(Trace {
                    kind: "dictating",
                    outcome: None,
                    endpoint_ns: 9_500_000_000,
                    final_ns: 9_700_000_000,
                    ..Default::default()
                })
                .unwrap();
            sleep(Duration::from_millis(750)).await;
            h_bg2.store(1, std::sync::atomic::Ordering::Relaxed);
            tx_bg2
                .send(Trace {
                    kind: "type",
                    outcome: Some(Outcome::Verified),
                    endpoint_ns: 10_600_000_000,
                    final_ns: 10_750_000_000,
                    ..Default::default()
                })
                .unwrap();
        });
        let h2 = heard.clone();
        let (traces, lines, late2) =
            wait_for_utterance(&mut rx, &spoken, 0, step_started_ns, 1, move || {
                h2.load(std::sync::atomic::Ordering::Relaxed)
            })
            .await;
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].kind, "type");
        assert_eq!(traces[0].outcome, Some(Outcome::Verified));
        assert_eq!(late2.len(), 1);
        assert_eq!(late2[0].kind, "dictating");
        assert!(lines.is_empty());
    }

    #[test]
    fn parse_find_request_decodes_output_generation_first_and_boxes() {
        let mut req = vec![0u8; 80 + 2 * 8];
        req[0..8].copy_from_slice(&22u64.to_le_bytes()); // FIND
        req[8..16].copy_from_slice(&3u64.to_le_bytes()); // output
        req[32..40].copy_from_slice(&7u64.to_le_bytes()); // generation
        req[48..56].copy_from_slice(&1i64.to_le_bytes()); // first badge number
        for (idx, box_vals) in [[180u16, 150, 48, 18], [180, 270, 52, 18]]
            .iter()
            .enumerate()
        {
            let off = 80 + idx * 8;
            for (j, v) in box_vals.iter().enumerate() {
                req[off + j * 2..off + j * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
        }
        let parsed = parse_find_request(&req).expect("valid op 22 FIND request");
        assert_eq!(parsed["output"], 3);
        assert_eq!(parsed["generation"], 7);
        assert_eq!(parsed["first"], 1);
        assert_eq!(
            parsed["boxes"],
            json!([[180, 150, 48, 18], [180, 270, 52, 18]])
        );
        // Truncated box payload is rejected.
        assert!(parse_find_request(&req[..83]).is_none());
    }

    #[test]
    fn parse_draw_request_decodes_output_generation_and_strokes() {
        let label = b"Calculator\nTerminal\nFiles";
        let mut req = vec![0u8; 80];
        req[0..8].copy_from_slice(&15u64.to_le_bytes()); // DRAW
        req[8..16].copy_from_slice(&3u64.to_le_bytes()); // output
        req[32..40].copy_from_slice(&9u64.to_le_bytes()); // generation
        // Stroke header: brush=10 (FACTS), count=2 points, number=0, bytes=label.len()
        req.extend_from_slice(&[10, 2, 0, label.len() as u8]);
        for v in [40u16, 40, 320, 240] {
            req.extend_from_slice(&v.to_le_bytes());
        }
        req.extend_from_slice(label);
        let parsed = parse_draw_request(&req).expect("valid op 15 DRAW request");
        assert_eq!(parsed["output"], 3);
        assert_eq!(parsed["generation"], 9);
        let strokes = parsed["strokes"].as_array().unwrap();
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0]["brush"], 10);
        assert_eq!(strokes[0]["label"], "Calculator\nTerminal\nFiles");
        assert_eq!(strokes[0]["points"], json!([[40, 40], [320, 240]]));
        // Truncated stroke is rejected.
        assert!(parse_draw_request(&req[..req.len() - 3]).is_none());
    }

    #[test]
    fn parse_launcher_request_decodes_pages_entries_running_and_hide() {
        let mut req = vec![0u8; 80];
        req[0..8].copy_from_slice(&32u64.to_le_bytes()); // LAUNCHER
        req[8..16].copy_from_slice(&3u64.to_le_bytes()); // output
        req[48..56].copy_from_slice(&0i64.to_le_bytes()); // page
        req[56..64].copy_from_slice(&2i64.to_le_bytes()); // pages
        req.extend_from_slice(b"Calculator\n\x01Files\nTerminal\n");
        let parsed = parse_launcher_request(&req).expect("valid op 32 LAUNCHER show");
        assert_eq!(parsed["shown"], true);
        assert_eq!(parsed["output"], 3);
        assert_eq!(parsed["page"], 0);
        assert_eq!(parsed["pages"], 2);
        assert_eq!(
            parsed["entries"],
            json!(["Calculator", "Files", "Terminal"])
        );
        assert_eq!(parsed["running"], json!(["Files"]));

        // Empty literal hides the launcher.
        let mut hide = vec![0u8; 80];
        hide[0..8].copy_from_slice(&32u64.to_le_bytes());
        let hidden = parse_launcher_request(&hide).expect("valid op 32 LAUNCHER hide");
        assert_eq!(hidden["shown"], false);
        assert_eq!(hidden["entries"], json!([]));
        assert_eq!(hidden["running"], json!([]));

        // Out-of-range page is rejected.
        let mut bad = req.clone();
        bad[48..56].copy_from_slice(&2i64.to_le_bytes()); // page == pages
        assert!(parse_launcher_request(&bad).is_none());
    }

    #[test]
    fn find_marks_invalidated_by_scroll_window_anchor_and_zero_rendered_layers() {
        let mut find_req = vec![0u8; 80 + 8];
        find_req[0..8].copy_from_slice(&22u64.to_le_bytes());
        find_req[8..16].copy_from_slice(&3u64.to_le_bytes());
        find_req[32..40].copy_from_slice(&25u64.to_le_bytes());
        find_req[48..56].copy_from_slice(&1i64.to_le_bytes());
        for (j, v) in [243u16, 129, 26, 8].iter().enumerate() {
            find_req[80 + j * 2..80 + j * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }

        // Scroll (6, 13), window (18), anchor (20), and hide-find (29) all drop cached FIND boxes.
        for op in [6u64, 13, 18, 20, 29] {
            let fm = Mutex::new(Vec::new());
            let dm = Mutex::new(None);
            let ln = Mutex::new(None);
            update_cached_overlays(22, &find_req, &fm, &dm, &ln);
            assert_eq!(fm.lock().unwrap().len(), 1, "op {op} setup");
            let mut ev = vec![0u8; 80];
            ev[0..8].copy_from_slice(&op.to_le_bytes());
            update_cached_overlays(op, &ev, &fm, &dm, &ln);
            assert!(
                fm.lock().unwrap().is_empty(),
                "op {op} must invalidate cached FIND boxes"
            );
        }

        // Cycle 4 demo-06 regression: rendered_layers == 0 on step 6/7 must permanently
        // drop step 5's FIND boxes so they cannot reappear on step 8 when ANCHOR draws strokes.
        let fm = Mutex::new(Vec::new());
        let dm = Mutex::new(None);
        let ln = Mutex::new(None);
        update_cached_overlays(22, &find_req, &fm, &dm, &ln);
        let (list6, _) = prune_stale_overlays(25, Some(0), Some(0), false, &fm, &dm);
        assert!(list6.is_empty(), "rendered_layers=0 must drop FIND boxes");
        // Even if step 8 has rendered_layers=1 with anchored strokes, stale FIND stays gone.
        let (list8, _) = prune_stale_overlays(25, Some(1), Some(0), true, &fm, &dm);
        assert!(list8.is_empty(), "stale FIND must not reappear on step 8");

        // Cycle 5 paraphrase-05 regression: FIND on output 3 followed by empty FIND on output 4
        // must keep output 3's boxes when WORLD reports marks=3 and rendered_layers=1 (even though
        // OVERLAY_RENDER's anchored `rendered_painted` is 0 for output-level FIND marks).
        let fm2 = Mutex::new(Vec::new());
        let dm2 = Mutex::new(None);
        let ln2 = Mutex::new(None);
        update_cached_overlays(22, &find_req, &fm2, &dm2, &ln2);
        let mut empty_out4 = vec![0u8; 80];
        empty_out4[0..8].copy_from_slice(&22u64.to_le_bytes());
        empty_out4[8..16].copy_from_slice(&4u64.to_le_bytes());
        empty_out4[32..40].copy_from_slice(&25u64.to_le_bytes());
        empty_out4[48..56].copy_from_slice(&1i64.to_le_bytes());
        update_cached_overlays(22, &empty_out4, &fm2, &dm2, &ln2);
        let (kept, _) = prune_stale_overlays(25, Some(1), Some(3), false, &fm2, &dm2);
        assert_eq!(
            kept.len(),
            1,
            "output 3 FIND marks must survive empty output 4 search"
        );
        assert_eq!(kept[0]["output"], 3);
        let (ordered, by_out) = find_marks_by_output(&kept, 3);
        assert_eq!(ordered[0]["output"], 3);
        assert_eq!(by_out["3"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn launcher_from_world_reports_painted_list_even_without_relay_cache() {
        let shown = launcher_from_world(None, Some([5, 0, 2]));
        assert_eq!(shown["shown"], true);
        assert_eq!(shown["rows"], 5);
        assert_eq!(shown["page"], 0);
        assert_eq!(shown["pages"], 2);
        assert_eq!(shown["list_drawn"], json!([5, 0, 2]));

        let cached = json!({"shown": true, "entries": ["Calculator", "Files"], "running": ["Files"], "output": 3});
        let hidden = launcher_from_world(Some(&cached), Some([0, 0, 0]));
        assert_eq!(hidden["shown"], false);
        assert_eq!(hidden["rows"], 0);
        assert_eq!(hidden["entries"], json!([]));
    }

    #[test]
    fn recorded_wav_lookup_and_pcm_16k_resampling() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let scen = root.join("ns-b1-search-shoes");
        std::fs::create_dir_all(&scen).unwrap();

        // Write a 48 kHz stereo 16-bit PCM WAV with a 0.1s sine tone and a trailing LIST chunk.
        let sr = 48_000u32;
        let ch = 2u16;
        let frames = (sr / 10) as usize;
        let mut pcm_bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let s = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 12000.0) as i16;
            pcm_bytes.extend_from_slice(&s.to_le_bytes());
            pcm_bytes.extend_from_slice(&s.to_le_bytes());
        }
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        let riff_size = (4 + 8 + 16 + 8 + pcm_bytes.len() + 8 + 4) as u32;
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&ch.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * u32::from(ch) * 2).to_le_bytes());
        wav.extend_from_slice(&(ch * 2).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm_bytes.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm_bytes);
        wav.extend_from_slice(b"JUNK");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 4]);

        let step_wav = scen.join("step-01.wav");
        std::fs::write(&step_wav, &wav).unwrap();

        let found = resolve_recorded_wav(
            root,
            "ns-b1-search-shoes",
            1,
            false,
            0,
            "Search for new shoes.",
        );
        assert_eq!(found.as_deref(), Some(step_wav.as_path()));
        assert!(resolve_recorded_wav(root, "ns-b1-search-shoes", 2, false, 0, "Other").is_none());

        // Manifest utterance fallback resolves by exact text.
        let by_text = root.join("custom.wav");
        std::fs::write(&by_text, &wav).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            r#"{"utterances":{"Open the calculator.":"custom.wav"}}"#,
        )
        .unwrap();
        let found_m = resolve_recorded_wav(
            root,
            "ns-a1-open-calculator",
            1,
            false,
            0,
            "Open the calculator.",
        );
        assert_eq!(found_m.as_deref(), Some(by_text.as_path()));

        // Resampled 48 kHz stereo -> 16 kHz mono should produce ~1600 samples with non-zero audio.
        let samples = load_wav_pcm_16k(&step_wav).expect("valid wav");
        assert!(
            (1590..=1610).contains(&samples.len()),
            "got {} samples",
            samples.len()
        );
        assert!(samples.iter().any(|&s| s.unsigned_abs() > 5000));
    }

    #[test]
    fn drawn_answer_log_captures_retired_questions_and_world_ink_without_carryover() {
        let mut log = DrawnAnswerLog::default();
        log.begin_step();

        // Build an op 37 ANSWER Show(Question, "Which IDE: VS Code or Cursor?") request + reply.
        let mut req_show = vec![0u8; 80];
        req_show[0..8].copy_from_slice(&37u64.to_le_bytes());
        req_show[8..16].copy_from_slice(&1u64.to_le_bytes()); // output 1
        req_show[48..56].copy_from_slice(&2i64.to_le_bytes()); // ANSWER_QUESTION = 2
        req_show[64..72].copy_from_slice(&0u64.to_le_bytes()); // anchor 0
        req_show.push(0u8); // 0 geometry rects
        req_show.extend_from_slice(b"Which IDE: VS Code or Cursor?");
        let mut rep_show = vec![0u8; 96];
        rep_show[80..88].copy_from_slice(&42u64.to_le_bytes()); // token 42 in word 10

        log.record_answer_op(&req_show, &rep_show, 1_000);

        // WORLD reply enriches compositor-attested ink while the question is showing.
        let mut world_rep = vec![0u8; 96 + 64]; // 0 outputs, 0 windows
        let mut fact = vec![0u8; 3064];
        fact[0..8].copy_from_slice(&2u64.to_le_bytes()); // question
        fact[8..16].copy_from_slice(&0u64.to_le_bytes()); // anchor
        fact[16..24].copy_from_slice(&1u64.to_le_bytes()); // output
        fact[24..32].copy_from_slice(&1u64.to_le_bytes()); // showing = true
        for (i, v) in [12u32, 30, 220, 44].iter().enumerate() {
            fact[32 + i * 4..36 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let msg = b"Which IDE: VS Code or Cursor?";
        fact[48..48 + msg.len()].copy_from_slice(msg);
        fact[3056..3064].copy_from_slice(&42u64.to_le_bytes()); // token 42
        world_rep.extend_from_slice(&fact);
        log.record_world_reply(&world_rep, 1_031);

        // Question retires via Resolve (-2) before step end (e.g. answered quickly).
        let mut req_resolve = vec![0u8; 80];
        req_resolve[0..8].copy_from_slice(&37u64.to_le_bytes());
        req_resolve[48..56].copy_from_slice(&(-2i64).to_le_bytes());
        let rep_ok = vec![0u8; 96];
        log.record_answer_op(&req_resolve, &rep_ok, 1_500);

        // End-of-step WORLD has 0 answers, yet step_items STILL records the question with times & ink!
        let empty_world = vec![0u8; 96 + 64];
        log.record_world_reply(&empty_world, 2_000);

        let items = log.snapshot_items();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0]["kind"], "question");
        assert_eq!(items[0]["text"], "Which IDE: VS Code or Cursor?");
        assert_eq!(items[0]["showing"], false);
        assert_eq!(items[0]["ink"], json!([12, 30, 220, 44]));
        assert_eq!(items[0]["first_seen_ns"], 1_000);
        assert_eq!(items[0]["last_seen_ns"], 1_500);

        // Next step: if token 99 was still showing from previous step, it is NOT counted in step 2.
        let mut req_carry = req_show.clone();
        req_carry[48..56].copy_from_slice(&2i64.to_le_bytes());
        let mut rep_carry = vec![0u8; 96];
        rep_carry[80..88].copy_from_slice(&99u64.to_le_bytes());
        log.record_answer_op(&req_carry, &rep_carry, 3_000);
        log.begin_step();
        let mut carry_world = vec![0u8; 96 + 64];
        let mut carry_fact = fact.clone();
        carry_fact[3056..3064].copy_from_slice(&99u64.to_le_bytes());
        carry_world.extend_from_slice(&carry_fact);
        log.record_world_reply(&carry_world, 3_100);
        assert!(
            log.snapshot_items().is_empty(),
            "carryover token must not appear in next step: {:?}",
            log.snapshot_items()
        );
    }

    #[test]
    fn leftover_window_pid_cleanup_targets_only_safe_tracked_pids() {
        let ancestors: std::collections::HashSet<u32> = [1, 100, 200].into_iter().collect();
        let uid = 1000u32;
        let candidates = [
            0,    // invalid
            1,    // init
            200,  // ancestor/self
            3001, // stand-in calculator owned by us -> KEEP
            3001, // duplicate -> deduplicated
            3002, // protected ghostd -> SKIP
            3003, // protected sway -> SKIP
            3004, // another user's PID -> SKIP
            3005, // stand-in browser owned by us -> KEEP
        ];
        let picked = safe_window_pids_to_signal(
            &candidates,
            uid,
            &ancestors,
            |p| Some(if p == 3004 { 2000 } else { uid }),
            |p| {
                Some(
                    match p {
                        3002 => "ghostd",
                        3003 => "sway",
                        _ => "python3",
                    }
                    .to_owned(),
                )
            },
        );
        assert_eq!(picked, vec![3001, 3005]);
    }

    #[test]
    fn content_region_pixel_hash_detects_text_region_paint_and_writes_valid_png() {
        let (w, h) = (16u32, 16u32);
        let stride = w as usize * 4;
        let mut frame = vec![255u8; stride * h as usize];
        let region = Some([4, 4, 8, 8]);
        let h0 = content_region_pixel_hash(&frame, stride, [w, h], region);

        // Changing a pixel OUTSIDE the text region does not change the region hash.
        frame[0] = 0;
        let h_outside = content_region_pixel_hash(&frame, stride, [w, h], region);
        assert_eq!(h0, h_outside);

        // Painting text pixels INSIDE the text region changes the hash.
        let inside = 6 * stride + 6 * 4;
        frame[inside] = 20;
        frame[inside + 1] = 20;
        frame[inside + 2] = 20;
        let h_inside = content_region_pixel_hash(&frame, stride, [w, h], region);
        assert_ne!(h0, h_inside);

        // save_bgrx_png writes a valid decodable RGB PNG of matching dimensions.
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("painted.png");
        assert!(save_bgrx_png(&frame, stride, w, h, &out));
        let dec = png::Decoder::new(std::io::BufReader::new(File::open(&out).unwrap()));
        let reader = dec.read_info().unwrap();
        assert_eq!(reader.info().width, w);
        assert_eq!(reader.info().height, h);
    }
}
