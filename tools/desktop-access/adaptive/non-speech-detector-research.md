# Local Non-Speech Sound Detection on Ghost's Existing Audio Path

Issue [#241](https://github.com/heka-vault/ghost/issues/241) · Research note (no audio crates modified)

## Goal

Let a person with fatigue, dysarthria, or inconsistent speech drive the shared adaptive selection interface (`next`, `pick`, `back`, `stop`) using up to four low-effort non-speech sounds: **pop** (bilabial plosive), **hum** (closed-mouth voiced nasal), **hiss** (sustained unvoiced sibilant), and **tongue click** (alveolar/lateral transient).

The detector must run locally on CPU, reuse the single microphone capture stream already owned by `ghostd`, respect `ghost_audio::live::Registry` (never open a second capture stream), stay well under the 300 ms feedback and 250 ms local Stop targets in ADR 0082, and continue operating if Parakeet STT fails.

## Constraints of Ghost's Existing Audio Path

Verified from `crates/ghost-audio`, `crates/ghost-infer`, `crates/ghost-voice`, and `crates/ghostd/src/wake.rs`:

1. **Frame format and Nyquist limit (`crates/ghost-audio/src/frame.rs`, `capture.rs`)**
   - PipeWire captures 16 kHz mono signed 16-bit PCM in 20 ms frames (`320` samples/frame) from `ghost.mic`, transferred across a lock-free `rtrb` ring + `eventfd` wakeup to `PassiveInput` (`Frame::AudioIn`).
   - Nyquist is **8 kHz**: enough for `pop` (80–600 Hz), `hum` (85–350 Hz + low harmonics), `tongue_click` (1.5–4.5 kHz burst), and most of `hiss` (3.5–7.8 kHz; spectral energy above 8 kHz is absent, so `hiss` detection must use the 3.5–7.5 kHz band and high zero-crossing rate rather than >8 kHz energy).
2. **Why `VadStage` and `ParakeetStt` cannot host this (`crates/ghost-infer/src/silero.rs`, `crates/ghostd/src/wake.rs`)**
   - `VadStage` feeds 512-sample (32 ms) chunks to Silero VAD with `confidence = 0.7` and `start_secs = 0.2`. Silero is trained to reject short impulses (`pop`, `tongue_click` last 15–50 ms) and unvoiced noise (`hiss`). Placing the detector downstream of `VadStage` would drop nearly all clicks, pops, and hisses.
   - `ParakeetStt` waits for `vad_stop_secs` (up to 1.2–3.0 s in adaptive mode) plus ONNX transcription, and hallucinates or returns empty text on non-speech sounds.
3. **Echo canceller (`ghost.mic`) caveat (`crates/ghost-audio/src/capture.rs`)**
   - `ghost.mic` runs PipeWire's WebRTC echo canceller. Acoustic echo cancellation (AEC) is desirable so Ghost's own prompts and cues do not self-trigger, but aggressive WebRTC noise suppression (NS) or transient suppression can attenuate sustained `hiss`/`hum` or clip sharp `pop`/`tongue_click` impulses.
   - Any live workstation evaluation must measure recall on `ghost.mic` vs a raw channel (`CaptureConfig::take_channel`) and verify whether PipeWire's module-echo-cancel `noise-suppression` property needs to be off when `adaptive.sounds.enabled` is true.
4. **Already-available DSP & inference primitives (`crates/ghost-infer`)**
   - `crates/ghost-infer/src/mel.rs` already depends on `realfft` and computes Hann windows + Slaney log-mel filterbanks.
   - `crates/ghost-infer/src/wake/detector.rs` already demonstrates the exact pattern for scoring 16 kHz sliding audio windows with single-threaded ONNX Runtime (`ort`) every 80 ms (`STEP = 1280` samples) inside a `Stage`.

## Where the Detector Fits

Insert one optional `Stage` (`NonSpeechStage`) inside `WakeListener::build_with` for `ListenFor::Commands` **between `PassiveInput` and `VadStage`**, forwarding every `Frame::AudioIn` unchanged downstream so speech commands continue working in parallel:

```text
PassiveInput (16 kHz, 20 ms Frame::AudioIn)
  └─► NonSpeechStage (optional, enabled by adaptive.sounds.enabled)
        ├─► emits SoundDetection { sound, confidence, at, while_speaking }
        │     └─► adaptive::NonSpeechAdapter ─► SelectionEvent ─► AdaptiveController
        └─► forwards Frame::AudioIn unchanged ─► VadStage ─► ParakeetStt ─► Commands
```

- Zero work on PipeWire's realtime callback thread.
- Zero second capture stream; `ghost_audio::live::Registry` stays single-owner.
- Works even if `ParakeetStt` fails or is disabled, because `NonSpeechStage` runs upstream of STT.
- Suppresses non-Stop cues while `ghost_voice::speaking::Speaking` is active (plus `post_speech_guard_ms`), while still allowing `Hiss -> Stop` above an echo-safe threshold.

## Option Analysis

### Option A: Pure DSP / Classical Acoustic Feature Classifier
- **Method**: 320-sample (20 ms) frame loop with 512-sample `realfft` power spectrum + time-domain features:
  - **Pop**: peak-to-RMS crest factor > 6, onset rise < 15 ms, duration 15–80 ms, dominant energy 80–600 Hz, low ZCR (< 0.15).
  - **Tongue click**: duration 10–45 ms, sharp spectral flux spike, spectral centroid 1.5–4.5 kHz, high crest factor (> 6.5).
  - **Hiss**: sustained 150–600 ms, spectral centroid 3.5–7.5 kHz, ZCR > 0.35, spectral flatness > 0.30, low autocorrelation (< 0.35).
  - **Hum**: sustained 180–700 ms, spectral centroid < 600 Hz, ZCR < 0.12, strong pitch autocorrelation peak (> 0.75) in 85–350 Hz lag range.
- **Cost**: < 0.1 ms/frame on 1 CPU core (< 0.5% of one core), ~300 lines Rust, zero model download.
- **Latency**: 20–40 ms (`pop`, `tongue_click`), 180–220 ms (`hum`, `hiss`).
- **Weakness**: Sensitive to desk taps, coughs, mechanical switches, HVAC/fan hiss, and speech sibilants (`/s/`, `/t/`, `/p/` inside normal words) unless carefully gated and per-user tuned.

### Option B: Small Local ONNX Audio Classifier (DS-CNN / Tiny KWS) over Log-Mel Patches
- **Method**: Reuse `ghost-infer`'s `mel.rs` (32-bin Slaney log-mel, 25 ms window, 10 ms hop) and run a ~150–400 KB quantized/fp32 Depthwise-Separable 2D CNN over a 400 ms (40-frame) sliding window every 40–80 ms on 1 ORT thread, classifying `{pop, hum, hiss, tongue_click, speech_or_noise}`. Optionally store 5–10 personal embedding prototypes under `~/.config/ghost/sounds/` (few-shot cosine similarity, Talon Parrot style) for dysarthric or user-specific sounds.
- **Cost**: ~1–2 ms per 40–80 ms hop (~2–4% of 1 core if run continuously).
- **Latency**: 60–120 ms (`pop`, `tongue_click`), 220–280 ms (`hum`, `hiss`).
- **Weakness**: Requires curating/training & bundling an ONNX model (e.g., from VocalSound + negative desktop/room noise + synthetic echo) and burns continuous CPU if scored on silence.

### Option C: Two-Stage Hybrid (Recommended)

Combine Option A as a cheap always-on acoustic onset/envelope gate with Option B as an on-demand local classifier + optional 5-shot user calibration:

1. **Stage 1 — Cheap DSP Gate (< 0.1 ms / 20 ms frame)**:
   - Tracks rolling room noise floor (median/EMA RMS over quiet frames).
   - Triggers a 400 ms classification window only when a frame crosses an energy + spectral-shape trigger (impulsive transient for `pop`/`tongue_click`, or 140 ms sustained narrowband/high-ZCR energy for `hum`/`hiss`).
   - Rejects transients occurring inside an already-open multi-syllable speech segment (when `VadStage` has been `Speaking` for > 250 ms) so conversational `/p/`, `/t/`, `/s/` never trigger controls.
2. **Stage 2 — Tiny Local ONNX / Prototype Scorer (on-demand only)**:
   - Runs only on gated windows (< 1% duty cycle in normal use, near-zero idle CPU).
   - Outputs `SoundDetection { sound, confidence, at, while_speaking }` into `adaptive::input::NonSpeechAdapter`, which already enforces `min_confidence`, `cooldown_ms`, and playback gating.
   - Supports a 60-second local calibration flow ("make your pop sound 5 times") storing only compact prototype vectors under `~/.config/ghost/sounds/` (no raw audio uploaded).

## Recommendation & Next Implementation Steps

1. **Adopt Option C (Two-Stage Hybrid)** as the follow-up audio task after #241 merges.
2. **Phase 1 (fast prototype, zero model download)**: Implement Stage 1 DSP features + per-user threshold calibration in `ghost-infer` (reusing `realfft` already in `ghost-infer/Cargo.toml`) and benchmark false-positive rate against 2 hours of room speech, music, typing, and coughing on `ghost.mic` (same methodology as `docs/benchmarks/2026-10-22-wake-detector.md`).
3. **Phase 2 (if Stage 1 FP rate > 0.5/hour)**: Add the ~250 KB DS-CNN ONNX Stage 2 scorer on gated 400 ms log-mel windows using the existing `ort` runtime in `ghost-infer`, plus optional 5-shot personal embedding calibration.
4. **Keep the contract unchanged**: `crates/ghostd/src/desktop/adaptive/input.rs` already defines `NonSpeechSound`, `SoundDetection`, and `NonSpeechAdapter`; the audio stage simply feeds `SoundDetection` values into `AdaptiveController::on_non_speech` or via `ChannelInput`.
