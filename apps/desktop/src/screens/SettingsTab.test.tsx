// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  clickEl,
  createMockClient,
  defaultDevices,
  defaultKeyView,
  defaultStyles,
  mountWithGhost,
  setInputValue,
} from "../testUtils";
import { SettingsTab } from "./SettingsTab";

describe("SettingsTab", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("updates clipboard mode, history retention, microphone picker, per-app styles, and triggers Run setup again", async () => {
    const { client, mocks } = createMockClient({
      keyView: defaultKeyView({ clipboard_mode: "on_fallback", history_retention: "days7" }),
      devices: defaultDevices(),
      styles: defaultStyles({ overrides: [{ app_id: "org.gnome.Terminal", bucket: "code" }] }),
    });
    const onRunSetup = vi.fn();

    const { container, unmount } = await mountWithGhost(
      <SettingsTab onRunSetup={onRunSetup} />,
      client,
    );

    // Clipboard policy segmented control -> "Always copy" ("always").
    const clipboardGroup = container.querySelector('[aria-label="Clipboard policy"]')!;
    const alwaysBtn = Array.from(clipboardGroup.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Always copy",
    )!;
    await clickEl(alwaysBtn);
    expect(mocks.setDictationKey).toHaveBeenCalledWith({ clipboard_mode: "always" });

    // Microphone device picker -> select Bluetooth headset.
    const micSelect = container.querySelector<HTMLSelectElement>(
      'select[aria-label="Microphone device"]',
    )!;
    await setInputValue(micSelect, "bluez_input.headset");
    expect(mocks.setAudioInput).toHaveBeenCalledWith("bluez_input.headset");

    // Per-app style override: add a new override and remove an existing one.
    const appInput = container.querySelector<HTMLInputElement>(
      'input[aria-label="Override app ID"]',
    )!;
    const bucketSelect = container.querySelector<HTMLSelectElement>(
      'select[aria-label="Override style bucket"]',
    )!;
    await setInputValue(appInput, "com.slack.Slack");
    await setInputValue(bucketSelect, "chat");
    const addOverrideBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Add override",
    )!;
    await act(async () => {
      addOverrideBtn.closest("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(mocks.setDictationStyles).toHaveBeenCalledWith(
      expect.objectContaining({
        overrides: [
          { app_id: "org.gnome.Terminal", bucket: "code" },
          { app_id: "com.slack.Slack", bucket: "chat" },
        ],
      }),
    );

    // History retention -> days30.
    const retentionSelect = container.querySelector<HTMLSelectElement>(
      'select[aria-label="Settings history retention"]',
    )!;
    await setInputValue(retentionSelect, "days30");
    expect(mocks.setDictationKey).toHaveBeenCalledWith({ history_retention: "days30" });

    // OpenRouter vault key write-only save.
    const keyInput = container.querySelector<HTMLInputElement>(
      'input[aria-label="OpenRouter API key"]',
    )!;
    await setInputValue(keyInput, "sk-or-v1-secret-test");
    const saveKeyBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Save key",
    )!;
    await act(async () => {
      saveKeyBtn.closest("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(mocks.setPassword).toHaveBeenCalledWith("OPENROUTER_API_KEY", "sk-or-v1-secret-test");
    expect(keyInput.value).toBe("");

    // Run setup again invokes callback.
    const runSetupBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Run setup again",
    )!;
    await clickEl(runSetupBtn);
    expect(onRunSetup).toHaveBeenCalledOnce();

    await unmount();
  });
});
