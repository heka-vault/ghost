import { createDictationLive } from "@ghost/ui";
import { describe, expect, it } from "vitest";

import {
  dictationSentence,
  dictationTitle,
  isEnded,
  lingerMs,
  splitWords,
  toneOf,
  wordsShown,
} from "../src/app/dictation";
import { bubblePosition } from "../src/floating/bubble";

describe("dictation live helpers", () => {
  it("maps scenes to titles, tones, and linger durations", () => {
    expect(dictationTitle({ scene: "starting" })).toBe("Getting ready");
    expect(dictationTitle({ scene: "listening", into: "cursor" })).toBe("Dictating to app");
    expect(dictationTitle({ scene: "listening", into: "ghost" })).toBe("Taking a note");
    expect(dictationTitle({ scene: "writing" })).toBe("Writing it down");
    expect(dictationTitle({ scene: "typed" })).toBe("Typed");
    expect(dictationTitle({ scene: "draft" })).toBe("Draft ready");
    expect(dictationTitle({ scene: "clipboard" })).toBe("On your clipboard");

    expect(toneOf("listening")).toBe("listening");
    expect(toneOf("writing")).toBe("writing");
    expect(toneOf("typed")).toBe("done");

    expect(isEnded("listening")).toBe(false);
    expect(isEnded("typed")).toBe(true);
    expect(lingerMs("listening")).toBeNull();
    expect(lingerMs("typed")).toBe(1_000);
    expect(lingerMs("draft")).toBe(3_000);
  });

  it("shows sentences only when they add information beyond the title", () => {
    expect(dictationSentence({ scene: "listening", sentence: "ignored" })).toBeNull();
    expect(dictationSentence({ scene: "typed", sentence: "Typed." })).toBeNull();
    expect(dictationSentence({ scene: "clipboard", sentence: null })).toBe("Press Ctrl+V to paste it.");
    expect(dictationSentence({ scene: "stopped", sentence: "Stopped." })).toBeNull();
    expect(dictationSentence({ scene: "stopped", sentence: "Cancelled by Escape." })).toBe("Cancelled by Escape.");
  });

  it("splits incremental live words and trims long runs at word boundaries", () => {
    expect(splitWords("hello", "hello world")).toEqual({ older: "hello", newest: "world" });
    expect(splitWords("old", "something else")).toEqual({ older: "", newest: "something else" });
    const long = "word ".repeat(50).trim();
    const shown = wordsShown(long, 40);
    expect(shown.startsWith("…")).toBe(true);
    expect(shown.length).toBeLessThanOrEqual(41);
  });

  it("tracks live dictation store and clears words on stop or reset", () => {
    const store = createDictationLive();
    store.push({
      scene: "listening",
      level: 0.6,
      text: "hello there",
      sentence: null,
      key: true,
      seconds: 1.0,
      limit_secs: 600,
      app_id: null,
      style_bucket: null,
    });
    expect(store.get()?.text).toBe("hello there");
    expect(store.level().level).toBe(0.6);

    store.push({
      scene: "stopped",
      level: 0,
      text: null,
      sentence: "Cancelled.",
      key: true,
      seconds: 1.2,
      limit_secs: 600,
      app_id: null,
      style_bucket: null,
    });
    expect(store.get()?.text).toBeNull();
    store.reset();
    expect(store.get()).toBeNull();
  });

  it("anchors the floating dictation bubble inside the monitor bounds", () => {
    const pos = bubblePosition(1920, 1080, [400, 300]);
    expect(pos.above).toBe(false);
    expect(pos.right).toBe(false);
    expect(pos.style.width).toBe(416);

    const lowRight = bubblePosition(1920, 1080, [1850, 1000]);
    expect(lowRight.above).toBe(true);
    expect(lowRight.right).toBe(true);
  });
});
