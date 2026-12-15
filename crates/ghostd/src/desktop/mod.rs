//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub mod atspi;
pub mod capture;
pub mod coordinator;
mod decision;
pub mod edit;
#[cfg(test)]
mod lab;
pub mod overlay;
pub mod perception;
pub mod portal;
pub mod reader;
mod screen;
pub mod targets;
pub mod windows;
pub mod worker;
