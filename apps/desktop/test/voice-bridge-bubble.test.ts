// @vitest-environment happy-dom
/**
 * The shared speech bubble end to end (ADR 0081): the real GhostClient, GhostProvider
 * (`liveTurnsOnly`) and FloatingRoom rendered by React DOM, fed synthetic /events frames,
 * HTTP answers and the shell's Tauri snapshots. Only Tauri, Wisp's drawing and the WebGL
 * field are stand-ins.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GhostClient, type DictationLiveView, type GhostEvent, type Status, type Transport, type Turn } from "@ghost/client-ts";

import { LINGER_MS } from "../src/floating/reply";

const tauri = vi.hoisted(() => {
  const listeners = new Map<string, Set<(e: { payload: unknown }) => void>>();
  return {
    listeners,
    invoke: vi.fn(),
    listen: vi.fn(async (event: string, cb: (e: { payload: unknown }) => void) => {
      const set = listeners.get(event) ?? new Set();
      listeners.set(event, set);
      set.add(cb);
      return () => set.delete(cb);
    }),
  };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));
vi.mock("../src/ui/Mascot", () => ({ Mascot: () => null }));
vi.mock("../src/floating/field", () => ({ createField: () => ({ ok: false, draw() {}, clear() {}, resize() {} }) }));

// `inTauri` is read when the transport module loads, so mark the window before importing the room;
// a command that reaches Tauri's internals rather than the mocked module lands on the same mock.
Object.assign(window, { __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown) => tauri.invoke(cmd, args) } });
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
// happy-dom lays nothing out: give every element a box so the share card's buttons count as hit rects.
Element.prototype.getBoundingClientRect = () => ({ x: 10, y: 20, width: 80, height: 32 }) as DOMRect;
Element.prototype.animate ??= (() => ({})) as unknown as Element["animate"];

const { act, createElement } = await import("react");
const { createRoot } = await import("react-dom/client");
const { GhostProvider } = await import("@ghost/ui");
const { FloatingRoom } = await import("../src/floating/Floating");

interface Shell {
  settings: { on: boolean; bubble: boolean; placement: "beside"; captions: "off" };
  main_active: boolean;
  capture: "yes" | "no";
  sharing: "none" | "hidden" | "shown" | "asking";
  first_meeting: boolean;
}

const status = (over: Partial<Status> = {}): Status => ({
  phase: "passive",
  session_id: null,
  models_ready: true,
  uptime_secs: 12.5,
  version: "2026.12.4",
  build: { kind: "dev", commit: null, dirty: false, launcher: null },
  api_version: "1",
  wake_mode: "transcript",
  apps: [],
  pending: null,
  conversation: null,
  session_origin: null,
  session_typed: false,
  ending: false,
  waiting: 0,
  not_listening: null,
  debug_audio: null,
  ...over,
});
const speaking = (sid: string): GhostEvent => ({ type: "status", status: status({ phase: "speaking", session_id: sid, session_origin: "desk" }) });
const passive: GhostEvent = { type: "status", status: status() };
const turn = (sid: string, text: string): GhostEvent => ({
  type: "turn",
  turn: { role: "assistant", via: "voice", at: "2026-12-14T21:00:01.000Z", session_id: sid, text } as Turn,
});
const saying = (sid: string, from: number, to: number): GhostEvent => ({ type: "saying", saying: { session_id: sid, reply: 0, from, to } });
const cut = (sid: string): GhostEvent => ({ type: "activity", activity: { kind: "cut", session_id: sid, at: "2026-12-14T21:00:02.000Z", names: [] } });
const dictation = (over: Partial<DictationLiveView>): GhostEvent => ({
  type: "dictation",
  dictation: { scene: "listening", key: false, level: 0.25, text: null, into: "ghost", seconds: 1, limit_secs: 600, sentence: null, ...over },
});

const settle = () =>
  act(async () => {
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(0);
  });
const advance = async (ms: number) => {
  await act(() => vi.advanceTimersByTimeAsync(ms));
  await settle();
};

let unmount: (() => void) | null = null;

async function mount(opts: { shell?: Partial<Shell>; httpStatus?: () => Promise<Status>; storedTurns?: Turn[]; initial?: Status } = {}) {
  const shell: Shell = {
    settings: { on: false, bubble: true, placement: "beside", captions: "off" },
    main_active: false,
    capture: "no",
    sharing: "none",
    first_meeting: false,
    ...opts.shell,
  };
  const summons: boolean[] = [];
  const regions: unknown[][] = [];
  tauri.invoke.mockImplementation(async (cmd: string, args?: { dictating?: boolean; rects?: unknown[] }) => {
    if (cmd === "floating_shell") return shell;
    if (cmd === "floating_region") regions.push(args?.rects ?? []);
    if (cmd === "floating_summon") {
      summons.push(Boolean(args?.dictating));
      return { anchor: [640, 420], choice: { monitor: 0, side: "right", why: "work", covered: false }, monitor: { name: "DP-1" }, workspace: 1, source: "caret" };
    }
    return null;
  });

  const paths: string[] = [];
  const json = (body: unknown) => new Response(JSON.stringify(body), { headers: { "content-type": "application/json" } });
  let onEvent: ((m: GhostEvent | Status) => void) | null = null;
  let onClose: (() => void) | undefined;
  let subscribes = 0;
  const transport: Transport = {
    baseUrl: "http://ghost",
    fetch: async (input) => {
      const path = new URL(String(input instanceof Request ? input.url : input), "http://ghost").pathname;
      paths.push(path);
      if (path === "/status") return json(opts.httpStatus ? await opts.httpStatus() : status());
      if (path === "/session/turns") return json(opts.storedTurns ?? []);
      if (path === "/questions") return json({ questions: [] });
      return new Response("{}", { status: 404 });
    },
    events: {
      subscribe(next, close) {
        subscribes += 1;
        onEvent = next;
        onClose = close;
        return () => {
          if (onEvent === next) onEvent = null;
        };
      },
    },
  };

  const container = document.body.appendChild(document.createElement("div"));
  const root = createRoot(container);
  await act(async () => {
    root.render(createElement(GhostProvider, {
      client: new GhostClient(transport),
      liveTurnsOnly: true,
      children: createElement(FloatingRoom),
    }));
  });
  unmount = () => {
    act(() => root.unmount());
    container.remove();
  };
  await settle();

  /** Frames go through JSON, as the /events socket delivers them; several at once land in one render. */
  const emit = async (...msgs: (GhostEvent | Status)[]) => {
    await act(async () => {
      for (const m of msgs) onEvent?.(JSON.parse(JSON.stringify(m)));
    });
    await settle();
  };
  if (opts.initial) await emit(opts.initial);

  const q = (sel: string) => container.querySelector<HTMLElement>(sel);
  return {
    emit,
    summons,
    regions,
    paths,
    get subscribes() {
      return subscribes;
    },
    disconnect: async () => {
      await act(async () => onClose?.());
      await settle();
    },
    pushShell: async (next: Partial<Shell>) => {
      Object.assign(shell, next);
      await act(async () => tauri.listeners.get("floating://shell")?.forEach((cb) => cb({ payload: { ...shell } })));
      await settle();
    },
    attr: (name: string) => q(".flt-root")?.getAttribute(name) ?? null,
    reply: () => q(".flt-bubble--reply"),
    replyText: () => q(".flt-bubble--reply p")?.textContent ?? null,
    dictationBubble: () => q(".flt-bubble:not(.flt-bubble--reply)"),
    announced: () => q(".flt-sr")?.textContent ?? "",
    lastRegion: () => regions.at(-1),
    q,
  };
}

describe("the speech bubble for a voice-* reply (large room off)", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-14T21:00:00.000Z"));
    tauri.listeners.clear();
    tauri.invoke.mockReset();
  });

  afterEach(() => {
    unmount?.();
    unmount = null;
    vi.useRealTimers();
  });

  it("grows with what is said, takes no clicks, announces once when done, lingers, then fades", async () => {
    const h = await mount({ initial: status() });
    expect(h.attr("data-shown")).toBe("0");
    expect(h.q(".flt-stage")).toBeNull();
    expect(h.q(".flt-line")).toBeNull();

    const sid = "voice-a1b2c3d4e5f6";
    const text = "Build passed on main. Ready to merge now.";
    await h.emit(speaking(sid), turn(sid, text));
    // A turn with nothing played yet: no empty bubble, nothing summoned.
    expect(h.reply()).toBeNull();
    expect(h.summons).toEqual([]);

    await h.emit(saying(sid, 0, 4), { type: "voice", level: 0.48 });
    expect(h.attr("data-reply")).toBe("1");
    expect(h.attr("data-shown")).toBe("0");
    expect(h.replyText()).toBe("Build passed on main.");
    expect(h.reply()?.dataset.done).toBeUndefined();
    expect(h.q(".flt-bubble--reply .flt-balloon__status")?.textContent).toBe("Ghost");
    expect(h.summons).toEqual([true]);
    expect(h.lastRegion()).toEqual([]);
    expect(h.announced()).toBe("");

    await advance(600);
    await h.emit(saying(sid, 4, 8));
    expect(h.replyText()).toBe(text);
    expect(h.summons).toHaveLength(1);

    await h.emit(passive);
    expect(h.reply()?.dataset.done).toBe("1");
    expect(h.replyText()).toBe(text);
    expect(h.announced()).toBe(text);

    await advance(LINGER_MS - 200);
    expect(h.reply()).not.toBeNull();
    await advance(400);
    expect(h.reply()).toBeNull();
    expect(h.attr("data-reply")).toBeNull();
    expect(h.announced()).toBe("");

    // A short reply whose only stamp lands in the same render as its turn still shows.
    const sid2 = "voice-ff0011223344";
    await h.emit(speaking(sid2), turn(sid2, "Next update."), saying(sid2, 0, 2));
    expect(h.replyText()).toBe("Next update.");
    expect(h.summons).toHaveLength(2);
  });

  it("gives way at once to a cut (alone or batched with passive), never shows an unplayed reply, and yields to dictation", async () => {
    const h = await mount({ initial: status() });

    // Playback never started (a TTS error, a cancel before speech): passive must not expand it.
    const unplayed = "voice-deadbeef0001";
    await h.emit(speaking(unplayed), turn(unplayed, "This never reached the speaker."));
    await h.emit(passive);
    expect(h.reply()).toBeNull();
    expect(h.summons).toEqual([]);

    // A cut that renders before passive.
    const a = "voice-111122223333";
    await h.emit(speaking(a), turn(a, "First line spoken. Unspoken second line."), saying(a, 0, 3));
    expect(h.replyText()).toBe("First line spoken.");
    await h.emit(cut(a));
    expect(h.reply()).toBeNull();
    await h.emit(passive);
    expect(h.reply()).toBeNull();

    // Ended::drop's cut and passive in one render.
    const b = "voice-777788889999";
    await h.emit(speaking(b), turn(b, "First line spoken. Unspoken second line."), saying(b, 0, 3));
    expect(h.reply()).not.toBeNull();
    await h.emit({ type: "voice", level: 0 }, cut(b), passive);
    expect(h.reply()).toBeNull();
    expect(h.announced()).toBe("");

    // Dictation clears a lingering reply and shows its own bubble, also click-through.
    const c = "voice-aaaa1111bbbb";
    await h.emit(speaking(c), turn(c, "Tests are green."), saying(c, 0, 3));
    await h.emit(passive);
    expect(h.reply()?.dataset.done).toBe("1");
    await h.emit(dictation({ scene: "starting" }), dictation({ text: "Ship it tomorrow" }));
    expect(h.reply()).toBeNull();
    expect(h.attr("data-scene")).toBe("dictation");
    expect(h.dictationBubble()?.textContent).toContain("Ship it tomorrow");
    expect(h.lastRegion()).toEqual([]);

    // A reply that starts during the draft's linger stays hidden and the draft stays shown.
    await h.emit(dictation({ scene: "draft", sentence: "Open Ghost to edit or copy your draft." }));
    await advance(150);
    const d = "voice-cccc2222dddd";
    await h.emit(speaking(d), turn(d, "Deferred reply from T3."), saying(d, 0, 4));
    expect(h.reply()).toBeNull();
    expect(h.attr("data-scene")).toBe("dictation");
    expect(h.dictationBubble()?.textContent).toContain("Draft ready");
  });

  it("never replays: no stored turns on mount or reconnect, a late GET /status is ignored, a reconnect starts fresh", async () => {
    const sid = "voice-eee000111222";
    let lateStatus!: (s: Status) => void;
    const h = await mount({
      initial: status({ phase: "speaking", session_id: sid, session_origin: "desk" }),
      httpStatus: () => new Promise((r) => (lateStatus = r)),
      storedTurns: [{ role: "assistant", via: "voice", at: "2026-12-14T20:59:58.000Z", session_id: sid, text: "Historical reply." } as Turn],
    });

    // A reply already under way at mount has no live turn: a stamp for it shows nothing.
    await h.emit(saying(sid, 0, 3));
    expect(h.reply()).toBeNull();

    await h.emit(passive);
    await act(async () => lateStatus(status({ phase: "speaking", session_id: sid, session_origin: "desk" })));
    await settle();
    expect(h.reply()).toBeNull();

    const sid2 = "voice-fff333444555";
    await h.emit(speaking(sid2), turn(sid2, "Live before disconnect."), saying(sid2, 0, 3));
    expect(h.replyText()).toBe("Live before disconnect.");

    await h.disconnect();
    expect(h.reply()).toBeNull();
    await advance(1500);
    expect(h.subscribes).toBe(2);

    // The reconnect's snapshot says the same reply is still speaking: it is not brought back.
    await h.emit(status({ phase: "speaking", session_id: sid2, session_origin: "desk" }), saying(sid2, 0, 3));
    expect(h.reply()).toBeNull();
    expect(h.paths).not.toContain("/session/turns");
  });

  it("follows the screen-sharing choice: shown with the mark, hidden at once for good, asking with a clickable card", async () => {
    const h = await mount({ shell: { capture: "yes", sharing: "shown" }, initial: status() });

    const sid = "voice-77770000cccc";
    await h.emit(speaking(sid), turn(sid, "Private detail from a T3 thread."), saying(sid, 0, 3));
    expect(h.replyText()).toBe("Private detail from");
    expect(h.reply()?.textContent).toContain("Screen or input access");
    expect(h.lastRegion()).toEqual([]);

    await h.pushShell({ sharing: "hidden" });
    expect(h.attr("data-scene")).toBe("hidden");
    expect(h.reply()).toBeNull();
    expect(h.attr("data-reply")).toBeNull();
    expect(h.announced()).toBe("");
    expect(h.lastRegion()).toEqual([]);

    // The share ends while the same reply goes on: what was hidden is not shown again.
    await h.pushShell({ capture: "no", sharing: "none" });
    await h.emit(saying(sid, 3, 5));
    expect(h.reply()).toBeNull();

    // A new reply, then a share whose policy is to ask: the reply goes, the card's two buttons take clicks.
    const sid2 = "voice-88880000bbbb";
    await h.emit(passive, speaking(sid2), turn(sid2, "Should stay hidden while asking."), saying(sid2, 0, 3));
    expect(h.reply()).not.toBeNull();
    await h.pushShell({ capture: "yes", sharing: "asking" });
    expect(h.reply()).toBeNull();
    expect(h.q(".flt-sharecard")).not.toBeNull();
    expect(h.lastRegion()).toHaveLength(2);
  });
});
