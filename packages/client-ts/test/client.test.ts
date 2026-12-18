import { describe, expect, it } from "vitest";

import { ApiError, GhostClient, type GhostEvent, isEvent, type Status } from "../src/index";

function mockClient(handler: (url: string, init?: RequestInit, method?: string) => Response) {
  return new GhostClient({
    baseUrl: "http://ghost.local",
    fetch: (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = input instanceof Request ? input.method : (init?.method ?? "GET");
      return Promise.resolve(handler(url, init, method));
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
        app_id: "code.desktop",
        style_bucket: "code",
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

  it("calls history, snippets, styles, and audio input routes", async () => {
    const calls: string[] = [];
    const client = mockClient((url, _init, method) => {
      calls.push(`${method ?? "GET"} ${url}`);
      if (url.includes("/dictation/history")) {
        return new Response(JSON.stringify({ retention: "days7", entries: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/dictation/snippets")) {
        return new Response(JSON.stringify({ snippets: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/dictation/styles")) {
        return new Response(
          JSON.stringify({ enabled: true, code_level: 15, chat_level: 45, writing_level: 75, overrides: [] }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/audio/")) {
        return new Response(
          JSON.stringify({ inputs: [], outputs: [], current_input: "mic1", current_output: null }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });

    await client.dictationHistory({ q: "deploy", limit: 10 });
    await client.dictationSnippets();
    await client.dictationStyles();
    await client.audioDevices();
    await client.setAudioInput("mic1");
    expect(calls).toEqual([
      "GET http://ghost.local/dictation/history?q=deploy&limit=10",
      "GET http://ghost.local/dictation/snippets",
      "GET http://ghost.local/dictation/styles",
      "GET http://ghost.local/audio/devices",
      "PUT http://ghost.local/audio/input",
    ]);
  });
});
