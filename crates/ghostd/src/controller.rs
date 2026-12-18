//! `ghost_api::Controller` backed by the dictation daemon.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use ghost_api::Controller;
use ghost_api::models::NotListening;

use crate::config::parse_bool;
use crate::daemon::Daemon;

pub struct DaemonController(pub Arc<Daemon>);

#[async_trait]
impl Controller for DaemonController {
    async fn set_listening(
        &self,
        listening: bool,
        minutes: Option<u32>,
    ) -> Result<Option<NotListening>, String> {
        self.0.set_listening(listening, minutes).await
    }

    fn apply_settings(&self, values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        let mut applied = Vec::new();
        {
            let mut cfg = self.0.cfg_mut();
            if let Some(v) = values.get("GHOST_INPUT_DEVICE") {
                cfg.input_device = v
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                applied.push("GHOST_INPUT_DEVICE".into());
            }
            if let Some(v) = values.get("GHOST_OUTPUT_DEVICE") {
                cfg.output_device = v
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                applied.push("GHOST_OUTPUT_DEVICE".into());
            }
            if let Some(v) = values.get("GHOST_CHIME") {
                cfg.chime = v.as_deref().map(parse_bool).unwrap_or(true);
                applied.push("GHOST_CHIME".into());
            }
            if let Some(v) = values.get("GHOST_PAUSE_PLAYERS") {
                cfg.pause_players = v.as_deref().map(parse_bool).unwrap_or(true);
                applied.push("GHOST_PAUSE_PLAYERS".into());
            }
            if let Some(v) = values.get("GHOST_DEBUG_AUDIO") {
                let on = v.as_deref().map(parse_bool).unwrap_or(false);
                cfg.debug_audio = on;
                crate::dictation::stt::enable_debug_audio(on);
                let mark = on.then(|| ghost_api::models::DebugAudioMark {
                    log_path: cfg.debug_audio_log().display().to_string(),
                });
                self.0.state.set_debug_audio(mark);
                applied.push("GHOST_DEBUG_AUDIO".into());
            }
        }
        {
            let mut live = crate::daemon::lock(&self.0.environ);
            for (k, v) in values {
                ghost_core::environment::apply(&self.0.started_env, &mut live, k, v.as_deref());
            }
        }
        applied
    }

    async fn passwords_opened(&self) {
        self.0.sync_vault_into_env();
    }
}
