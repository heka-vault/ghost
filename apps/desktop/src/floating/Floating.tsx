/**
 * The floating dictation bubble: a small click-through glass pill positioned beside the
 * active cursor/pointer while dictating, showing Ghost's mark, live audio bars, active
 * style bucket, live words (clamped to 3 lines), and end feedback, then clearing itself
 * when dictation finishes.
 */
import type { StyleBucket } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import {
  dictationSentence,
  dictationTitle,
  isEnded,
  splitWords,
  toneOf,
  useDictation,
  type DictationTone,
} from "../app/dictation";
import { Mascot } from "../ui/Mascot";
import { bubblePosition } from "./bubble";
import { setRegion, summon, useShellWord } from "./shell";

const TONE_COLOR: Record<DictationTone, string> = {
  listening: "#4dffb8",
  writing: "#a98bff",
  done: "#5fe3ff",
};

const BAR_WEIGHTS = [0.55, 0.85, 1.0, 0.78, 0.5];

export function styleBucketLabel(bucket: StyleBucket | null | undefined): string | null {
  switch (bucket) {
    case "code":
      return "Code";
    case "chat":
      return "Chat";
    case "writing":
      return "Writing";
    default:
      return null;
  }
}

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
  const checkRef = useRef(dict.check);
  checkRef.current = dict.check;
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

  // Sample microphone level smoothly while listening via requestAnimationFrame.
  useEffect(() => {
    if (!liveView || liveView.scene !== "listening") {
      setLevel(0);
      return;
    }
    let raf = 0;
    let smoothed = 0;
    const tick = () => {
      const target = dictationLive.level().level;
      smoothed += (target - smoothed) * (target > smoothed ? 0.5 : 0.22);
      setLevel(smoothed);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [liveView?.scene, dictationLive]);

  // Pump `dict.check(performance.now())` while an ended scene lingers so WebKit on an
  // unfocused overlay window never stalls dismissal when setTimeout is throttled.
  useEffect(() => {
    if (!liveView || !isEnded(liveView.scene)) return;
    let raf = 0;
    const pump = () => {
      checkRef.current(performance.now());
      raf = requestAnimationFrame(pump);
    };
    raf = requestAnimationFrame(pump);
    const interval = window.setInterval(() => {
      checkRef.current(performance.now());
    }, 100);
    return () => {
      cancelAnimationFrame(raf);
      window.clearInterval(interval);
    };
  }, [liveView?.scene, dict.startedAt]);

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
  const bucketLabel = styleBucketLabel(liveView.style_bucket);
  const mood = tone === "writing" ? "thinking" : tone === "done" ? "speaking" : "listening";
  const listening = liveView.scene === "listening";
  const mascotScale = listening ? 1 + Math.min(0.12, level * 0.14) : 1;

  return (
    <div className="fl-root">
      <div
        className={`fl-bubble fl-bubble--${tone}${pos.right ? " fl-bubble--right" : ""}${pos.above ? " fl-bubble--above" : ""}`}
        data-tone={tone}
        data-scene={liveView.scene}
        style={pos.style}
      >
        <div className="fl-bubble-head">
          <span
            className="fl-bubble-mascot"
            style={listening ? { transform: `scale(${mascotScale.toFixed(3)})` } : undefined}
          >
            <Mascot size={26} mood={mood} lit={TONE_COLOR[tone]} maxFps={24} />
          </span>
          <span className="fl-bubble-title">{title}</span>
          {bucketLabel && <span className="fl-bubble-bucket">{bucketLabel}</span>}
          {listening && (
            <span className="fl-bubble-bars" aria-hidden="true">
              {BAR_WEIGHTS.map((weight, idx) => {
                const clamped = Math.max(0.18, Math.min(1, 0.18 + level * weight * 0.92));
                return (
                  <span
                    key={idx}
                    className="fl-bubble-bar"
                    style={{ transform: `scaleY(${clamped.toFixed(3)})` }}
                  />
                );
              })}
            </span>
          )}
        </div>
        {(older || newest) && (
          <p className="fl-bubble-words">
            {older && <span className="fl-bubble-older">{older} </span>}
            {newest && <span className="fl-bubble-newest">{newest}</span>}
          </p>
        )}
        {(listening || sentence) && (
          <div className="fl-bubble-foot">
            {listening ? (
              <p className="fl-bubble-hint">
                <kbd className="fl-bubble-kbd">Esc</kbd> to cancel
              </p>
            ) : (
              sentence && <p className="fl-bubble-sentence">{sentence}</p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
