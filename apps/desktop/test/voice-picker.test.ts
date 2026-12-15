import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { PlayingBars, voiceTitle } from "../src/screens/settings/VoicePicker";
import { ENGLISH, groupVoices, parseVoice, voiceKind } from "../src/screens/settings/voices";

describe("settings voice picker helpers", () => {
  it("parses daemon labels and falls back to voice ids", () => {
    expect(parseVoice({ id: "af_heart", label: "American female: Heart" })).toEqual({
      id: "af_heart",
      accent: "American",
      sex: "female",
      name: "Heart",
    });
    expect(parseVoice("bm_george")).toEqual({
      id: "bm_george",
      accent: "British",
      sex: "male",
      name: "George",
    });
    expect(parseVoice("custom")).toEqual({
      id: "custom",
      accent: "Other",
      sex: "other",
      name: "Custom",
    });
  });

  it("formats voice kinds and disambiguates duplicate names across accents", () => {
    const voices = [
      parseVoice({ id: "ef_dora", label: "Spanish female: Dora" }),
      parseVoice({ id: "pf_dora", label: "Portuguese female: Dora" }),
      parseVoice({ id: "af_heart", label: "American female: Heart" }),
      parseVoice("custom"),
    ];
    expect(voiceKind(voices[0])).toBe("Spanish female");
    expect(voiceKind(voices[3])).toBe("Other");
    expect(voiceTitle(voices[0], voices)).toBe("Dora, Spanish");
    expect(voiceTitle(voices[1], voices)).toBe("Dora, Portuguese");
    expect(voiceTitle(voices[2], voices)).toBe("Heart");
  });

  it("groups voices in accent order and sorts names within each sex", () => {
    const grouped = groupVoices([
      parseVoice("ef_dora"),
      parseVoice("af_sky"),
      parseVoice("af_bella"),
      parseVoice("bm_george"),
    ]);
    expect(grouped.map((g) => g.accent)).toEqual(["American", "British", "Spanish"]);
    expect(grouped[0].female.map((v) => v.name)).toEqual(["Bella", "Sky"]);
    expect(ENGLISH.has("American")).toBe(true);
    expect(ENGLISH.has("British")).toBe(true);
    expect(ENGLISH.has("Spanish")).toBe(false);
  });

  it("renders three bars for the playing indicator", () => {
    const html = renderToStaticMarkup(createElement(PlayingBars));
    expect(html).toContain('class="conv-bars"');
    expect(html.match(/<span><\/span>/g)).toHaveLength(3);
  });
});
