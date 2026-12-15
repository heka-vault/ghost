# Evidence map replay

Generated frame sequences for `crates/ghostd/src/desktop/evidence/`. The
map, shapes, tiles and replay modules use only `std`, so `run.py` builds
them with plain `rustc` in a temporary directory, with no cargo, display,
PipeWire, accessibility bus, Tesseract or network.

```sh
python3 -I tools/desktop-access/evidence/run.py test      # unit and replay tests
python3 -I tools/desktop-access/evidence/run.py bench 3   # metrics and the 10 ms audio probe
```

`bench.rs` prints one JSON object per sequence, a 3840 × 2160 cost line
and a summary. The results are in
[docs/benchmarks/2026-12-15-evidence-recorder.md](../../../docs/benchmarks/2026-12-15-evidence-recorder.md).
