import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { GhostProvider } from "@ghost/ui";

// Exercise the provider's subscription without a webview, microphone or daemon.
const effect = vi.hoisted(() => vi.fn());
vi.mock("react", async (actual) => ({ ...(await actual<typeof import("react")>()), useEffect: effect }));

describe("loading a speech overlay", () => {
  it.each([true, false])("requests a transcript only for regular windows (liveTurnsOnly = %s)", async (liveTurnsOnly) => {
    vi.useFakeTimers();
    const subscribe = vi.fn().mockImplementation(() => vi.fn());
    const turns = vi.fn(async () => []);
    const client = { events: { subscribe }, status: async () => ({}), turns } as unknown as Parameters<typeof GhostProvider>[0]["client"];
    renderToStaticMarkup(createElement(GhostProvider, { client, liveTurnsOnly, children: null }));
    const stop = effect.mock.lastCall![0]();
    try {
      const snapshot = { session_id: "s1", phase: "speaking" };
      subscribe.mock.lastCall![0](snapshot);
      subscribe.mock.lastCall![1]();
      await vi.advanceTimersByTimeAsync(1500);
      expect(subscribe).toHaveBeenCalledTimes(2);
      subscribe.mock.lastCall![0](snapshot);
      expect(turns).toHaveBeenCalledTimes(liveTurnsOnly ? 0 : 2);
    } finally {
      stop();
      vi.useRealTimers();
    }
  });
});
