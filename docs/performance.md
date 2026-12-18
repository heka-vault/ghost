# Performance & Resource Notes

Dictation feels natural only when text lands at your cursor immediately after you release your
key. Ghost keeps every step of the default path local and lightweight.

## Pipeline Stages

1. **Key trigger → PipeWire capture (`ghost-audio`)**: Opens the microphone stream on demand
   (closed at rest), mutes or ducks output audio (`SinkMute`), and pauses active MPRIS media
   players (`players.rs`).
2. **Pause segmentation (`ghost-infer::silero`)**: Silero VAD runs locally on CPU via ONNX
   Runtime to detect speech segments and natural pauses, streaming partial updates to the
   floating dictation bubble.
3. **Speech recognition (`ghost-infer::parakeet`)**: Parakeet TDT 0.6B v3 runs locally via
   dynamically loaded ONNX Runtime 1.24.4 (`load-dynamic`). Audio buffers and intermediate
   transcripts are zeroized on drop.
4. **Deterministic refinement (`dictation::cleanup`, `dictation::snippets`)**: Control-character
   sanitization, filler/stutter cleanup, and voice snippet expansion run synchronously in
   microseconds with zero network calls.
5. **Optional Tidy (`dictation::review`)**: Runs only when a Tidy provider (`Claude Code` or
   `OpenRouter`) is enabled and the effective per-app Tidy level is above `0`. Strictly bounded
   by timeout and rewrite-ratio guards; falls back immediately to the locally transcribed text.
6. **Cursor delivery (`dictation::shell`, `dictation::typing`, `clipboard.rs`)**:
   - **Fastest**: GNOME Shell helper (`CommitText`) inserts full UTF-8 text atomically in a
     single D-Bus round-trip without simulating keystrokes.
   - **Fallback**: XDG RemoteDesktop portal types ASCII-normalized keystrokes directly into the
     focused window, or clipboard fallback copies via `wl-copy` / `xclip` / `xsel`.

## Memory Profiling

Parakeet TDT 0.6B v3 keeps its ONNX Runtime weights resident (~2.1 GB anonymous memory once
loaded) so subsequent dictations start without cold-load stalls.

To profile memory growth in a development checkout (stop any running `ghostd` first):

```bash
heaptrack target/debug/ghostd run
heaptrack_print heaptrack.ghostd.*.zst | less
```

Note that ONNX Runtime's arena allocations appear under `libonnxruntime.so` frames rather than
Rust allocator frames.

## Engineering Rules

- **Measure before optimizing**: Include before/after timing or memory observations in PRs that
  modify `crates/ghost-audio`, `crates/ghost-infer`, or `crates/ghostd/src/dictation/`.
- **Performance never compromises privacy**: Audio stays local and is never written to disk;
  protected password/PIN field checks run before every delivery; secrets never enter logs.
