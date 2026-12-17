//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub mod adaptive;
pub mod anticipate;
pub mod atspi;
pub mod browser;
pub mod capture;
pub mod compositor;
pub mod coordinator;
pub mod decide;
mod decision;
pub mod edit;
pub mod effort;
pub mod electron;
pub mod evidence;
pub mod fusion;
pub mod hands;
pub mod hold;
pub mod input;
#[cfg(test)]
mod lab;
pub mod memory;
pub mod notes;
pub use coordinator::output;
pub mod overlay;
pub mod perception;
pub mod pointer;
pub mod portal;
pub mod reader;
mod screen;
pub mod seat;
pub mod shell;
pub mod state;
pub mod structure;
pub mod targets;
pub mod terminal;
pub mod textinput;
pub mod trial;
pub mod vision;
pub mod windows;
pub mod worker;
pub mod world;
