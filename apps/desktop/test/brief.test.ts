import type { ScheduleRunInfo } from "@ghost/client-ts";
import { AGENT_SHAPES, lookOf, parseLook } from "@ghost/ui";
import { describe, expect, it } from "vitest";

import { MockReach } from "../src/design/mock/reach";

const run = (over: Partial<ScheduleRunInfo>): ScheduleRunInfo => ({ id: "r1", source: "schedule", agent: "ledger", name: "vendor inbox", status: "running", scheduled_for: "2026-11-12T15:00:00Z", started_at: "2026-11-12T15:00:00Z", finished_at: null, retries: 0, model_calls: 1, tool_calls: 2, answer: null, ...over });

describe("the mock's reach", () => {
  it("totals the same way the daemon does", () => {
    const m = new MockReach(["github"]);
    m.seed([run({ status: "ok", tool_calls: 5, finished_at: "2026-11-12T15:05:00Z" })], null);
    const v = m.view("2026-11-12T00:00:00Z", "2026-11-13T00:00:00Z", []);
    expect(v.total.calls).toBe(5);
    expect(v.by_session[0].key).toBe("run-r1");
    expect(v.recent.length).toBe(5);
  });
});

describe("an agent's look", () => {
  it("reads as the daemon checks it, falls back to Wisp in its slug's colour, and Ghost is Wisp", () => {
    expect(parseLook("lantern:3")).toEqual({ shape: "lantern", hue: 3 });
    expect(parseLook("dragon:1")).toBeNull();
    expect(parseLook("moth:8")).toBeNull();
    expect(lookOf("ghost", "moth:2")).toEqual({ shape: "wisp", hue: 0 });
    expect(lookOf("ledger", null).shape).toBe("wisp");
    expect(lookOf("ledger", "star:5")).toEqual({ shape: "star", hue: 5 });
    expect(AGENT_SHAPES.length).toBe(7);
    // The hood is retired (ADR 0061, amended): a look that still names it is no look.
    expect(parseLook("hood:6")).toBeNull();
    expect(lookOf("ledger", "hood:6").shape).toBe("wisp");
  });
});
