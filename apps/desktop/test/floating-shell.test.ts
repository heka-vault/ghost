import { describe, expect, it, vi } from "vitest";

import { watchShell } from "../src/floating/watchShell";

const { listen, invoke } = vi.hoisted(() => ({ listen: vi.fn(), invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

describe("visibility while the surface is starting", () => {
  it("a share hidden during the initial read stays hidden", async () => {
    const unlisten = vi.fn();
    const receive = vi.fn();
    listen.mockResolvedValueOnce(unlisten);
    invoke.mockImplementationOnce(async () => {
      listen.mock.lastCall![1]({ payload: "hidden" });
      return "shown";
    });
    const close = watchShell("floating://shell", "floating_shell", receive);
    await vi.dynamicImportSettled();
    expect(receive.mock.calls).toEqual([["hidden"]]);
    close();
    expect(unlisten).toHaveBeenCalledOnce();
  });

  it("uses the initial value if quiet, then follows switches until closed", async () => {
    listen.mockResolvedValueOnce(vi.fn());
    invoke.mockResolvedValueOnce(false);
    const receive = vi.fn();
    const close = watchShell("ghost://floating", "floating_status", receive);
    await vi.dynamicImportSettled();
    const notify = listen.mock.lastCall![1];
    notify({ payload: true });
    close();
    notify({ payload: false });
    expect(receive.mock.calls).toEqual([[false], [true]]);
  });
});
