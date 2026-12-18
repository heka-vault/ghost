//! Hands-free desktop execution, perception, compositor, AT-SPI, browser,
//! capture, evidence, adaptive, trial, and worker layer (ADR 0082).

pub use ghost_desktop_core::{
    anticipate, cleanup, decision, effort, hold, skills, state, targets, terminal, understand,
};
pub use ghost_desktop_platform::{focus, fusion, input, notes, shell, windows};

pub mod adaptive;
pub mod atspi;
pub mod browser;
pub mod capture;
pub mod compositor;
pub mod decide;
pub mod edit;
pub mod evidence;
pub mod hands;
pub mod memory;
pub mod output;
pub mod overlay;
pub mod perception;
pub mod pointer;
pub mod portal;
pub mod reader;
pub mod screen;
pub mod seat;
pub mod structure;
pub mod textinput;
pub mod trial;
pub mod vision;
pub mod worker;
pub mod world;
