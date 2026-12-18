// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { createMockClient, makeLiveView, mountWithGhost } from "../testUtils";
import { FloatingRoom, styleBucketLabel } from "./Floating";

describe("FloatingRoom purified dictation bubble", () => {
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("maps style buckets to clean labels and omits default", () => {
    expect(styleBucketLabel("code")).toBe("Code");
    expect(styleBucketLabel("chat")).toBe("Chat");
    expect(styleBucketLabel("writing")).toBe("Writing");
    expect(styleBucketLabel("default")).toBeNull();
    expect(styleBucketLabel(null)).toBeNull();
  });

  it("shows listening tone, style bucket pill, Escape hint, and live words, then transitions through writing and hides after linger", async () => {
    vi.useFakeTimers();
    const { client, emit } = createMockClient();
    const { container, unmount } = await mountWithGhost(<FloatingRoom />, client);

    // Initially hidden when no dictation is active.
    expect(container.querySelector(".fl-bubble")).toBeNull();

    // Listening with code style bucket and partial words.
    await act(async () => {
      emit({
        type: "dictation",
        dictation: makeLiveView({
          scene: "listening",
          level: 0.72,
          text: "git commit",
          style_bucket: "code",
        }),
      });
    });

    const bubble = container.querySelector(".fl-bubble");
    expect(bubble).not.toBeNull();
    expect(bubble?.classList.contains("fl-bubble--listening")).toBe(true);
    expect(container.querySelector(".fl-bubble-bucket")?.textContent).toBe("Code");
    expect(container.querySelector(".fl-bubble-hint")?.textContent).toContain("Esc");
    expect(container.querySelector(".fl-bubble-hint")?.textContent).toContain("cancel");
    expect(container.querySelectorAll(".fl-bubble-bar").length).toBe(5);
    expect(container.querySelector(".fl-bubble-words")?.textContent).toContain("git commit");

    // Incremental words split into older (dimmed) and newest (bright).
    await act(async () => {
      emit({
        type: "dictation",
        dictation: makeLiveView({
          scene: "listening",
          text: "git commit minus m fix",
          style_bucket: "code",
        }),
      });
    });
    expect(container.querySelector(".fl-bubble-older")?.textContent).toContain("git commit");
    expect(container.querySelector(".fl-bubble-newest")?.textContent).toContain("minus m fix");

    // Writing phase switches to violet tone and drops the Escape hint.
    await act(async () => {
      emit({
        type: "dictation",
        dictation: makeLiveView({
          scene: "writing",
          text: "git commit -m fix",
          style_bucket: "default",
        }),
      });
    });
    expect(container.querySelector(".fl-bubble")?.classList.contains("fl-bubble--writing")).toBe(true);
    expect(container.querySelector(".fl-bubble-bucket")).toBeNull();
    expect(container.querySelector(".fl-bubble-hint")).toBeNull();

    // Done phase ("clipboard") switches to cyan tone and shows feedback sentence.
    await act(async () => {
      emit({
        type: "dictation",
        dictation: makeLiveView({
          scene: "clipboard",
          text: "git commit -m fix",
          sentence: "Protected field — copied to your clipboard.",
          style_bucket: "chat",
        }),
      });
    });
    expect(container.querySelector(".fl-bubble")?.classList.contains("fl-bubble--done")).toBe(true);
    expect(container.querySelector(".fl-bubble-bucket")?.textContent).toBe("Chat");
    expect(container.querySelector(".fl-bubble-sentence")?.textContent).toBe(
      "Protected field — copied to your clipboard.",
    );

    // After linger expires (3s for clipboard), the bubble dismisses itself cleanly.
    await act(async () => {
      vi.advanceTimersByTime(3_500);
    });
    expect(container.querySelector(".fl-bubble")).toBeNull();

    await unmount();
  });
});
