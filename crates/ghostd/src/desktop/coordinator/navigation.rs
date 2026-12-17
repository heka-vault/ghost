//! Spoken window numbers are positions in one announced menu. A number can
//! never stand in for a Shell handle on its own.
use super::{Controls, PAGE, Reply, windows};
use windows::{Command, Failure, Menu, Place, Side};

pub(super) enum Window {
    List,
    Previous,
    Run(Command),
}

pub(super) fn window(words: &str) -> Option<Window> {
    Some(Window::Run(match words {
        "list windows" | "show windows" | "which windows are open" => return Some(Window::List),
        "where was i" => return Some(Window::Previous),
        "other window" | "switch windows" | "go to the other window" => Command::Other,
        "go back" | "previous window" | "go back to the last window" => Command::Back,
        "tile left" | "move left" => Command::Tile(Side::Left),
        "tile right" | "move right" => Command::Tile(Side::Right),
        "move to monitor one" | "move to monitor 1" => Command::Move(0),
        "move to monitor two" | "move to monitor 2" => Command::Move(1),
        "open editor" | "open the editor" | "open text editor" => {
            Command::Open("org.gnome.TextEditor.desktop".into())
        }
        "open files" | "open the file manager" => {
            Command::Open("org.gnome.Nautilus.desktop".into())
        }
        "open terminal" | "open the terminal" => Command::Open("org.gnome.Terminal.desktop".into()),
        _ => return None,
    }))
}

fn name(p: &Place) -> String {
    let label = p
        .app_id
        .as_deref()
        .and_then(|s| s.strip_suffix(".desktop"))
        .and_then(|s| s.rsplit('.').next())
        .unwrap_or("Window");
    let mut name = match label {
        "TextEditor" => "Text editor".to_string(),
        "Nautilus" => "Files".to_string(),
        _ => label.chars().take(60).collect(),
    };
    if p.dialog {
        name.push_str(", dialog");
    }
    if let Some(workspace) = p.workspace {
        name.push_str(&format!(", workspace {}", workspace.saturating_add(1)));
    }
    if p.focused {
        name.push_str(", current window");
    }
    name
}

pub(super) async fn handle(controls: &mut dyn Controls, command: Window) -> Reply {
    let (id, menu) = match controls.windows().await {
        Ok(pair) => pair,
        Err(e) => return Reply::note(e.spoken()),
    };
    match command {
        Window::List if menu.places.is_empty() => Reply::answer("I found no windows."),
        Window::List => Reply::offer(super::Menu::Windows(id, menu, 0)),
        Window::Previous => {
            let Some(place) = menu
                .places
                .iter()
                .find(|p| Some(&p.handle) == menu.previous.as_ref())
            else {
                return Reply::note(Failure::NoPrevious.spoken());
            };
            Reply::answer(format!(
                "You were in {}. Say go back to return.",
                name(place)
            ))
        }
        Window::Run(command) => run(controls, id, command).await,
    }
}

pub(super) fn read(menu: &Menu, offset: usize) -> String {
    let mut items: Vec<_> = menu
        .places
        .iter()
        .enumerate()
        .skip(offset)
        .take(PAGE)
        .map(|(i, p)| format!("Number {}, {}.", i + 1, name(p)))
        .collect();
    if offset + PAGE < menu.places.len() {
        items.push("Say next for more.".into());
    }
    items.join(" ")
}

pub(super) async fn run(
    controls: &mut dyn Controls,
    id: super::ObservationId,
    command: Command,
) -> Reply {
    let started = std::time::Instant::now();
    let kind = match &command {
        Command::Focus(h) => Command::Focus(h.clone()),
        Command::Open(a) => Command::Open(a.clone()),
        Command::Other => Command::Other,
        Command::Back => Command::Back,
        Command::Tile(side) => Command::Tile(*side),
        Command::Move(m) => Command::Move(*m),
    };
    let result = controls.navigate(id, command).await;
    let mut reply = match &result {
        Ok(()) => Reply::classified("Done.", super::Kind::VisibleSuccess),
        Err(Failure::Uncertain) => {
            controls.cancel();
            Reply::note(Failure::Uncertain.spoken())
        }
        Err(e) => Reply::note(e.spoken()),
    };
    let kept = crate::desktop::memory::record::window(&kind, &result, started.elapsed());
    super::remember::keep(controls, &mut reply, kept).await;
    reply
}
