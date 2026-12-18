// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  clickEl,
  createMockClient,
  defaultKeyView,
  defaultModels,
  makeLiveView,
  mountWithGhost,
  setInputValue,
} from "../testUtils";
import { ONBOARDING_DONE_KEY, Onboarding } from "./Onboarding";

describe("Onboarding 3-step interactive sandbox", () => {
  afterEach(() => {
    localStorage.clear();
    document.body.innerHTML = "";
  });

  it("auto-starts model fetch in Step 1, displays progress, and allows continuing while downloading", async () => {
    const models = defaultModels({
      ready: false,
      missing: [{ name: "encoder.int8.onnx", model: "Parakeet", bytes: 100_000_000 }],
      missing_bytes: 100_000_000,
      fetch: { state: "idle", file: null, done_bytes: 0, total_bytes: 0, error: null },
    });
    const { client, mocks } = createMockClient({ models });
    const onComplete = vi.fn();

    const { container, unmount } = await mountWithGhost(
      <Onboarding onComplete={onComplete} />,
      client,
    );

    expect(mocks.fetchSpeechModels).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("encoder.int8.onnx");
    expect(container.textContent).toContain("50%");

    // Continue works even while download is still in progress.
    const continueBtn = Array.from(container.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Continue"),
    );
    expect(continueBtn).toBeDefined();
    await clickEl(continueBtn!);
    expect(container.textContent).toContain("Step 2 — Shortcut, Typing & Native GNOME Commit");

    await unmount();
  });

  it("triggers GNOME permission endpoints in Step 2", async () => {
    const { client, mocks } = createMockClient({
      keyView: defaultKeyView({ on: false, key: null, state: "off", typing: "unknown", escape: "unknown" }),
    });
    const { container, unmount } = await mountWithGhost(
      <Onboarding initialStep={2} onComplete={vi.fn()} />,
      client,
    );

    const findBtn = (label: string) =>
      Array.from(container.querySelectorAll("button")).find((b) => b.textContent?.includes(label));

    await clickEl(findBtn("Enable Dictation Key")!);
    expect(mocks.setDictationKey).toHaveBeenCalledWith({ on: true });

    await clickEl(findBtn("Allow Auto-Typing")!);
    expect(mocks.allowDictationTyping).toHaveBeenCalledOnce();

    await clickEl(findBtn("Allow Escape to Cancel")!);
    expect(mocks.allowDictationEscape).toHaveBeenCalledOnce();

    expect(container.textContent).toContain("apps/desktop/gnome-shell/install.sh");

    await unmount();
  });

  it("checks both sandbox micro-prompts live and persists onboarding completion", async () => {
    const { client, emit } = createMockClient();
    const onComplete = vi.fn();

    const { container, unmount } = await mountWithGhost(
      <Onboarding initialStep={3} onComplete={onComplete} />,
      client,
    );

    const dictateRow = container.querySelector('[data-check="dictate"]');
    const escapeRow = container.querySelector('[data-check="escape"]');
    expect(dictateRow?.classList.contains("is-done")).toBe(false);
    expect(escapeRow?.classList.contains("is-done")).toBe(false);

    // Typing/dictating text into sandbox checks micro-prompt 1.
    const textarea = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="Live dictation sandbox"]')!;
    await setInputValue(textarea, "Send Alex the roadmap Friday at 2pm.");
    expect(container.querySelector('[data-check="dictate"]')?.classList.contains("is-done")).toBe(true);

    // Receiving a stopped dictation event checks micro-prompt 2.
    await act(async () => {
      emit({
        type: "dictation",
        dictation: makeLiveView({ scene: "stopped", sentence: "Cancelled by Escape." }),
      });
    });
    expect(container.querySelector('[data-check="escape"]')?.classList.contains("is-done")).toBe(true);

    // Clicking "Start using Ghost" persists ghost.onboarding.done = "1" and calls onComplete.
    const finishBtn = Array.from(container.querySelectorAll("button")).find((b) =>
      b.textContent?.includes("Start using Ghost"),
    )!;
    await clickEl(finishBtn);
    expect(localStorage.getItem(ONBOARDING_DONE_KEY)).toBe("1");
    expect(onComplete).toHaveBeenCalledOnce();

    await unmount();
  });
});
