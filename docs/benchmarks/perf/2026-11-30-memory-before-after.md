# `make perf` before and after the memory work (#195, #196, #197)

Both on the workstation (12 CPUs), back to back with nothing else building, three runs of every scenario, the scripted model: `main` at 8fa6338f, then `perf/memory`. The operator's own Ghost ran beside both.

| stage, all 45 turns | before p50 | before p95 | after p50 | after p95 |
|---|---|---|---|---|
| reply | 1.96 | 2.74 | 1.81 | 2.63 |
| hear | 0.61 | 1.96 | 0.60 | 1.95 |
| STT | 0.14 | 0.49 | 0.14 | 0.18 |
| hold | 0.35 | 1.70 | 0.35 | 1.70 |
| LLM | 0.85 | 0.85 | 0.85 | 0.85 |
| tools | 0.01 | 0.03 | 0.01 | 0.01 |
| TTS | 0.52 | 1.29 | 0.39 | 0.84 |

No stage is slower. Parakeet's encoder without its arena and Kokoro shrinking its arena after each run cost nothing a turn can measure; the lower TTS and STT tails are within what three runs of each can tell apart, so they are not claimed as a gain.

What the work was for is memory, measured by `make perf-memory` and `make perf-soak` (`2026-11-30-soak.md`): after a 120 s read Parakeet now keeps 14 MB where it kept 750 MB, and after a 12-sentence render Kokoro keeps 47 MB where it kept 880 MB.
