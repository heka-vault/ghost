import { describe, expect, it, vi } from "vitest";

import type { DictationLiveView } from "@ghost/client-ts";
import { createDictationLive } from "@ghost/ui";

import { type DraftBackend, createDraftStore, finishedNote, memoryDraft, outcomeSentence, rebase } from "../src/app/draftStore";

const view = (o: Partial<DictationLiveView> = {}): DictationLiveView => ({ scene: "listening", key: true, level: null, text: null, into: "ghost", seconds: 1, limit_secs: 600, sentence: null, app_id: null, style_bucket: null, ...o });

/** Microtasks only, so it works under fake timers too. */
const ticks = async (n = 10) => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};

/** A backend whose answers wait until the test lets them go, over the shell's rules. */
function held() {
  const copied: string[] = [];
  const inner = memoryDraft({
    write: async (t) => {
      copied.push(t);
    },
  });
  const waiting: (() => void)[] = [];
  let fail = 0;
  const later = <T>(f: () => Promise<T>) =>
    new Promise<T>((resolve, reject) =>
      waiting.push(() => {
        if (fail > 0) {
          fail -= 1;
          reject(new Error("gone"));
        } else void f().then(resolve);
      }),
    );
  const backend: DraftBackend = {
    get: () => later(() => inner.get()),
    set: (text, base, page) => later(() => inner.set(text, base, page)),
    discard: (base) => later(() => inner.discard(base)),
    copy: (base) => later(() => inner.copy(base)),
    onChange: (fn) => inner.onChange(fn),
  };
  return {
    backend,
    inner,
    copied,
    pending: () => waiting.length,
    failNext: (n = 1) => {
      fail = n;
    },
    /** Answer everything on its way, and what that starts, until nothing is. */
    async flush() {
      await ticks();
      for (let i = 0; i < 50 && waiting.length; i++) {
        waiting.shift()?.();
        await ticks();
      }
    },
  };
}

describe("a finished note (ADR 0077)", () => {
  it("is the draft scene's words only, never a preview or an end that was let go", () => {
    for (const scene of ["starting", "listening", "writing", "typed", "clipboard", "stopped", "nothing_heard"] as const) expect(finishedNote(view({ scene, text: "Preview" }))).toBeNull();
    expect(finishedNote(view({ scene: "draft", text: "Final." }))).toBe("Final.");
    expect(finishedNote(view({ scene: "draft", text: "  " }))).toBeNull();
    expect(finishedNote(null)).toBeNull();
  });
});

describe("the draft's own rules (the shell's, in memory)", () => {
  it("adds a note after what was there, and a write made before it keeps it", async () => {
    const d = memoryDraft();
    d.note("One.");
    const base = d.peek().revision;
    d.note("Two.");
    expect(await d.set("One, edited.", base)).toEqual({ text: "One, edited. Two.", revision: 3, recording: false });
    // A write from before another write loses.
    expect((await d.set("stale", base)).text).toBe("One, edited. Two.");
  });

  it("keeps the notes when a write changes nothing, so a stale editor's next write still gets them", async () => {
    // The old rule cleared the notes before seeing that nothing changed.
    const d = memoryDraft();
    d.note("One.");
    const base = d.peek().revision;
    d.note("Two.");
    expect((await d.set("One.", base, "box")).text).toBe("One. Two.");
    expect(d.peek().revision).toBe(2);
    expect((await d.set("One, edited.", base, "editor")).text).toBe("One, edited. Two.");
  });

  it("takes the same page going on from its base, and no one else's stale write", async () => {
    const d = memoryDraft();
    d.note("Hi.");
    await d.set("Hi. Dear", 1, "a");
    d.note("Later.");
    expect((await d.set("Hi. Dear Dana", 1, "a")).text).toBe("Hi. Dear Dana Later.");
    expect((await d.set("x", 1, "b")).text).toBe("Hi. Dear Dana Later.");
    expect((await d.set("x", 1)).text).toBe("Hi. Dear Dana Later.");
  });

  it("discards only the draft the operator saw, and a write from before it never brings it back", async () => {
    const d = memoryDraft();
    expect((await d.discard(0)).refused).toBe("empty");
    d.note("Seen.");
    const seen = d.peek().revision;
    d.note("Arrived as they clicked.");
    const refused = await d.discard(seen);
    expect(refused.refused).toBe("changed");
    expect(refused.draft.text).toBe("Seen. Arrived as they clicked.");
    expect((await d.discard(refused.draft.revision)).refused).toBeNull();
    expect(d.peek().text).toBe("");
    expect((await d.set("Seen.", seen, "a")).text).toBe("");
    d.recording(true);
    d.note("Fresh.");
    expect((await d.discard(d.peek().revision)).refused).toBe("recording");
    expect((await d.copy(d.peek().revision)).refused).toBe("recording");
  });

  it("rebases words typed while a write was on its way", () => {
    expect(rebase("Hi", "Hi", "Hi there")).toBe("Hi there");
    expect(rebase("Hi", "Hi Note.", "Hi there")).toBe("Hi there Note.");
    expect(rebase("", "Note.", "New words")).toBe("New words Note.");
    expect(rebase("Mine", "Theirs", "Mine more")).toBeNull();
  });
});

describe("a window's copy of the tray's draft", () => {
  it("reads the draft as it opens, and again after a reload", async () => {
    const h = held();
    h.inner.note("Kept while hidden.");
    const a = createDraftStore(h.backend);
    expect(a.get()).toBe("");
    await h.flush();
    expect(a.get()).toBe("Kept while hidden.");
    a.set("Kept while hidden, edited.");
    await h.flush();
    a.close();
    // The editor reloads: a new page, the same draft.
    const b = createDraftStore(h.backend);
    await h.flush();
    expect(b.get()).toBe("Kept while hidden, edited.");
  });

  it("gets each note once, from the change it is told of", async () => {
    const h = held();
    const s = createDraftStore(h.backend);
    await h.flush();
    h.inner.note("Ship it Friday.");
    await h.flush();
    expect(s.get()).toBe("Ship it Friday.");
    // Told again (a late or repeated change): nothing is added twice.
    await h.flush();
    expect(s.get()).toBe("Ship it Friday.");
    expect(h.inner.peek().text).toBe("Ship it Friday.");
  });

  it("keeps a note that arrives while an edit is on its way, and the words typed meanwhile", async () => {
    const h = held();
    const s = createDraftStore(h.backend);
    await h.flush();
    s.set("Dear Dana,");
    expect(h.pending()).toBe(1);
    h.inner.note("see you Thursday.");
    s.set("Dear Dana, hi");
    await h.flush();
    expect(s.get()).toBe("Dear Dana, hi see you Thursday.");
    expect(h.inner.peek().text).toBe("Dear Dana, hi see you Thursday.");
    await s.settled();
  });

  it("keeps a note that races a send, and never sends anything itself", async () => {
    const h = held();
    const s = createDraftStore(h.backend);
    await h.flush();
    s.set("Send this.");
    await h.flush();
    // The composer sends: the box empties, and a note arrives before the write lands.
    s.set("");
    h.inner.note("Keep this.");
    await h.flush();
    expect(s.get()).toBe("Keep this.");
    // A failed send gives the words back as before.
    s.set((now) => now || "Send this.");
    await h.flush();
    expect(s.get()).toBe("Keep this.");
  });

  it("puts words typed before the draft arrived after it", async () => {
    const h = held();
    h.inner.note("Earlier.");
    const s = createDraftStore(h.backend);
    s.set("Typed now");
    await h.flush();
    expect(s.get()).toBe("Earlier. Typed now");
    expect(h.inner.peek().text).toBe("Earlier. Typed now");
  });

  it("loses to another window's newer write and shows it", async () => {
    const h = held();
    const a = createDraftStore(h.backend);
    const b = createDraftStore(h.backend);
    await h.flush();
    a.set("From the box");
    b.set("From the editor");
    await h.flush();
    expect(h.inner.peek().text).toBe("From the box");
    expect(a.get()).toBe("From the box");
    expect(b.get()).toBe("From the box");
  });

  it("keeps an edit that couldn't be written and writes it again", async () => {
    vi.useFakeTimers();
    try {
      const h = held();
      const s = createDraftStore(h.backend, { retryMs: 100 });
      await h.flush();
      h.failNext();
      s.set("Not lost.");
      await h.flush();
      expect(s.get()).toBe("Not lost.");
      expect(h.inner.peek().text).toBe("");
      await vi.advanceTimersByTimeAsync(100);
      await h.flush();
      expect(h.inner.peek().text).toBe("Not lost.");
      await s.settled();
      s.close();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the editor's Copy and Discard", () => {
  it("Discard writes the edit on its way first, then discards exactly what was shown", async () => {
    const h = held();
    h.inner.note("One.");
    const s = createDraftStore(h.backend);
    await h.flush();
    s.set("One, edited.");
    const done = s.discard("One, edited.");
    await h.flush();
    expect(await done).toBe("done");
    expect(s.get()).toBe("");
    expect(h.inner.peek().text).toBe("");
    // The next note is a draft of its own.
    h.inner.note("Fresh.");
    await h.flush();
    expect(s.get()).toBe("Fresh.");
  });

  it("Discard does nothing when a note arrived after the operator looked, and shows the note", async () => {
    const h = held();
    h.inner.note("Seen.");
    const s = createDraftStore(h.backend);
    await h.flush();
    const seen = s.get();
    // The note lands while Discard is on its way to the shell.
    const done = s.discard(seen);
    await ticks();
    h.inner.note("New note.");
    await h.flush();
    expect(await done).toBe("changed");
    expect(h.inner.peek().text).toBe("Seen. New note.");
    expect(s.get()).toBe("Seen. New note.");
    // And when it landed before the click: the words shown are no longer the draft's.
    h.inner.note("Another.");
    const again = s.discard(seen);
    await h.flush();
    expect(await again).toBe("changed");
    expect(h.inner.peek().text).toBe("Seen. New note. Another.");
  });

  it("Copy takes the words shown, through the shell, and waits while a dictation records", async () => {
    const h = held();
    h.inner.note("Copy me.");
    const s = createDraftStore(h.backend);
    await h.flush();
    h.inner.recording(true);
    await h.flush();
    expect(s.recording()).toBe(true);
    expect(await s.copy("Copy me.")).toBe("recording");
    expect(await s.discard("Copy me.")).toBe("recording");
    h.inner.recording(false);
    await h.flush();
    expect(s.recording()).toBe(false);
    const done = s.copy("Copy me.");
    await h.flush();
    expect(await done).toBe("done");
    expect(h.copied).toEqual(["Copy me."]);
    // Nothing to copy, and words that aren't the draft's.
    expect(await s.copy("Not these.")).toBe("changed");
    expect(h.copied).toEqual(["Copy me."]);
  });

  it("says what happened without the words", () => {
    for (const kind of ["copy", "discard"] as const)
      for (const o of ["done", "changed", "recording", "empty", "failed"] as const) expect(outcomeSentence(kind, o)).toMatch(/\S/);
    expect(outcomeSentence("discard", "changed")).toContain("nothing was discarded");
  });
});

describe("an edit survives the page going away", () => {
  it("sends the edit not yet sent as the page closes, and the next page reads it with the note that raced it", async () => {
    const h = held();
    h.inner.note("Hi.");
    const a = createDraftStore(h.backend);
    await h.flush();
    a.set("Hi. Dear");
    // On its way; the operator types on and the page reloads before the answer.
    a.set("Hi. Dear Dana,");
    h.inner.note("Later.");
    a.flush();
    a.close();
    await h.flush();
    const b = createDraftStore(h.backend);
    await h.flush();
    expect(h.inner.peek().text).toBe("Hi. Dear Dana, Later.");
    expect(b.get()).toBe("Hi. Dear Dana, Later.");
  });

  it("a hidden editor's page keeps writing: its edit lands while no window is shown", async () => {
    const h = held();
    const s = createDraftStore(h.backend);
    await h.flush();
    s.set("Typed, then the window closed.");
    // Closing the editor hides it (lib.rs); the page and its store live on.
    await h.flush();
    await s.settled();
    expect(h.inner.peek().text).toBe("Typed, then the window closed.");
  });
});

describe("in the browser, the page's dictation stands in for the shell", () => {
  it("adds a finished note once, whatever is announced, and no preview or cancelled words", async () => {
    const { draftStore, noteFromPage } = await import("../src/app/draft");
    const s = draftStore();
    const live = createDictationLive();
    // As DraftProvider does, and twice over, as StrictMode's second subscription would.
    live.subscribe(() => noteFromPage(live.get()));
    live.subscribe(() => noteFromPage(live.get()));
    live.push(view({ scene: "starting" }));
    live.push(view({ scene: "listening", text: "Run the tests" }));
    live.push(view({ scene: "stopped", sentence: "Cancelled." }));
    live.push(view({ scene: "starting" }));
    live.push(view({ scene: "listening", text: "Ship it" }));
    live.push(view({ scene: "writing" }));
    live.push(view({ scene: "draft", text: "Ship it Friday." }));
    // The same end announced again, and a second look at the same view.
    noteFromPage(live.get());
    live.push(view({ scene: "draft", text: "Ship it Friday." }));
    await ticks();
    await s.settled();
    expect(s.get()).toBe("Ship it Friday.");
    // The next dictation's note, even with the same words, is a note of its own.
    live.push(view({ scene: "starting" }));
    live.push(view({ scene: "draft", text: "Ship it Friday." }));
    await ticks();
    await s.settled();
    expect(s.get()).toBe("Ship it Friday. Ship it Friday.");
  });
});
