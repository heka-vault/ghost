/**
 * The mock daemon's memory (#196): `GET /memory` and `GET /memory/history` as `ghostd`
 * answers them, made up. Working memory is the parts added up, as the daemon's is, and moves
 * a little on each ask; the samples are one every 15 minutes, climbing slowly through the day
 * with a step where a long session loaded the windowed voice, and a night Ghost wasn't running.
 * No number here was measured.
 *
 * `?memory=empty`: no samples yet and no model loaded; `?memory=noheap`: a daemon that can't
 * read its heap (off glibc).
 */
import type { MemoryHistoryView, MemorySampleView, MemoryView, ModelLoadView } from "@ghost/client-ts";

import { seeded } from "./scenarios";

export type MemoryDesign = "empty" | "noheap";

const MB = 1024 * 1024;
const EVERY_SECS = 900;

const MODELS: ModelLoadView[] = [
  { model: "parakeet", ms: 2_140, bytes: 1_210 * MB },
  { model: "kokoro", ms: 860, bytes: 402 * MB },
  { model: "smart_turn", ms: 120, bytes: 34 * MB },
];

/** The view at the `n`th ask: pure, so a test can hold it. */
export function memoryAt(n: number, design: MemoryDesign | null): MemoryView {
  const wobble = Math.round(Math.sin(n * 0.7) * 3 * MB);
  const rust = 96 * MB + wobble;
  const native = (design === "empty" ? 40 : 1_560) * MB;
  const free = 318 * MB + Math.round(Math.cos(n * 0.4) * 6 * MB);
  const other = 74 * MB;
  const anonymous = rust + native + free + other;
  const file = 212 * MB;
  return {
    at: new Date().toISOString(),
    process: { resident: anonymous + file, anonymous, file, swapped: 18 * MB, peak_resident: anonymous + file + 640 * MB, threads: 61, open_files: 94 },
    heap: design === "noheap" ? null : { in_use: rust + native, free, mapped: 1_100 * MB },
    rust_heap: design === "noheap" ? null : rust,
    native_heap: design === "noheap" ? null : native,
    tasks: { alive: 143 + (n % 4), workers: 8 },
    models: design === "empty" ? [] : MODELS,
  };
}

/** A week of samples ending now: what `GET /memory/history` keeps. */
export function memorySamples(now: number = Date.now()): MemorySampleView[] {
  const rand = seeded(196);
  const out: MemorySampleView[] = [];
  const n = (7 * 24 * 3600) / EVERY_SECS;
  for (let i = n; i >= 0; i--) {
    const at = now - i * EVERY_SECS * 1000;
    const hoursAgo = (i * EVERY_SECS) / 3600;
    // The night two days ago Ghost wasn't running: no samples.
    if (hoursAgo > 40 && hoursAgo < 48) continue;
    // Since Ghost last started: a slow climb, a step where the windowed voice loaded.
    const since = hoursAgo <= 40 ? 40 - hoursAgo : 168 - hoursAgo;
    const step = hoursAgo < 9 ? 160 * MB : 0;
    const anonymous = Math.round(1_620 * MB + since * 4 * MB + step + (rand() - 0.5) * 30 * MB);
    const swapped = hoursAgo < 20 ? Math.round(18 * MB + (20 - hoursAgo) * 2 * MB) : 0;
    out.push({
      at: new Date(at).toISOString(),
      resident: anonymous + 212 * MB,
      anonymous,
      swapped,
      heap_in_use: anonymous - 392 * MB,
      heap_free: 318 * MB,
      rust_heap: 96 * MB,
      threads: 61,
      open_files: 94,
      tasks: 143,
    });
  }
  return out;
}

export class MockMemory {
  private asks = 0;

  constructor(private design: MemoryDesign | null) {}

  handle(method: string, path: string, query: URLSearchParams): MemoryView | MemoryHistoryView | undefined {
    if (method !== "GET") return undefined;
    if (path === "/memory") return memoryAt(this.asks++, this.design);
    if (path === "/memory/history") {
      const hours = Math.max(1, Math.min(168, Number(query.get("hours") ?? 24) || 24));
      const now = Date.now();
      const since = now - hours * 3600_000;
      const samples = this.design === "empty" ? [] : memorySamples(now).filter((s) => Date.parse(s.at) >= since);
      return { every_secs: EVERY_SECS, samples };
    }
    return undefined;
  }
}
