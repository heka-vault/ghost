//! Hands-free desktop access (ADR 0082). The coordinator and worker share
//! these rules without opening a desktop connection.

pub mod atspi;
#[cfg(test)]
mod lab;
pub mod targets;
pub mod windows;
pub mod worker;
