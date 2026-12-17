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

pub(super) struct Probe {
    connection: compositor::Connection,
    uncertain: Arc<std::sync::atomic::AtomicU64>,
    journal: Arc<JournalTracker>,
    find_marks: Arc<Mutex<Vec<Value>>>,
    draw_marks: Arc<Mutex<Option<Value>>>,
    launcher: Arc<Mutex<Option<Value>>>,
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
                        matches!(op, 1 | 8 | 17 | 21 | 25 | 30),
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
                if from_worker && n >= 8 && response[..8] == [0; 8] {
                    if op == 15
                        && let Some(entry) = parse_draw_request(request)
                    {
                        let mut dm = draw_proxy.lock().unwrap();
                        if entry["strokes"].as_array().is_some_and(|s| !s.is_empty()) {
                            *dm = Some(entry);
                        } else {
                            *dm = None;
                        }
                    } else if op == 28 {
                        *draw_proxy.lock().unwrap() = None;
                    } else if op == 22
                        && let Some(entry) = parse_find_request(request)
                    {
                        let out = entry["output"].as_u64().unwrap_or(0);
                        let mut fm = find_proxy.lock().unwrap();
                        fm.retain(|e| e["output"].as_u64() != Some(out));
                        if entry["boxes"].as_array().is_some_and(|b| !b.is_empty()) {
                            fm.push(entry);
                        }
                    } else if matches!(op, 2 | 9) {
                        find_proxy.lock().unwrap().clear();
                        *draw_proxy.lock().unwrap() = None;
                    } else if op == 29 {
                        find_proxy.lock().unwrap().clear();
                    } else if op == 32
                        && let Some(entry) = parse_launcher_request(request)
                    {
                        *launcher_proxy.lock().unwrap() = Some(entry);
                    }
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
        let mut facts = json!({"scene":null,"marks":null,"launcher":null,"stop_released":false});
        let beat = c.client.heartbeat().expect("probe heartbeat");
        facts["generation"] = json!(beat.generation);
        facts["idle"] = json!(
            beat.status == 0
                && self.uncertain.load(std::sync::atomic::Ordering::Relaxed) != beat.generation
        );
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
            let id = windows
                .iter()
                .find(|w| {
                    w.id != 0
                        && matches!(
                            fixture_id(state, &w.title),
                            Some("debate" | "gallery" | "tutorial" | "chat")
                        )
                })
                .map(|w| w.id)
                .or(target);
            let find_list: Vec<Value> = {
                let mut fm = self.find_marks.lock().unwrap();
                fm.retain(|e| e["generation"].as_u64() == Some(beat.generation));
                fm.clone()
            };
            let draw_val: Option<Value> = {
                let mut dm = self.draw_marks.lock().unwrap();
                if dm
                    .as_ref()
                    .is_some_and(|e| e["generation"].as_u64() != Some(beat.generation))
                {
                    *dm = None;
                }
                dm.clone()
            };
            let rendered = c.client.rendered_marks(image.stamp, id.unwrap_or(0)).ok();
            let rendered_layers = rendered.map(|[layers, _]| layers);
            let rendered_painted = rendered.map(|[_, painted]| painted);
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
                facts["marks"] = json!({"surface_id":id,"output":image.stamp.output,"output_scale_milli":image.stamp.scale_milli,"style":u8::from(marks.style==compositor::Style::Blue),"anchored":!strokes.is_empty(),"strokes":strokes,"find":find_list,"drawing":draw_val,"rendered_layers":rendered_layers,"rendered_painted":rendered_painted,"overlap_violations":overlaps});
            } else if !find_list.is_empty()
                || draw_val.is_some()
                || rendered_layers.unwrap_or(0) > 0
            {
                facts["marks"] = json!({"surface_id":0,"output":image.stamp.output,"output_scale_milli":image.stamp.scale_milli,"style":0,"anchored":false,"strokes":[],"find":find_list,"drawing":draw_val,"rendered_layers":rendered_layers,"rendered_painted":rendered_painted,"overlap_violations":0});
            }
            break;
        }
        facts["launcher"] = self.launcher.lock().unwrap().clone().unwrap_or(Value::Null);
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
}
