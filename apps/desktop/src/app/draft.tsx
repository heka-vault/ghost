import type { DictationLiveView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { type ReactNode, useEffect, useSyncExternalStore } from "react";

import { inTauri } from "../transport";
import { type DraftAct, type DraftBackend, type DraftChange, type DraftSnapshot, type DraftStore, boxText, createDraftStore, finishedNote, memoryDraft } from "./draftStore";

export { boxText, finishedNote } from "./draftStore";

/**
 * The unsent draft belongs to the tray (`src-tauri/src/draft.rs`), not to this window: it is
 * kept while the window is hidden or reloads and lost on Quit, never stored on disk. Inside
 * Tauri the shell adds each finished note itself; in a browser (design mode) the page's
 * dictation events stand in, through `memoryDraft`. A preview is never part of the draft.
 */
export function withDictation(base: string, v: DictationLiveView | null): string {
  const words = finishedNote(v);
  return words ? boxText(base, words) : base;
}

/** Whether the tray's process holds the draft (Tauri, not design mode). */
export const draftInShell = inTauri && (typeof window === "undefined" || !new URLSearchParams(window.location.search).get("mock"));

function shellBackend(): DraftBackend {
  const core = import("@tauri-apps/api/core");
  return {
    get: () => core.then(({ invoke }) => invoke<DraftSnapshot>("draft_get")),
    set: (text, base, page) => core.then(({ invoke }) => invoke<DraftSnapshot>("draft_set", { text, base, page: page ?? null })),
    discard: (base) => core.then(({ invoke }) => invoke<DraftAct>("draft_discard", { base })),
    // The shell copies, on this click only (docs/design/ghost-voice-refactor.md, D8).
    copy: (base) => core.then(({ invoke }) => invoke<DraftAct>("draft_copy", { base })),
    onChange(fn) {
      let gone = false;
      const off = import("@tauri-apps/api/event").then(({ listen }) => listen<DraftChange>("ghost://draft", (e) => !gone && fn(e.payload)));
      return () => {
        gone = true;
        void off.then((u) => u());
      };
    },
  };
}

let memory: ReturnType<typeof memoryDraft> | null = null;
let store: DraftStore | null = null;
/** The notes already added in the browser: each view once, however often it is announced. */
const added = new WeakSet<object>();

/** This page's one copy of the draft. */
export function draftStore(): DraftStore {
  if (!store) {
    if (draftInShell) {
      const s = createDraftStore(shellBackend());
      store = s;
      // A reload or a closing page: an edit not yet sent still goes.
      if (typeof window !== "undefined") window.addEventListener("pagehide", () => s.flush());
    } else {
      memory = memoryDraft({ write: (text) => navigator.clipboard?.writeText(text) ?? Promise.reject(new Error("no clipboard")) });
      store = createDraftStore(memory);
    }
  }
  return store;
}

/** Design mode only: the page's dictation recording, as the shell would say it. */
export function recordingFromPage(on: boolean) {
  if (draftInShell) return;
  draftStore();
  memory?.recording(on);
}

/** Browser only: a dictation's finished note, added once. Inside Tauri the shell does it. */
export function noteFromPage(v: DictationLiveView | null) {
  if (draftInShell || !v || added.has(v)) return;
  const words = finishedNote(v);
  if (!words) return;
  added.add(v);
  draftStore();
  memory?.note(words);
}

export function DraftProvider({ children }: { children: ReactNode }) {
  const { dictation } = useGhost();
  useEffect(() => {
    if (draftInShell) return;
    return dictation.subscribe(() => {
      const v = dictation.get();
      noteFromPage(v);
      recordingFromPage(v?.scene === "starting" || v?.scene === "listening" || v?.scene === "writing");
    });
  }, [dictation]);
  return <>{children}</>;
}

/** Whether a dictation is recording, so Copy and Discard wait. Needs no provider. */
export function useDraftRecording(): boolean {
  const s = draftStore();
  return useSyncExternalStore(s.subscribe, s.recording, s.recording);
}

/** The draft and its setter, as `useState` gives them. Needs no provider. */
export function useDraft(): [string, DraftStore["set"]] {
  const s = draftStore();
  const text = useSyncExternalStore(s.subscribe, s.get, s.get);
  return [text, s.set];
}
