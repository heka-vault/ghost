/**
 * The floating dictation bubble: a small click-through balloon positioned beside the
 * active cursor/pointer while dictating, showing Ghost's mark, mic level, live words,
 * and end sentence, then clearing itself when dictation finishes.
 */
import { useGhost } from "@ghost/ui";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import {
  dictationSentence,
  dictationTitle,
  splitWords,
  toneOf,
  useDictation,
} from "../app/dictation";
import { Mascot } from "../ui/Mascot";
import { bubblePosition } from "./bubble";
import { setRegion, summon, useShellWord } from "./shell";

function useViewport(): { w: number; h: number } {
  const [v, setV] = useState({ w: window.innerWidth, h: window.innerHeight });
  useEffect(() => {
    const on = () => setV({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  return v;
}

export function FloatingRoom() {
  const { dictation: dictationLive } = useGhost();
  const shell = useShellWord();
  const view = useViewport();
  const dict = useDictation();
  const liveView = dict.view;
  const prevText = useRef<string | null>(null);
  const [level, setLevel] = useState(0);
  const [anchor, setAnchor] = useState<[number, number] | null>(null);

  // Position once per dictation beside the active caret or pointer.
  useEffect(() => {
    if (!liveView) {
      setAnchor(null);
      return;
    }
    let alive = true;
    void summon(true).then((res) => {
      if (alive) setAnchor(res.anchor);
    });
    return () => {
      alive = false;
    };
  }, [dict.startedAt, Boolean(liveView)]);

  // Sample microphone level smoothly while listening.
  useEffect(() => {
    if (!liveView || liveView.scene !== "listening") {
      setLevel(0);
      return;
    }
    let raf = 0;
    const tick = () => {
      setLevel(dictationLive.level().level);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [liveView?.scene, dictationLive]);

  // Always click-through (empty input region).
  useLayoutEffect(() => {
    setRegion([]);
  }, [liveView?.scene, view.w, view.h]);

  const hiddenByShare = shell.sharing === "hidden" || shell.sharing === "asking";
  const showBubble = Boolean(liveView && shell.bubble && !hiddenByShare);

  const text = liveView?.text ?? null;
  const { older, newest } = splitWords(prevText.current, text);
  useEffect(() => {
    prevText.current = liveView ? text : null;
  }, [liveView, text]);

  if (!showBubble || !liveView) {
    return <div className="fl-root" />;
  }

  const pos = bubblePosition(view.w, view.h, anchor);
  const tone = toneOf(liveView.scene);
  const title = dictationTitle(liveView);
  const sentence = dictationSentence(liveView);
  const mood = tone === "writing" ? "thinking" : tone === "done" ? "speaking" : "listening";

  return (
    <div className="fl-root">
      <div
        className={`fl-bubble fl-bubble--${tone}${pos.right ? " fl-bubble--right" : ""}${pos.above ? " fl-bubble--above" : ""}`}
        style={pos.style}
      >
        <div className="fl-bubble-head">
          <Mascot size={28} mood={mood} />
          <span className="fl-bubble-title">{title}</span>
          {liveView.scene === "listening" && (
            <span
              className="fl-bubble-meter"
              style={{ transform: `scaleX(${Math.max(0.08, Math.min(1, level))})` }}
            />
          )}
        </div>
        {(older || newest) && (
          <p className="fl-bubble-words">
            {older && <span className="fl-bubble-older">{older} </span>}
            {newest && <span className="fl-bubble-newest">{newest}</span>}
          </p>
        )}
        {sentence && <p className="fl-bubble-sentence">{sentence}</p>}
      </div>
    </div>
  );
}
