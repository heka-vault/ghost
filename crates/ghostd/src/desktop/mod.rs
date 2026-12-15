//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub mod atspi;
pub mod coordinator;
#[cfg(test)]
mod lab;
pub mod overlay;
pub mod portal;
pub mod targets;
pub mod windows;
pub mod worker;
