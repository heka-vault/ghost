/**
 * Owner: session. A dictation that doesn't float (the posture rule: this window has the
 * keyboard, or floating is off or can't show) is seen on Ghost's conversation, right above the
 * composer (ADR 0077 as amended 2026-11-25): “Listening” with the microphone's level, the words
 * so far as they are read, then Ghost's sentence for how it ended, for the same moment as the
 * floating view. Shown, never kept. It sat on Today's talk bar until Today was removed (ADR 0079).
 */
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
export function useDeskDictation(inSession: boolean): { title: string; words: string; sentence: string | null; tone: DictationTone } | null {
  const dict = useDictation();
  const floating = useFloating();
  const windowActive = useWindowActive();
  const posture = postureOf({ deskSession: false, dictation: dict.shown, floating: canFloat(floating.status), windowActive });
  if (!dict.shown || !dict.view || inSession || posture !== "desk") return null;
  return { title: dict.title, words: wordsShown(dict.view.text, 240), sentence: dict.sentence, tone: dict.tone };
}

/** The dictation's card: its state and level, the words so far, then Ghost's sentence for how it ended. */
export function DeskDictation({ dictation }: { dictation: NonNullable<ReturnType<typeof useDeskDictation>> }) {
  const { title, words, sentence, tone } = dictation;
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
