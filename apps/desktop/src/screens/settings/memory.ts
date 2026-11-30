/**
 * Owner: settings. What Developer's live views say about Ghost's memory (#196), as plain
 * functions so a test can hold them: the parts that add up to Ghost's working memory, the
 * models as loaded, the trend's line, and the poll that asks while the page is open.
 *
 * Numbers only, as `GET /memory` and `GET /memory/history` give them: no words, no paths.
 * The breakdown is `ghostd memory`'s (crates/ghostd/src/memory_cli.rs): working memory (the
 * process's anonymous memory) = the heap in use (Ghost's own code + the native libraries)
 * + what malloc holds freed + the rest (thread stacks, mappings outside malloc).
 */
import type { MemorySampleView, MemoryView, ModelLoadView } from "@ghost/client-ts";

import { bytesText } from "../hear/wakeTakes";

/** The page asks for memory this often while it is shown. */
export const MEMORY_POLL_MS = 5000;
/** And for the samples this often: the daemon keeps one every 15 minutes. */
export const HISTORY_POLL_MS = 60_000;

/** Sizes as the rest of the app and `ghostd memory` write them: binary units, “412 MB”. */
export const memBytes = bytesText;

export type PartKey = "rust" | "native" | "heap" | "free" | "other";

/** One part of working memory. */
export interface MemoryPart {
  key: PartKey;
  title: string;
  description: string;
  bytes: number;
}

const PART_WORDS: Record<PartKey, [title: string, description: string]> = {
  rust: ["Ghost’s own code", "Sessions, transcripts, apps’ results and everything else Ghost’s own code holds."],
  native: ["Speech models and audio libraries", "What the libraries Ghost runs hold: the speech models’ runtime (ONNX Runtime), espeak-ng for the voice, PipeWire for sound."],
  heap: ["In use", "Ghost’s own code and the speech models together: this system doesn’t say which holds what."],
  free: ["Freed, not given back", "Freed by Ghost and kept by the allocator for later instead of handed back to the system. A number that only climbs is memory Ghost can’t reuse."],
  other: ["Everything else", "Thread stacks and memory mapped outside the allocator."],
};

/**
 * The parts that add up to working memory, largest first within the heap: Ghost's own code
 * and the native libraries (or the heap in use as one, when Rust's share isn't counted),
 * freed not given back, and everything else. Empty when the daemon can't read its heap
 * (off glibc): then working memory is one number.
 */
export function breakdown(v: MemoryView): MemoryPart[] {
  if (!v.heap) return [];
  const part = (key: PartKey, bytes: number): MemoryPart => ({ key, title: PART_WORDS[key][0], description: PART_WORDS[key][1], bytes });
  const inUse = v.heap.in_use;
  const parts: MemoryPart[] =
    typeof v.rust_heap === "number" && typeof v.native_heap === "number"
      ? [part("rust", v.rust_heap), part("native", v.native_heap)]
      : [part("heap", inUse)];
  parts.push(part("free", v.heap.free));
  parts.push(part("other", Math.max(0, v.process.anonymous - inUse - v.heap.free)));
  return parts;
}

/** Each part's share of working memory, 0 to 1, for the bar. */
export function shares(parts: readonly MemoryPart[]): number[] {
  const total = parts.reduce((s, p) => s + p.bytes, 0);
  return parts.map((p) => (total > 0 ? p.bytes / total : 0));
}

const MODEL_WORDS: Record<string, string> = {
  parakeet: "Speech to text (Parakeet)",
  kokoro: "Ghost’s voice (Kokoro)",
  kokoro_windowed: "Ghost’s voice, windowed (Kokoro)",
  smart_turn: "End of your turn (Smart Turn)",
};

/** A model's name in words, its own name after; a model this build doesn't know by its name. */
export function modelTitle(model: string): string {
  return MODEL_WORDS[model] ?? model;
}

/** A load's time: “840 ms”, “2.4 s”. */
export function loadTime(ms: number): string {
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** “612 MB · 2.4 s to load” */
export function modelLoadLine(m: ModelLoadView): string {
  return `${memBytes(m.bytes)} · ${loadTime(m.ms)} to load`;
}

/** The trend's ranges: the last day or the last week. */
export type TrendRange = "day" | "week";
export const RANGE_HOURS: Record<TrendRange, number> = { day: 24, week: 168 };

/** How a value moved from the first sample to the last: “+212 MB”, “−40 MB”, “no change”. */
export function moved(first: number, last: number): string {
  const d = last - first;
  if (d === 0) return "no change";
  return `${d > 0 ? "+" : "−"}${memBytes(Math.abs(d))}`;
}

export interface TrendLine {
  /** The area under working memory, as an SVG path in a `w` by `h` box. */
  area: string;
  /** Working memory's edge. */
  line: string;
  /** Swapped out, drawn quietly; empty when nothing was ever swapped. */
  swapped: string;
  /** The top of the scale, bytes. */
  top: number;
}

/** A round top for the scale in the units the sizes are written in: “2.0 GB”, “640 MB”. */
export function niceTop(max: number): number {
  if (max <= 0) return 1;
  let unit = 1;
  while (max / unit >= 1024) unit *= 1024;
  for (const m of [1, 1.25, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10, 12.5, 15, 20, 25, 30, 40, 50, 60, 80, 100, 125, 150, 200, 250, 300, 400, 500, 600, 800, 1024]) {
    if (m * unit >= max) return m * unit;
  }
  return 1024 * unit;
}

/** Two samples further apart than this were not taken in one run of Ghost: the line breaks. */
export const GAP_MS = 2 * 900_000;

/** The samples in runs: a new run where Ghost wasn't running long enough to miss a sample. */
export function runsOf(samples: readonly MemorySampleView[]): MemorySampleView[][] {
  const runs: MemorySampleView[][] = [];
  let prev = -Infinity;
  for (const s of samples) {
    const t = Date.parse(s.at);
    if (!runs.length || t - prev > GAP_MS) runs.push([]);
    runs[runs.length - 1].push(s);
    prev = t;
  }
  return runs;
}

/**
 * The trend over `[from, to]` (ms since the epoch): x by each sample's time, so a stretch
 * Ghost wasn't running is a gap, not squeezed out or bridged; y from 0 to a round top.
 */
export function trendLine(samples: readonly MemorySampleView[], from: number, to: number, w: number, h: number): TrendLine {
  const top = niceTop(Math.max(0, ...samples.map((s) => Math.max(s.anonymous, s.swapped))));
  const span = Math.max(1, to - from);
  const x = (s: MemorySampleView) => (Math.max(0, Math.min(1, (Date.parse(s.at) - from) / span)) * w).toFixed(1);
  const y = (v: number) => (h - (v / top) * h).toFixed(1);
  const runs = runsOf(samples);
  const path = (run: MemorySampleView[], v: (s: MemorySampleView) => number) => run.map((s, i) => `${i ? "L" : "M"}${x(s)},${y(v(s))}`).join(" ");
  const line = runs.map((r) => path(r, (s) => s.anonymous)).join(" ");
  const area = runs.map((r) => `M${x(r[0])},${h} ${r.map((s) => `L${x(s)},${y(s.anonymous)}`).join(" ")} L${x(r[r.length - 1])},${h} Z`).join(" ");
  const swapped = samples.some((s) => s.swapped > 0) ? runs.map((r) => path(r, (s) => s.swapped)).join(" ") : "";
  return { area, line, swapped, top };
}

/** The sentence under the trend: how many samples and how working memory moved. */
export function trendSummary(samples: readonly MemorySampleView[]): string {
  if (!samples.length) return "No samples yet. Ghost keeps a sample every 15 minutes.";
  const first = samples[0];
  const last = samples[samples.length - 1];
  const n = samples.length;
  const swap = last.swapped > 0 || first.swapped > 0 ? `; swapped out ${moved(first.swapped, last.swapped)}` : "";
  return `${n} sample${n === 1 ? "" : "s"}, one every 15 minutes. Working memory ${memBytes(first.anonymous)} to ${memBytes(last.anonymous)} (${moved(first.anonymous, last.anonymous)})${swap}.`;
}

/**
 * Ask `ask` now and every `every` ms until the returned stop is called, skipping a turn while
 * the window is hidden; an answer that arrives after stop is dropped. The page calls it from
 * an effect and stops it when it unmounts, so nothing is asked once the page is gone.
 */
export function poll<T>(
  ask: () => Promise<T>,
  every: number,
  onAnswer: (v: T) => void,
  onError: (e: unknown) => void,
  hidden: () => boolean = () => typeof document !== "undefined" && document.visibilityState === "hidden",
): () => void {
  let alive = true;
  const once = () => {
    if (!alive || hidden()) return;
    ask().then(
      (v) => alive && onAnswer(v),
      (e: unknown) => alive && onError(e),
    );
  };
  once();
  const t = setInterval(once, every);
  return () => {
    alive = false;
    clearInterval(t);
  };
}
