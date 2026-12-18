// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";

import {
  clickEl,
  createMockClient,
  defaultKeyView,
  mountWithGhost,
  setInputValue,
} from "../testUtils";
import { WordsSnippetsTab } from "./WordsSnippetsTab";

describe("WordsSnippetsTab", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("supports snippet CRUD, live deterministic expansion preview, and personal dictionary add/remove", async () => {
    const { client, mocks } = createMockClient({
      snippets: {
        snippets: [
          { id: "s1", trigger: "my email", expansion: "alex@example.com", enabled: true },
        ],
      },
      keyView: defaultKeyView({
        dictionary: [{ term: "Parakeet", sounds_like: ["para keet"] }],
      }),
    });

    const { container, unmount } = await mountWithGhost(<WordsSnippetsTab />, client);

    expect(container.textContent).toContain("my email");
    expect(container.textContent).toContain("alex@example.com");
    expect(container.textContent).toContain("Parakeet");

    // Add a multi-line snippet.
    const triggerInput = container.querySelector<HTMLInputElement>(
      'input[placeholder="e.g. my calendar link, sign off"]',
    )!;
    const expansionArea = container.querySelector<HTMLTextAreaElement>(
      'textarea[placeholder*="Best regards"]',
    )!;
    await setInputValue(triggerInput, "sign off");
    await setInputValue(expansionArea, "Best regards,\nAlex");

    const addSnippetBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Add snippet",
    )!;
    await act(async () => {
      addSnippetBtn.closest("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(mocks.setDictationSnippets).toHaveBeenLastCalledWith([
      { id: "s1", trigger: "my email", expansion: "alex@example.com", enabled: true },
      { trigger: "sign off", expansion: "Best regards,\nAlex", enabled: true },
    ]);

    // Live snippet expansion preview matches triggers case-insensitively on word boundaries.
    const previewInput = container.querySelector<HTMLInputElement>(
      'input[aria-label="Test snippet expansion"]',
    )!;
    await setInputValue(previewInput, "Write MY EMAIL then sign off");
    const output = container.querySelector('[data-testid="snippet-preview-output"]');
    expect(output?.textContent).toBe("Write alex@example.com then Best regards,\nAlex");

    // Toggle first snippet off.
    const toggleS1 = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Enable snippet my email"]',
    )!;
    await clickEl(toggleS1);
    expect(mocks.setDictationSnippets).toHaveBeenLastCalledWith([
      { id: "s1", trigger: "my email", expansion: "alex@example.com", enabled: false },
      { trigger: "sign off", expansion: "Best regards,\nAlex", enabled: true },
    ]);

    // Delete first snippet.
    const delS1 = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Delete snippet my email"]',
    )!;
    await clickEl(delS1);
    expect(mocks.setDictationSnippets).toHaveBeenLastCalledWith([
      { trigger: "sign off", expansion: "Best regards,\nAlex", enabled: true },
    ]);

    // Personal dictionary: add a new term and remove an existing term.
    const termInput = container.querySelector<HTMLInputElement>(
      'input[placeholder="e.g. Parakeet, Ghostd, Kubernetes"]',
    )!;
    const aliasInput = container.querySelector<HTMLInputElement>(
      'input[placeholder="e.g. para keet, ghost dee"]',
    )!;
    await setInputValue(termInput, "Ghostd");
    await setInputValue(aliasInput, "ghost dee, ghosted");

    const addWordBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "Add word",
    )!;
    await act(async () => {
      addWordBtn.closest("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(mocks.setDictationKey).toHaveBeenLastCalledWith({
      dictionary: [
        { term: "Parakeet", sounds_like: ["para keet"] },
        { term: "Ghostd", sounds_like: ["ghost dee", "ghosted"] },
      ],
    });

    const removeParakeet = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Remove Parakeet"]',
    )!;
    await clickEl(removeParakeet);
    expect(mocks.setDictationKey).toHaveBeenLastCalledWith({
      dictionary: [{ term: "Ghostd", sounds_like: ["ghost dee", "ghosted"] }],
    });

    await unmount();
  });
});
