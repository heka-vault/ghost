import { describe, expect, it } from "vitest";

import { ApiError, GhostClient, type GhostEvent, isEvent, type Status } from "../src/index";

function mockClient(handler: (url: string, init?: RequestInit) => Response) {
  return new GhostClient({
    baseUrl: "http://ghost.local",
    fetch: (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      return Promise.resolve(handler(url, init));
    },
    events: { subscribe: () => () => {} },
  });
}

describe("GhostClient", () => {
  it("fetches status and dictation state", async () => {
    const status: Status = {
      version: "2026.12.7",
      build: { kind: "dev", commit: null, dirty: false, launcher: null },
      phase: "passive",
      models_ready: true,
      uptime_secs: 4.2,
      not_listening: null,
      debug_audio: null,
    };
    const client = mockClient((url) => {
      if (url.endsWith("/status")) {
        return new Response(JSON.stringify(status), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({ detail: "not found" }), {
        status: 404,
        headers: { "content-type": "application/json" },
      });
    });

    await expect(client.status()).resolves.toEqual(status);
    await expect(client.devices()).rejects.toBeInstanceOf(ApiError);
  });

  it("narrows events with isEvent", () => {
    const ev: GhostEvent = {
      type: "dictation",
      dictation: {
        scene: "listening",
        level: 0.4,
        text: "hello",
        sentence: null,
        into: "cursor",
        key: true,
        seconds: 1.2,
        limit_secs: 600,
      },
    };
    expect(isEvent(ev)).toBe(true);
    expect(
      isEvent({
        version: "2026.12.7",
        build: { kind: "dev", dirty: false },
        phase: "passive",
        models_ready: false,
        uptime_secs: 0,
        not_listening: null,
        debug_audio: null,
      }),
    ).toBe(false);
  });
});
