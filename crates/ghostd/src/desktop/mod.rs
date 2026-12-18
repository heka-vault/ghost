//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub use ghost_desktop_core::anticipate;
pub use ghost_desktop_core::decision;
pub use ghost_desktop_core::effort;
pub use ghost_desktop_core::hold;
pub use ghost_desktop_core::skills;
pub use ghost_desktop_core::state;
pub use ghost_desktop_core::targets;
pub use ghost_desktop_core::terminal;
pub use ghost_desktop_core::understand;

pub use ghost_desktop_platform::fusion;
pub use ghost_desktop_platform::input;
pub use ghost_desktop_platform::notes;
pub use ghost_desktop_platform::shell;
pub use ghost_desktop_platform::windows;

pub use ghost_desktop_seat::adaptive;
pub use ghost_desktop_seat::atspi;
pub use ghost_desktop_seat::browser;
pub use ghost_desktop_seat::capture;
pub use ghost_desktop_seat::compositor;
pub use ghost_desktop_seat::decide;
pub use ghost_desktop_seat::edit;
pub use ghost_desktop_seat::evidence;
pub use ghost_desktop_seat::hands;
pub use ghost_desktop_seat::memory;
pub use ghost_desktop_seat::overlay;
pub use ghost_desktop_seat::perception;
pub use ghost_desktop_seat::pointer;
pub use ghost_desktop_seat::portal;
pub use ghost_desktop_seat::screen;
pub use ghost_desktop_seat::seat;
pub use ghost_desktop_seat::structure;
pub use ghost_desktop_seat::textinput;
pub use ghost_desktop_seat::trial;
pub use ghost_desktop_seat::vision;
pub use ghost_desktop_seat::worker;
pub use ghost_desktop_seat::world;

pub mod coordinator;
pub mod electron;
#[cfg(test)]
mod lab;
pub use coordinator::output;
pub mod reader;
