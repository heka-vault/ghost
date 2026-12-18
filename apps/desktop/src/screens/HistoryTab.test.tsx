// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  clickEl,
  createMockClient,
  makeHistoryEntry,
  mountWithGhost,
  setInputValue,
} from "../testUtils";
import { HistoryTab } from "./HistoryTab";

describe("HistoryTab", () => {
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("renders entries, searches with debounce, copies, re-tidies in place, deletes, and clears all", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    const e1 = makeHistoryEntry({
      id: "h1",
      text: "Deploy the Friday release",
      app_id: "code",
      style_bucket: "code",
      delivered_via: "input_method",
      tidy_level: 15,
    });
    const e2 = makeHistoryEntry({
      id: "h2",
      text: "Hey Alex, running five minutes late",
      app_id: "slack",
      style_bucket: "chat",
      delivered_via: "clipboard",
      tidy_level: 45,
    });

    const { client, mocks } = createMockClient({
      history: { entries: [e1, e2], retention: "days7" },
    });

    const { container, unmount } = await mountWithGhost(<HistoryTab />, client);

    expect(container.textContent).toContain("Text only — audio is never saved");
    expect(container.textContent).toContain("Deploy the Friday release");
    expect(container.textContent).toContain("Native");
    expect(container.textContent).toContain("Clipboard");

    // Copy action uses clipboard fallback outside Tauri and shows toast.
    const copyBtns = Array.from(container.querySelectorAll("button")).filter(
      (b) => b.textContent?.trim() === "Copy",
    );
    await clickEl(copyBtns[0]);
    expect(writeText).toHaveBeenCalledWith("Deploy the Friday release");
    expect(container.textContent).toContain("Copied to clipboard");

    // Re-tidy inline level selector updates entry in place.
    const retidyGroup = container.querySelector('[aria-label="Re-tidy h1"]')!;
    const polishedBtn = Array.from(retidyGroup.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Polished",
    )!;
    await clickEl(polishedBtn);
    expect(mocks.retidyDictationHistory).toHaveBeenCalledWith("h1", 75);
    expect(container.textContent).toContain("[L75] Deploy the Friday release");

    // Debounced search queries the daemon.
    vi.useFakeTimers();
    const searchInput = container.querySelector<HTMLInputElement>('input[type="search"]')!;
    await setInputValue(searchInput, "Alex");
    await act(async () => {
      vi.advanceTimersByTime(250);
    });
    expect(mocks.dictationHistory).toHaveBeenCalledWith({ q: "Alex" });
    expect(container.textContent).toContain("Hey Alex, running five minutes late");
    expect(container.textContent).not.toContain("Deploy the Friday release");

    // Clear search and restore full feed.
    await setInputValue(searchInput, "");
    await act(async () => {
      vi.advanceTimersByTime(250);
    });
    vi.useRealTimers();

    // Delete single entry.
    const deleteH2 = container.querySelector<HTMLButtonElement>('button[aria-label="Delete entry h2"]')!;
    await clickEl(deleteH2);
    expect(mocks.deleteDictationHistoryEntry).toHaveBeenCalledWith("h2");
    expect(container.textContent).not.toContain("Hey Alex");

    // Clear all with confirmation dialog.
    const clearAllBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Clear all",
    )!;
    await clickEl(clearAllBtn);
    const dialog = container.querySelector("dialog")!;
    const confirmBtn = Array.from(dialog.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Clear all",
    )!;
    await clickEl(confirmBtn);
    expect(mocks.clearDictationHistory).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("No dictations yet");

    await unmount();
  });
});
