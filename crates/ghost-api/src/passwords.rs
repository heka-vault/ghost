//! Password vault routes (ADR 0036): write-only storage for dictation Tidy API keys and
//! the RemoteDesktop typing restore token. Values are never returned or logged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use axum::Json;
use axum::extract::{Path as PathArg, State};
use ghost_core::connection::ModelConnection;
use ghost_core::passwords::{GHOST_USES, PasswordsError, check_name, check_value};
use indexmap::IndexMap;
use tracing::info;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::{Deps, SharedDeps};
use crate::error::{ApiError, ApiResult, Body, HTTPValidationError};
use crate::models::{
    PasswordInfo, PasswordResult, PasswordSet, PasswordsView, SECRET_KEYS, SecretState, VaultState,
    VaultUnlockView, VaultView,
};

pub const MODEL_USE: &str = "Dictation tidy";

pub fn tilde(p: &Path) -> String {
    let s = p.display().to_string();
    let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned()) else {
        return s;
    };
    if s == home {
        "~".into()
    } else if let Some(rest) = s.strip_prefix(&format!("{home}/")) {
        format!("~/{rest}")
    } else {
        s
    }
}

fn used_by(deps: &Deps) -> IndexMap<String, Vec<String>> {
    let mut out: IndexMap<String, Vec<String>> = IndexMap::new();
    for key in SECRET_KEYS {
        let label = GHOST_USES
            .iter()
            .find(|(n, _)| *n == key)
            .map(|(_, u)| (*u).to_string())
            .unwrap_or_else(|| MODEL_USE.to_string());
        out.entry(key.to_string()).or_default().push(label);
    }
    let env = deps.environ();
    let named = ModelConnection::from_env(&env).password;
    if !named.is_empty() {
        out.entry(named).or_default().push(MODEL_USE.to_string());
    }
    out
}

pub fn secret_states(deps: &Deps) -> BTreeMap<String, SecretState> {
    SECRET_KEYS
        .iter()
        .map(|k| {
            (
                (*k).to_string(),
                SecretState {
                    set: deps.secret_is_set(k),
                },
            )
        })
        .collect()
}

fn vault_view(deps: &Deps) -> VaultView {
    let Some(vault) = &deps.passwords else {
        return VaultView {
            state: VaultState::Unavailable,
            path: String::new(),
            reason: Some("password vault is not configured".into()),
        };
    };
    let state = match vault.state() {
        ghost_core::passwords::State::Open => VaultState::Open,
        ghost_core::passwords::State::Locked => VaultState::Locked,
        ghost_core::passwords::State::Unavailable => VaultState::Unavailable,
        ghost_core::passwords::State::Broken => VaultState::Broken,
    };
    VaultView {
        state,
        path: tilde(vault.path()),
        reason: vault.problem(),
    }
}

fn map_error(e: PasswordsError) -> ApiError {
    match e {
        PasswordsError::Invalid(m) => ApiError::new(400, m),
        PasswordsError::KeyringLocked(m) | PasswordsError::VaultClosed(m) => ApiError::locked(m),
        PasswordsError::KeyringUnavailable(m) | PasswordsError::VaultBroken(m) => {
            ApiError::unavailable(m)
        }
        PasswordsError::Io(e) => ApiError::internal(e.to_string()),
    }
}

fn sync_environ(deps: &Deps, name: &str, value: Option<String>) {
    if let Some(env) = &deps.environ {
        let mut g = env.lock().unwrap_or_else(|e| e.into_inner());
        match value {
            Some(v) => {
                g.insert(name.to_string(), v);
            }
            None => {
                g.remove(name);
            }
        }
    }
}

/// List password names and metadata (never values).
#[utoipa::path(get, path = "/passwords", operation_id = "list_passwords_passwords_get",
    tag = "passwords", summary = "List passwords (metadata only)",
    responses((status = 200, description = "Successful Response", body = PasswordsView)))]
async fn list_passwords(State(deps): State<SharedDeps>) -> ApiResult<Json<PasswordsView>> {
    let vault = vault_view(&deps);
    let is_open = vault.state == VaultState::Open;
    let mut uses = used_by(&deps);
    let mut meta: BTreeMap<String, ghost_core::passwords::PasswordMeta> = BTreeMap::new();
    if is_open && let Some(p) = &deps.passwords {
        for m in p.info() {
            uses.entry(m.name.clone()).or_default();
            meta.insert(m.name.clone(), m);
        }
    }
    let env = deps.environ();
    let inherited_names: BTreeSet<String> = deps
        .inherited
        .as_ref()
        .and_then(|i| i.read().ok())
        .map(|g| g.names.clone())
        .unwrap_or_default();

    let passwords = uses
        .into_iter()
        .map(|(name, used_by)| {
            let m = meta.get(&name);
            let in_vault = m.is_some();
            let in_env = env.get(&name).is_some_and(|v| !v.trim().is_empty());
            let inherited = !in_vault && inherited_names.contains(&name);
            PasswordInfo {
                name,
                set: in_vault || in_env,
                in_vault,
                in_env,
                used_by,
                updated_at: m.map(|x| x.updated),
                last_used: m.and_then(|x| x.last_used),
                inherited,
            }
        })
        .collect();

    Ok(Json(PasswordsView { vault, passwords }))
}

/// Save a password into the vault (write-only).
#[utoipa::path(put, path = "/passwords/{name}", operation_id = "set_password_passwords_name_put",
    tag = "passwords", summary = "Save a password",
    params(("name" = String, Path, description = "Password name")),
    request_body = PasswordSet,
    responses(
        (status = 200, description = "Successful Response", body = PasswordResult),
        (status = 422, description = "Validation Error", body = HTTPValidationError),
    ))]
async fn set_password(
    State(deps): State<SharedDeps>,
    PathArg(name): PathArg<String>,
    Body(body): Body<PasswordSet>,
) -> ApiResult<Json<PasswordResult>> {
    check_name(&name).map_err(map_error)?;
    check_value(&body.value).map_err(map_error)?;
    let vault = deps
        .passwords
        .as_ref()
        .ok_or_else(|| ApiError::unavailable("password vault is not configured"))?;
    vault.set(&name, &body.value).map_err(map_error)?;
    sync_environ(&deps, &name, Some(body.value));
    deps.controller.passwords_opened().await;
    info!(password = %name, "password saved");
    Ok(Json(PasswordResult {
        name,
        set: true,
        restart_required: false,
    }))
}

/// Delete a password from the vault.
#[utoipa::path(delete, path = "/passwords/{name}", operation_id = "delete_password_passwords_name_delete",
    tag = "passwords", summary = "Remove a password",
    params(("name" = String, Path, description = "Password name")),
    responses(
        (status = 200, description = "Successful Response", body = PasswordResult),
        (status = 422, description = "Validation Error", body = HTTPValidationError),
    ))]
async fn delete_password(
    State(deps): State<SharedDeps>,
    PathArg(name): PathArg<String>,
) -> ApiResult<Json<PasswordResult>> {
    check_name(&name).map_err(map_error)?;
    let vault = deps
        .passwords
        .as_ref()
        .ok_or_else(|| ApiError::unavailable("password vault is not configured"))?;
    vault.delete(&[name.as_str()]).map_err(map_error)?;
    sync_environ(&deps, &name, None);
    deps.controller.passwords_opened().await;
    info!(password = %name, "password removed");
    Ok(Json(PasswordResult {
        name,
        set: false,
        restart_required: false,
    }))
}

/// Ask the keyring to unlock the password vault.
#[utoipa::path(post, path = "/passwords/unlock", operation_id = "unlock_passwords_passwords_unlock_post",
    tag = "passwords", summary = "Unlock the password vault",
    responses((status = 200, description = "Successful Response", body = VaultUnlockView)))]
async fn unlock_passwords(State(deps): State<SharedDeps>) -> ApiResult<Json<VaultUnlockView>> {
    let Some(vault) = &deps.passwords else {
        return Ok(Json(VaultUnlockView {
            vault: vault_view(&deps),
            unlocked: false,
        }));
    };
    let unlocked = vault.unlock();
    if unlocked {
        if let Some(env) = &deps.environ {
            let mut g = env.lock().unwrap_or_else(|e| e.into_inner());
            for name in vault.names() {
                if let Some(v) = vault.value(&name) {
                    g.insert(name, v.to_string());
                }
            }
        }
        deps.controller.passwords_opened().await;
    }
    Ok(Json(VaultUnlockView {
        vault: vault_view(&deps),
        unlocked,
    }))
}

pub fn router() -> OpenApiRouter<SharedDeps> {
    OpenApiRouter::new()
        .routes(routes!(list_passwords))
        .routes(routes!(set_password, delete_password))
        .routes(routes!(unlock_passwords))
}
