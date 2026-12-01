/**
 * Owner: session. A dictation that doesn't float (the posture rule: this window has the
 * keyboard, or floating is off or can't show) is seen on Ghost's conversation, right above the
 * composer (ADR 0077 as amended 2026-11-25): “Listening” with the microphone's level, the words
 * so far as they are read, then Ghost's sentence for how it ended, for the same moment as the
 * floating view. Shown, never kept. It sat on Today's talk bar until Today was removed (ADR 0079).
 *
 * A dictation into Ghost's message box (ADR 0077 as amended 2026-12-01) always fills the box
 * here (`boxText`), whether this window is in front or behind, for the person to edit after;
 * the card says only the state, and at the end that the text was copied. The floating view
 * shows the same dictation beside the work, by the posture rule as for any other.
 */
import type { DictationLiveView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { useEffect, useRef } from "react";

import { type DictationTone, useDictation, wordsShown } from "../../app/dictation";
import { canFloat, useFloating, useWindowActive } from "../../app/floating";
import { postureOf } from "../../app/posture";
import { cx } from "../../ui";

/**
 * A dictation this window shows: when there is one, no session, and the posture rule keeps it at
 * the desk. Null otherwise: the floating view shows it, or there is none.
 */
export function useDeskDictation(inSession: boolean): DeskDictationView | null {
  const dict = useDictation();
  const floating = useFloating();
  const windowActive = useWindowActive();
  const posture = postureOf({ deskSession: false, dictation: dict.shown, floating: canFloat(floating.status), windowActive });
  if (!dict.shown || !dict.view || inSession) return null;
  // Into Ghost's own window (2026-12-01): always here, the words in the message box itself.
  const inBox = dict.view.into === "ghost";
  if (!inBox && posture !== "desk") return null;
  return { title: dict.title, words: inBox ? "" : wordsShown(dict.view.text, 240), sentence: boxSentence(dict.view, dict.sentence), tone: dict.tone, inBox, scene: dict.view.scene, text: inBox ? (dict.view.text ?? null) : null };
}

export interface DeskDictationView {
  title: string;
  /** The words so far, for the card; empty when they go in the message box. */
  words: string;
  sentence: string | null;
  tone: DictationTone;
  /** The words go in the message box: the card says only the state. */
  inBox: boolean;
  scene: DictationLiveView["scene"];
  /** In the box: the words so far, then the text as it was copied; null when a view carries none. */
  text: string | null;
}

/** In the box, the end's sentence is what happened to the text: it is there, and copied. */
export function boxSentence(view: Pick<DictationLiveView, "into" | "scene">, sentence: string | null): string | null {
  if (view.into === "ghost" && view.scene === "clipboard") return "Copied. It’s in the box below to edit, and on your clipboard to paste.";
  return sentence;
}

/**
 * The message box's text while a dictation fills it: what was there before (`base`), then the
 * words. A space joins them unless the base ends with one or is empty.
 */
export function boxText(base: string, words: string): string {
  if (!base.trim()) return words;
  return /\s$/.test(base) ? base + words : `${base} ${words}`;
}

/**
 * What a new dictation starts from: nothing when the box still holds the last dictation
 * untouched (it was copied, and is done with), else what the person wrote or changed there.
 */
export function boxBase(current: string, lastDictated: string | null): string {
  return lastDictated != null && current === lastDictated ? "" : current;
}

/** The dictation's card: its state and level, the words so far, then Ghost's sentence for how it ended. */
export function DeskDictation({ dictation }: { dictation: NonNullable<ReturnType<typeof useDeskDictation>> }) {
  const { title, words, sentence, tone, inBox } = dictation;
  if (inBox)
    return (
      <article className={cx("desk-dictation is-in-box", `is-${tone}`)} aria-label="Dictation">
        <p className="desk-dictation__state" role="status">
          {title}
          {tone === "listening" && <DictationLevel />}
          {sentence && <span className="desk-dictation__said">{sentence}</span>}
        </p>
      </article>
    );
  return (
    <article className={cx("desk-dictation", `is-${tone}`)} aria-label="What you’re dictating">
      <p className="desk-dictation__state" role="status">
        {title}
        {tone === "listening" && <DictationLevel />}
      </p>
      {words ? (
        <p className="desk-dictation__words" data-user-content>
          {words}
        </p>
      ) : (
        <p className="desk-dictation__words is-empty">{tone === "listening" ? "Speak, and your words appear here." : "No words."}</p>
      )}
      {sentence && <p className="desk-dictation__said">{sentence}</p>}
    </article>
  );
}

/** The microphone's level while a dictation listens: a short bar, moved from its own events, never React state. */
function DictationLevel() {
  const { dictation } = useGhost();
  const bar = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const set = (level: number) => bar.current?.style.setProperty("--dictation-level", level.toFixed(3));
    set(dictation.level().level);
    return dictation.subscribeLevel(set);
  }, [dictation]);
  return (
    <span className="desk-dictation__level" aria-hidden>
      <span ref={bar} />
    </span>
  );
}
