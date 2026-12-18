// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";

import {
  clickEl,
  createMockClient,
  defaultKeyView,
  defaultModels,
  mountWithGhost,
} from "../testUtils";
import { Companion, parseTabFromHash } from "./Companion";
import { ONBOARDING_DONE_KEY } from "./Onboarding";

describe("Companion shell", () => {
  afterEach(() => {
    localStorage.clear();
    window.location.hash = "";
    document.body.innerHTML = "";
  });

  it("maps hash routes including backwards-compatible #/dictation", () => {
    expect(parseTabFromHash("")).toBe("history");
    expect(parseTabFromHash("#/history")).toBe("history");
    expect(parseTabFromHash("#/words")).toBe("words");
    expect(parseTabFromHash("#/settings")).toBe("settings");
    expect(parseTabFromHash("#/dictation")).toBe("settings");
  });

  it("auto-shows Onboarding on first run when dictation key is off", async () => {
    const { client } = createMockClient({
      keyView: defaultKeyView({ on: false, state: "off" }),
      models: defaultModels({ ready: true }),
    });
    const { container, unmount } = await mountWithGhost(<Companion />, client);
    expect(container.textContent).toContain("Set up Ghost");
    await unmount();
  });

  it("renders 3-tab Companion when onboarding is done and toggles dictation", async () => {
    localStorage.setItem(ONBOARDING_DONE_KEY, "1");
    window.location.hash = "#/dictation";
    const { client, mocks } = createMockClient();

    const { container, unmount } = await mountWithGhost(<Companion />, client);

    // #/dictation maps to Settings tab.
    expect(container.textContent).toContain("Dictation & Delivery");

    // Quick Dictate button invokes client.toggleDictation().
    const dictateBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Dictate",
    )!;
    await clickEl(dictateBtn);
    expect(mocks.toggleDictation).toHaveBeenCalledOnce();

    // Switching tabs updates hash and renders tab content.
    const wordsTab = Array.from(container.querySelectorAll('[role="tab"]')).find((t) =>
      t.textContent?.includes("Words & Snippets"),
    )!;
    await clickEl(wordsTab);
    expect(window.location.hash).toBe("#/words");
    expect(container.textContent).toContain("Voice Snippets");

    await unmount();
  });
});
