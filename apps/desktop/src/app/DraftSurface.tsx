import { useCallback, useEffect, useRef, useState } from "react";

import { inTauri } from "../transport";
import { Button } from "../ui/Button";
import { draftStore, useDraft, useDraftRecording } from "./draft";
import { outcomeSentence } from "./draftStore";
import "./draftSurface.css";

/** The window the tray's Edit draft opens (`src-tauri/src/draft.rs`, `index.html?surface=draft`). */
export const draftSurface = typeof window !== "undefined" && new URLSearchParams(window.location.search).get("surface") === "draft";

/** The tray's Discard draft… opened this page to ask (`&ask=discard`); taken once, so a reload doesn't ask again. */
function askedToDiscard(): boolean {
  if (typeof window === "undefined") return false;
  const url = new URL(window.location.href);
  if (url.searchParams.get("ask") !== "discard") return false;
  url.searchParams.delete("ask");
  window.history.replaceState(null, "", url);
  return true;
}

/**
 * The compact editor of the one unsent draft: the words, Copy and Discard on request, nothing
 * sent. Discard asks first with the words in view, and does nothing if the draft changed since
 * (a note came in as the operator decided). Both wait while a dictation records. Closing the
 * window keeps the draft; Quit loses it.
 */
export function DraftSurface() {
  const [text, setText] = useDraft();
  const recording = useDraftRecording();
  const [said, setSaid] = useState("");
  // The words the operator is deciding about, while Discard asks.
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const box = useRef<HTMLTextAreaElement | null>(null);
  const empty = !text.trim();
  const unusable = empty || recording || busy;

  const say = useCallback((sentence: string, ms = 2_500) => {
    setSaid(sentence);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setSaid(""), ms);
  }, []);

  const ask = useCallback(() => {
    const s = draftStore();
    void s.settled().then(() => {
      const now = s.get();
      if (!now.trim()) say(outcomeSentence("discard", "empty"));
      else if (s.recording()) say(outcomeSentence("discard", "recording"));
      else setAsking(now);
    });
  }, [say]);

  useEffect(() => {
    document.title = "Draft · Ghost";
    if (askedToDiscard()) ask();
    return () => {
      if (timer.current) clearTimeout(timer.current);
    };
  }, [ask]);

  // Brought forward by the tray again: to the words, and to the question if that was asked.
  useEffect(() => {
    if (!inTauri) return;
    let gone = false;
    const off = import("@tauri-apps/api/event").then(({ listen }) =>
      listen<string>("ghost://draft-open", (e) => {
        if (gone) return;
        box.current?.focus();
        if (e.payload === "discard") ask();
      }),
    );
    return () => {
      gone = true;
      void off.then((u) => u());
    };
  }, [ask]);

  // What the operator is deciding about changed under them: the question no longer stands.
  useEffect(() => {
    if (asking === null) return;
    if (text !== asking) {
      setAsking(null);
      say(outcomeSentence("discard", "changed"), 4_000);
    } else if (recording) {
      setAsking(null);
      say(outcomeSentence("discard", "recording"), 4_000);
    }
  }, [asking, text, recording, say]);

  const copy = () => {
    if (unusable) return;
    setBusy(true);
    void draftStore()
      .copy(text)
      .then((o) => {
        setBusy(false);
        say(outcomeSentence("copy", o));
      });
  };

  const discard = () => {
    if (asking === null) return;
    const seen = asking;
    setBusy(true);
    void draftStore()
      .discard(seen)
      .then((o) => {
        setBusy(false);
        setAsking(null);
        say(outcomeSentence("discard", o), o === "done" ? 2_500 : 4_000);
        if (o === "done") box.current?.focus();
      });
  };

  return (
    <main className="draft-surface">
      <header className="draft-surface__head">
        <h1 className="draft-surface__title">Draft</h1>
        <span className="draft-surface__note">{recording ? "Dictation recording…" : "Kept until you quit Ghost"}</span>
      </header>
      <textarea
        ref={box}
        className="draft-surface__text"
        aria-label="Draft"
        value={text}
        readOnly={asking !== null}
        onChange={(e) => setText(e.target.value)}
        placeholder="Nothing here yet. Say “Hey Ghost, write this down for me.”"
        autoFocus
        spellCheck
      />
      {asking !== null ? (
        <footer className="draft-surface__actions draft-surface__ask" role="alertdialog" aria-label="Discard this draft?">
          <span className="draft-surface__question">Discard this draft? It can’t be brought back.</span>
          <Button size="sm" onClick={() => setAsking(null)} disabled={busy} autoFocus>
            Keep
          </Button>
          <Button size="sm" variant="danger" onClick={discard} loading={busy}>
            Discard
          </Button>
        </footer>
      ) : (
        <footer className="draft-surface__actions">
          <span className="draft-surface__status" role="status">
            {said}
          </span>
          <Button size="sm" variant="danger-ghost" onClick={ask} disabled={unusable}>
            Discard…
          </Button>
          <Button size="sm" onClick={copy} disabled={unusable}>
            Copy
          </Button>
        </footer>
      )}
    </main>
  );
}
