//! Independent observations for the scenario scorer only. The worker sends
//! heartbeats even between utterances, so a second reader on either original
//! socket could steal a reply or a frame. Forward each control exchange as a
//! unit and tee frame announcements. Stop remains the original eventfd.
use super::*;
use std::io::Write;
use std::os::unix::net::UnixDatagram as Socket;
use tokio::net::UnixDatagram;

pub(super) struct Probe {
    connection: compositor::Connection,
    uncertain: Arc<std::sync::atomic::AtomicU64>,
}

fn asynchronous(socket: Socket) -> UnixDatagram {
    socket.set_nonblocking(true).unwrap();
    UnixDatagram::from_std(socket).unwrap()
}

impl Probe {
    pub fn install() -> Self {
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
        tokio::spawn(async move {
            let mut a = [0; 4096];
            let mut b = [0; 128];
            let mut response = vec![0; 65536];
            loop {
                let (source, request) = tokio::select! {
                    n=worker_link.recv(&mut a)=>(&worker_link,&a[..n.unwrap()]),
                    n=probe_link.recv(&mut b)=>(&probe_link,&b[..n.unwrap()]),
                };
                if request.len() < 80 {
                    break;
                }
                let op = u64::from_le_bytes(request[..8].try_into().unwrap());
                if std::ptr::eq(source, &probe_link) {
                    assert!(
                        matches!(op, 1 | 8 | 17 | 21),
                        "observer issued operation {op}"
                    );
                }
                if upstream.send(request).await.is_err() {
                    break;
                }
                let Ok(n) = upstream.recv(&mut response).await else {
                    break;
                };
                if op == 8 && n >= 24 && response[..8] != [0; 8] {
                    flagged.store(
                        u64::from_le_bytes(response[16..24].try_into().unwrap()),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                if source.send(&response[..n]).await.is_err() {
                    break;
                }
            }
        });
        to_probe.set_nonblocking(true).unwrap();
        let to_worker = asynchronous(to_worker);
        tokio::spawn(async move {
            let mut packet = [0; 257];
            while let Ok(256) = stream.recv(&mut packet).await {
                let _ = to_probe.send(&packet[..256]);
                if to_worker.send(&packet[..256]).await.is_err() {
                    break;
                }
            }
        });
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
        }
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
