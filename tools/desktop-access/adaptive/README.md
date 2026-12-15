# Adaptive Desktop Input Fixtures & Verification (#241)

Deterministic fixtures and research backing `crates/ghostd/src/desktop/adaptive.rs` and `crates/ghostd/src/desktop/adaptive/`.

Adaptive input is 100% voice: short spoken aliases, with non-speech sounds as an interface for a future local detector. No hardware is supported, not even as a fallback: no single switch, dwell pointer, eye tracker or braille display. An older `adaptive.json` that still has `switch`, `dwell`, `eye_tracker` or `feedback.braille`/`feedback.braille_width` keys loads with those keys ignored, and they are dropped on the next save.

## Contents

- `preferences.example.json` — valid serialized `AdaptivePreferences` document (persisted at `~/.config/ghost/adaptive.json`).
- `scenarios.json` — table-driven synthetic scenarios for long pauses, mistaken-selection one-`Back` recovery, shared background speech, and a complete 3-stage task completed by voice alone.
- `verify_fixtures.py` — stdlib-only validator and scenario replay check.
- `non-speech-detector-research.md` — local detector design and recommendation for `pop`, `hum`, `hiss`, and `tongue_click` on Ghost's existing 16 kHz / 20 ms audio path.

## Running Fixture Validation

```sh
python3 tools/desktop-access/adaptive/verify_fixtures.py
```

When the coordinator runs the integrated Rust suite, the unit and Tokio simulated-clock tests live under:

```sh
cargo nextest run -p ghostd -E 'test(desktop::adaptive::)'
```

## What Still Needs a Person to Verify

Synthetic tests prove the state machines, persistence, and rendering invariants, but **cannot** verify the real microphone, speakers or human ergonomics. A person on the workstation still needs to verify:

1. **Non-speech acoustic sounds on the real microphone (`ghost.mic`)**
   - Whether PipeWire's WebRTC echo canceller / noise suppression attenuates `hiss` or `hum` or clips `pop`/`tongue_click` on the operator's actual microphone (including the reSpeaker XVF3800), and real false-positive rates in a lived-in room. No detector exists yet; see `non-speech-detector-research.md`.
2. **Enlarged text & GNOME Shell visual legibility**
   - Real monitor legibility of `EnlargedCard` / `ShowStatus` at 28–64 pt across mixed-DPI displays, light/dark themes, high-contrast mode, and screen sharing.
3. **Audible cues & Kokoro / Speech Dispatcher coexistence**
   - Subjective pleasantness, distinctiveness, and volume balance of the 9 synthesized 24 kHz `AudibleCue` earcons relative to Kokoro speech, Orca, and ducked media on real speakers/headphones.
4. **Slow / dysarthric / fatigued speech over a 24-hour stretch**
   - Real-world comfort of `vad_stop_secs` (1.2–3.0 s) and `turn_grace_secs` with Parakeet on long pauses, variable volume, and shared-room background speech.
