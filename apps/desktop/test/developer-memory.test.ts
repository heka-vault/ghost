/**
 * Developer's memory (#196): what Ghost's memory is made of, rendered from a `MemoryView`; the
 * parts adding up to working memory as `ghostd memory` adds them; the models as loaded; the
 * trend's plain sentence when there are no samples yet; and the poll that stops with the page.
 */
import type { MemoryHistoryView, MemoryView } from "@ghost/client-ts";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";

import { memoryAt, MockMemory, memorySamples } from "../src/design/mock/memory";
import { MemoryModels, MemoryNow, MemoryTrend } from "../src/screens/settings/Memory";
import { breakdown, memBytes, modelLoadLine, moved, niceTop, poll, runsOf, shares, trendLine, trendSummary } from "../src/screens/settings/memory";

const MB = 1024 * 1024;

const VIEW: MemoryView = {
  at: "2026-11-30T10:00:00Z",
  process: { resident: 2_100 * MB, anonymous: 1_900 * MB, file: 200 * MB, swapped: 12 * MB, peak_resident: 2_600 * MB, threads: 58, open_files: 91 },
  heap: { in_use: 1_500 * MB, free: 300 * MB, mapped: 900 * MB },
  rust_heap: 100 * MB,
  native_heap: 1_400 * MB,
  tasks: { alive: 140, workers: 8 },
  models: [
    { model: "parakeet", ms: 2_140, bytes: 1_210 * MB },
    { model: "kokoro", ms: 860, bytes: 402 * MB },
  ],
};

describe("what working memory is made of", () => {
  it("adds up to working memory, part by part, as ghostd memory does", () => {
    const parts = breakdown(VIEW);
    expect(parts.map((p) => p.title)).toEqual(["Ghost’s own code", "Speech models and audio libraries", "Freed, not given back", "Everything else"]);
    expect(parts.map((p) => p.bytes / MB)).toEqual([100, 1_400, 300, 100]);
    expect(parts.reduce((s, p) => s + p.bytes, 0)).toBe(VIEW.process.anonymous);
    const s = shares(parts);
    expect(s.reduce((a, b) => a + b, 0)).toBeCloseTo(1);
  });

  it("adds up in the mock too, ask after ask", () => {
    for (let n = 0; n < 20; n++) {
      const v = memoryAt(n, null);
      expect(breakdown(v).reduce((s, p) => s + p.bytes, 0)).toBe(v.process.anonymous);
    }
  });

  it("shows the heap as one part when Ghost's own share isn't counted, and none off glibc", () => {
    const one = breakdown({ ...VIEW, rust_heap: null, native_heap: null });
    expect(one.map((p) => p.key)).toEqual(["heap", "free", "other"]);
    expect(one.reduce((s, p) => s + p.bytes, 0)).toBe(VIEW.process.anonymous);
    expect(breakdown({ ...VIEW, heap: null, rust_heap: null, native_heap: null })).toEqual([]);
  });

  it("never says less than nothing for the rest", () => {
    const odd = breakdown({ ...VIEW, process: { ...VIEW.process, anonymous: 1_000 * MB } });
    expect(odd.find((p) => p.key === "other")?.bytes).toBe(0);
  });
});

describe("the memory section", () => {
  it("renders a MemoryView in plain words, with the sizes as the app writes them", () => {
    const html = renderToStaticMarkup(createElement(MemoryNow, { view: VIEW }));
    for (const words of ["In memory", "Working memory", "Ghost’s own code", "Speech models and audio libraries", "Freed, not given back", "Swapped out", "Threads", "Open files", "Live tasks"]) {
      expect(html).toContain(words);
    }
    expect(html).toContain(memBytes(VIEW.process.resident));
    expect(html).toContain("2.1 GB");
    expect(html).toContain("1.9 GB");
    expect(html).toContain("300 MB");
    expect(html).toContain(">12 MB<");
    expect(html).toContain(">140<");
    expect(html).toContain("on 8 workers");
    // No jargon in the labels.
    expect(html).not.toMatch(/\bRSS\b|\banonymous\b|\bmalloc\b|\bMCP\b/i);
  });

  it("says working memory is one number when the parts can't be read", () => {
    const html = renderToStaticMarkup(createElement(MemoryNow, { view: { ...VIEW, heap: null, rust_heap: null, native_heap: null, tasks: null } }));
    expect(html).toContain("doesn’t say what it is made of");
    expect(html).not.toContain("Freed, not given back");
    expect(html).not.toContain("Live tasks");
  });

  it("lists the models as loaded, each with its memory and load time", () => {
    expect(modelLoadLine(VIEW.models[0])).toBe("1.2 GB · 2.1 s to load");
    expect(modelLoadLine(VIEW.models[1])).toBe("402 MB · 860 ms to load");
    const html = renderToStaticMarkup(createElement(MemoryModels, { view: VIEW }));
    expect(html).toContain("Speech to text (Parakeet)");
    expect(html).toContain("Ghost’s voice (Kokoro)");
    const none = renderToStaticMarkup(createElement(MemoryModels, { view: { ...VIEW, models: [] } }));
    expect(none).toContain("None loaded yet");
  });
});

describe("the trend", () => {
  const empty: MemoryHistoryView = { every_secs: 900, samples: [] };

  it("says plainly when there are no samples yet", () => {
    expect(trendSummary([])).toBe("No samples yet. Ghost keeps a sample every 15 minutes.");
    const html = renderToStaticMarkup(createElement(MemoryTrend, { history: empty, range: "day" }));
    expect(html).toContain("Ghost keeps a sample every 15 minutes");
    expect(html).not.toContain("<svg");
  });

  it("draws working memory and, quietly, what was swapped out", () => {
    const now = Date.parse("2026-11-30T12:00:00Z");
    const samples = memorySamples(now).filter((s) => Date.parse(s.at) >= now - 24 * 3600_000);
    expect(samples.length).toBeGreaterThan(90);
    const t = trendLine(samples, now - 24 * 3600_000, now, 600, 120);
    expect(t.line.startsWith("M")).toBe(true);
    expect(t.area.endsWith("Z")).toBe(true);
    expect(t.swapped).not.toBe("");
    expect(t.top).toBeGreaterThanOrEqual(Math.max(...samples.map((s) => s.anonymous)));
    const html = renderToStaticMarkup(createElement(MemoryTrend, { history: { every_secs: 900, samples }, range: "day", now }));
    expect(html).toContain("Working memory");
    expect(html).toContain("Swapped out");
    expect(html).toContain("The last day");
    // Nothing swapped: no second line.
    expect(trendLine(samples.map((s) => ({ ...s, swapped: 0 })), now - 24 * 3600_000, now, 600, 120).swapped).toBe("");
  });

  it("breaks the line where Ghost wasn't running", () => {
    const now = Date.parse("2026-11-30T12:00:00Z");
    const week = memorySamples(now);
    // The mock's night off two days ago: two runs, and the line starts again after it.
    expect(runsOf(week)).toHaveLength(2);
    const t = trendLine(week, now - 168 * 3600_000, now, 600, 120);
    expect(t.line.match(/M/g)).toHaveLength(2);
    expect(t.area.match(/Z/g)).toHaveLength(2);
  });

  it("says how working memory moved", () => {
    expect(moved(100 * MB, 312 * MB)).toBe("+212 MB");
    expect(moved(312 * MB, 272 * MB)).toBe("−40 MB");
    expect(moved(5, 5)).toBe("no change");
    expect(memBytes(niceTop(1.9 * 1024 * MB))).toBe("2.0 GB");
    expect(memBytes(niceTop(610 * MB))).toBe("800 MB");
    expect(niceTop(0)).toBe(1);
  });

  it("answers the week and the day from the mock, and nothing with ?memory=empty", () => {
    const m = new MockMemory(null);
    const day = m.handle("GET", "/memory/history", new URLSearchParams("hours=24")) as MemoryHistoryView;
    const week = m.handle("GET", "/memory/history", new URLSearchParams("hours=168")) as MemoryHistoryView;
    expect(week.samples.length).toBeGreaterThan(day.samples.length);
    expect((new MockMemory("empty").handle("GET", "/memory/history", new URLSearchParams()) as MemoryHistoryView).samples).toEqual([]);
  });
});

describe("the poll", () => {
  afterEach(() => vi.useRealTimers());

  it("asks now and every few seconds, and stops when the page goes", async () => {
    vi.useFakeTimers();
    const ask = vi.fn(() => Promise.resolve(VIEW));
    const got = vi.fn();
    const stop = poll(ask, 5000, got, () => {}, () => false);
    expect(ask).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(ask).toHaveBeenCalledTimes(4);
    expect(got).toHaveBeenCalledTimes(4);
    stop();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ask).toHaveBeenCalledTimes(4);
  });

  it("drops an answer that arrives after the page went", async () => {
    let answer: (v: MemoryView) => void = () => {};
    const got = vi.fn();
    const stop = poll(() => new Promise<MemoryView>((r) => (answer = r)), 5000, got, () => {}, () => false);
    stop();
    answer(VIEW);
    await Promise.resolve();
    expect(got).not.toHaveBeenCalled();
  });

  it("doesn't ask while the window is hidden", async () => {
    vi.useFakeTimers();
    const ask = vi.fn(() => Promise.resolve(VIEW));
    const stop = poll(ask, 5000, () => {}, () => {}, () => true);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(ask).not.toHaveBeenCalled();
    stop();
  });
});
