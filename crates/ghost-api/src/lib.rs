//! The dictation control API (ADR 0013, ADR 0077): a small HTTP + WebSocket app on a
//! user-owned Unix socket, mode 0600, no TCP port. The desktop shell and the `ghostd` CLI
//! are its clients.
//!
//! `models` holds the types; `packages/api/openapi.json` is the contract the TypeScript
//! client is generated from, and `openapi::document` generates it from these types.

pub mod app;
pub mod client;
pub mod controller;
pub mod deps;
pub mod dictation;
pub mod error;
pub mod models;
pub mod openapi;
pub mod passwords;
pub mod reports;
pub mod server;
pub mod speech_models;
pub mod state;
pub mod uninstall;

pub use app::{create_app, status_snapshot};
pub use client::{ClientError, GhostClient, Reply};
pub use controller::{Controller, Unavailable};
pub use deps::{Deps, DevicesPort, SharedDeps};
pub use error::{ApiError, ApiResult, HTTPValidationError, ValidationError};
/// Whether this process runs from its own AppImage, for the desktop's shell.
pub use ghost_core::appimage;
pub use models::{Build, Phase, Status};
pub use server::{bind, default_socket_path, serve};
pub use state::{DaemonState, EventBus};

/// The routes over `deps`, as `axum::serve` takes them.
pub fn router(deps: SharedDeps) -> axum::Router {
    create_app(deps).0
}
