//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub mod adaptive;
pub use ghost_desktop_core::anticipate;
pub mod atspi;
pub mod browser;
pub mod capture;
pub mod compositor;
pub mod coordinator;
pub mod decide;
pub use ghost_desktop_core::decision;
pub mod edit;
pub use ghost_desktop_core::effort;
pub mod electron;
pub mod evidence;
pub use ghost_desktop_platform::fusion;
pub mod hands;
pub use ghost_desktop_core::hold;
pub use ghost_desktop_platform::input;
#[cfg(test)]
mod lab;
pub mod memory;
pub use coordinator::output;
pub use ghost_desktop_platform::notes;
pub mod overlay;
pub mod perception;
pub mod pointer;
pub mod portal;
pub mod reader;
mod screen;
pub mod seat;
pub use ghost_desktop_core::skills;
pub use ghost_desktop_core::state;
pub use ghost_desktop_platform::shell;
pub mod structure;
pub use ghost_desktop_core::targets;
pub use ghost_desktop_core::terminal;
pub mod textinput;
pub mod trial;
pub use ghost_desktop_core::understand;
pub mod vision;
pub use ghost_desktop_platform::windows;
pub mod worker;
pub mod world;
