/**
 * The one unsent draft as a window sees it (docs/design/ghost-voice-interface.md, Removal
 * order 2). Inside Tauri the draft is the tray's (`src-tauri/src/draft.rs`): held in memory by
 * the shell, so it outlives a reload or a hidden window and is gone on Quit. A finished note is
 * added there, once, from the shell's own connection; this window reads it with `draft_get`,
 * writes with `draft_set` and is told of a change by `ghost://draft`, which carries no words.
 * In a browser (design mode, `vite dev`) `memoryDraft` stands in with the same rules.
 *
 * Plain TypeScript: the store's races are tested in Node (test/draft.test.ts).
 */
import type { DictationLiveView } from "@ghost/client-ts";

export interface DraftSnapshot {
  text: string;
  revision: number;
  /** A dictation is recording: its note may land any moment, so Copy and Discard wait. */
  recording?: boolean;
}

/** What a window is told of a change: never the words. */
export interface DraftChange {
  revision: number;
  recording?: boolean;
}

/** Why the shell did nothing for a Copy or a Discard (`draft.rs`, `Refused`). */
export type DraftRefused = "changed" | "recording" | "empty";

/** The answer to a Copy or a Discard: the draft afterwards, and why nothing was done if not. */
export interface DraftAct {
  draft: DraftSnapshot;
  refused: DraftRefused | null;
}

/** Where the draft is held. */
export interface DraftBackend {
  get(): Promise<DraftSnapshot>;
  /** The window's text, made from `base` by the page `page`; answers the draft afterwards. */
  set(text: string, base: number, page?: string): Promise<DraftSnapshot>;
  /** The operator's Discard of the draft they saw at `base`. */
  discard(base: number): Promise<DraftAct>;
  /** The operator's Copy of the draft they saw at `base`. Rejects when it couldn't copy. */
  copy(base: number): Promise<DraftAct>;
  /** Told when the draft changed anywhere, or a dictation began or ended; never its words. */
  onChange(fn: (c: DraftChange) => void): () => void;
}

/** The most a draft holds (bytes in the shell; characters here, which is no more). */
export const DRAFT_MAX = 256 * 1024;
/** The notes kept for writes in flight (`draft.rs`, `NOTES_KEPT`). */
const NOTES_KEPT = 32;

export function boxText(base: string, words: string): string {
  if (!base.trim()) return words;
  return /\s$/.test(base) ? base + words : `${base} ${words}`;
}

/** A dictation's finished note, or null: a preview or an end that was let go never is one. */
export function finishedNote(v: Pick<DictationLiveView, "scene" | "text"> | null | undefined): string | null {
  return v?.scene === "draft" && v.text?.trim() ? v.text : null;
}

/**
 * The words typed here while a write was on its way, on top of the draft that write was
 * answered with: the notes the answer added go after them. Null when the write lost to
 * another window's, and the answer stands.
 */
export function rebase(sent: string, answered: string, local: string): string | null {
  if (answered === sent) return local;
  if (!sent.trim()) return boxText(local, answered);
  if (!answered.startsWith(sent)) return null;
  const added = answered.slice(sent.length).replace(/^\s+/, "");
  return added ? boxText(local, added) : local;
}

/**
 * The draft held in this page, with the shell's rules (draft.rs): a note added once after
 * what was there; a write made before a note gets the note again, and one that changes nothing
 * keeps the notes; a write from before another write loses, unless it is the same page going on
 * from no earlier; Copy and Discard only of the draft the operator saw and never while a
 * dictation records. For the browser and for tests.
 */
export function memoryDraft(opts: { write?: (text: string) => Promise<void> } = {}): DraftBackend & {
  note(words: string): void;
  recording(on: boolean): void;
  peek(): DraftSnapshot;
} {
  let text = "";
  let revision = 0;
  let written = 0;
  let writer: { page: string; base: number } | null = null;
  let notes: { revision: number; words: string }[] = [];
  let forgotBefore = 0;
  let recording = false;
  const subs = new Set<(c: DraftChange) => void>();
  const tell = () => {
    for (const fn of subs) fn({ revision, recording });
  };
  const snap = (): DraftSnapshot => ({ text, revision, recording });
  const current = (base: number, page?: string) => {
    if (base > revision || base < forgotBefore) return false;
    if (base >= written) return true;
    return !!writer && !!page && writer.page === page && base >= writer.base;
  };
  const refusal = (base: number): DraftRefused | null => (recording ? "recording" : base !== revision ? "changed" : !text.trim() ? "empty" : null);
  return {
    peek: snap,
    note(words) {
      if (!words.trim()) return;
      text = boxText(text, words).slice(0, DRAFT_MAX);
      revision += 1;
      notes.push({ revision, words });
      if (notes.length > NOTES_KEPT) forgotBefore = (notes.shift()?.revision ?? 0) + 1;
      tell();
    },
    recording(on) {
      if (recording === on) return;
      recording = on;
      tell();
    },
    async get() {
      return snap();
    },
    async set(next, base, page) {
      if (!current(base, page)) return snap();
      for (const n of notes) if (n.revision > base) next = boxText(next, n.words);
      next = next.slice(0, DRAFT_MAX);
      // Nothing changed: the notes stay for the next write from this base.
      if (next === text) return snap();
      text = next;
      revision += 1;
      written = revision;
      writer = page ? { page, base } : null;
      notes = notes.filter((n) => n.revision > base);
      tell();
      return snap();
    },
    async discard(base) {
      const refused = refusal(base);
      if (refused) return { draft: snap(), refused };
      text = "";
      revision += 1;
      written = revision;
      writer = null;
      notes = [];
      tell();
      return { draft: snap(), refused: null };
    },
    async copy(base) {
      const refused = refusal(base);
      if (refused) return { draft: snap(), refused };
      if (!opts.write) throw new Error("no clipboard");
      await opts.write(text);
      return { draft: snap(), refused: null };
    },
    onChange(fn) {
      subs.add(fn);
      return () => {
        subs.delete(fn);
      };
    },
  };
}

/** What the operator's Copy or Discard came to. */
export type DraftOutcome = "done" | DraftRefused | "failed";

export interface DraftStore {
  get(): string;
  /** Whether a dictation is recording (Copy and Discard wait). */
  recording(): boolean;
  subscribe(fn: () => void): () => void;
  set(action: string | ((now: string) => string)): void;
  /**
   * The operator's Discard of `seen`, the words in front of them: written edits first, and
   * nothing is discarded when the draft is no longer exactly that (a note came in, another
   * window wrote) or a dictation records.
   */
  discard(seen: string): Promise<DraftOutcome>;
  /** The operator's Copy of `seen`, on the same terms. */
  copy(seen: string): Promise<DraftOutcome>;
  /** The page is going away: an edit not yet sent goes now, as this page's next write. */
  flush(): void;
  /** Resolves once nothing is on its way (tests). */
  settled(): Promise<void>;
  /** Stop listening to the backend. */
  close(): void;
}

function pageId(): string {
  const c = (globalThis as { crypto?: { randomUUID?: () => string } }).crypto;
  return c?.randomUUID?.() ?? `p-${Math.random().toString(36).slice(2, 14)}`;
}

/**
 * The window's copy of the draft. Edits show at once and are written one at a time, the
 * newest waiting while one is on its way; a change from elsewhere is read when nothing of this
 * window's is on its way, and otherwise arrives in the answer to it.
 */
export function createDraftStore(backend: DraftBackend, opts: { retryMs?: number; page?: string } = {}): DraftStore {
  const retryMs = opts.retryMs ?? 1_000;
  const page = opts.page ?? pageId();
  let text = "";
  let revision = 0;
  let recording = false;
  let loaded = false;
  let sending = false;
  let reading = false;
  let acting = false;
  let queued: string | null = null;
  // The newest revision heard of that this window hasn't read.
  let heard = 0;
  let retry: ReturnType<typeof setTimeout> | null = null;
  let closed = false;
  const subs = new Set<() => void>();
  const waiters: (() => void)[] = [];
  const notify = () => {
    for (const fn of subs) fn();
  };
  const show = (next: string) => {
    if (next === text) return;
    text = next;
    notify();
  };
  const hearRecording = (on: boolean | undefined) => {
    if (on === undefined || on === recording) return;
    recording = on;
    notify();
  };
  const busy = () => sending || reading || acting || retry != null || (loaded && queued != null);
  const maybeSettled = () => {
    if (busy()) return;
    for (const w of waiters.splice(0)) w();
  };
  const settled = () => (busy() ? new Promise<void>((r) => waiters.push(r)) : Promise.resolve());

  const pump = () => {
    if (closed || !loaded || sending || reading || acting || queued === null) return maybeSettled();
    const sent = queued;
    queued = null;
    sending = true;
    backend.set(sent, revision, page).then(
      (snap) => {
        sending = false;
        if (snap.revision >= revision) revision = snap.revision;
        hearRecording(snap.recording);
        if (queued === null) show(snap.text);
        else {
          const next = rebase(sent, snap.text, queued);
          queued = next;
          show(next ?? snap.text);
        }
        if (queued === null && heard > revision) read();
        else pump();
      },
      () => {
        // Kept here, and tried again; nothing of it is logged.
        sending = false;
        if (queued === null) queued = sent;
        if (!closed && retry == null)
          retry = setTimeout(() => {
            retry = null;
            pump();
          }, retryMs);
        maybeSettled();
      },
    );
  };

  const read = () => {
    if (closed || reading || sending || acting) return;
    reading = true;
    backend.get().then(
      (snap) => {
        reading = false;
        hearRecording(snap.recording);
        if (!loaded) {
          loaded = true;
          revision = snap.revision;
          // Typed before the draft arrived: after it.
          if (queued !== null) {
            queued = snap.text.trim() ? boxText(snap.text, queued) : queued;
            show(queued);
          } else show(snap.text);
        } else if (queued === null && snap.revision >= revision) {
          revision = snap.revision;
          show(snap.text);
        }
        // Changed again while this was read.
        if (queued === null && heard > revision) return read();
        // An edit made meanwhile goes now, from the revision it lands on.
        pump();
      },
      () => {
        reading = false;
        if (!closed && retry == null)
          retry = setTimeout(() => {
            retry = null;
            if (!loaded) read();
            else pump();
          }, retryMs);
        maybeSettled();
      },
    );
  };

  const act = async (kind: "discard" | "copy", seen: string): Promise<DraftOutcome> => {
    await settled();
    if (closed || !loaded || acting) return "failed";
    if (text !== seen) return "changed";
    if (recording) return "recording";
    if (!text.trim()) return "empty";
    acting = true;
    let outcome: DraftOutcome = "failed";
    try {
      const a = await backend[kind](revision);
      outcome = a.refused ?? "done";
      hearRecording(a.draft.recording);
      if (a.draft.revision >= revision) {
        heard = Math.max(heard, a.draft.revision);
        // Typed while it was on its way: that edit goes from the revision it lands on.
        if (queued === null) {
          revision = a.draft.revision;
          show(a.draft.text);
        }
      }
    } catch {
      outcome = "failed";
    }
    acting = false;
    if (queued === null && heard > revision) read();
    else pump();
    return outcome;
  };

  const off = backend.onChange((c) => {
    hearRecording(c.recording);
    if (c.revision <= revision) return;
    heard = Math.max(heard, c.revision);
    if (!sending && !acting && queued === null) read();
  });
  read();

  return {
    get: () => text,
    recording: () => recording,
    subscribe(fn) {
      subs.add(fn);
      return () => {
        subs.delete(fn);
      };
    },
    set(action) {
      const next = (typeof action === "function" ? action(text) : action).slice(0, DRAFT_MAX);
      if (next === text) return;
      text = next;
      queued = next;
      notify();
      pump();
    },
    discard: (seen) => act("discard", seen),
    copy: (seen) => act("copy", seen),
    flush() {
      if (closed || !loaded || queued === null) return;
      const sent = queued;
      queued = null;
      // Its answer may never come; the shell takes it as this page going on (`draft.rs`).
      backend.set(sent, revision, page).catch(() => {});
    },
    settled,
    close() {
      closed = true;
      off();
      if (retry) clearTimeout(retry);
      retry = null;
    },
  };
}

/** What the editor says of an operator's Copy or Discard. Never the words. */
export function outcomeSentence(kind: "copy" | "discard", o: DraftOutcome): string {
  switch (o) {
    case "done":
      return kind === "copy" ? "Copied" : "Discarded";
    case "changed":
      return kind === "copy" ? "The draft changed. Look it over, then copy again." : "The draft changed, so nothing was discarded. Look it over first.";
    case "recording":
      return "Wait for the dictation to finish.";
    case "empty":
      return kind === "copy" ? "Nothing to copy." : "Nothing to discard.";
    case "failed":
      return kind === "copy" ? "Couldn’t copy." : "Couldn’t discard.";
  }
}
