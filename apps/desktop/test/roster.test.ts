import type { ScheduleRunInfo } from "@ghost/client-ts";
import { describe, expect, it } from "vitest";

import { activityOf } from "../src/screens/conversations/roster";

const run = (id: string, over: Partial<ScheduleRunInfo>): ScheduleRunInfo => ({ id, source: "schedule", agent: "accounting", name: "inbox", status: "ok", scheduled_for: "2026-11-12T10:00:00Z", started_at: "2026-11-12T10:00:00Z", finished_at: "2026-11-12T10:01:00Z", retries: 0, model_calls: 1, tool_calls: 1, answer: "One invoice.", ...over });

describe("activityOf", () => {
  it("says what an agent is doing and last did, never when it runs next (ADR 0079)", () => {
    const a = activityOf("accounting", [run("old", { finished_at: "2026-11-12T08:00:00Z" }), run("new", { finished_at: "2026-11-12T11:00:00Z", answer: "[SILENT]" }), run("going", { status: "running", finished_at: null }), run("other", { agent: "legal" })]);
    expect(a.running?.id).toBe("going");
    expect(a.last?.run.id).toBe("new");
    expect(a.last?.said).toBe("Nothing to report.");
    expect(Object.keys(a).sort()).toEqual(["last", "running"]);
  });
  it("is empty for an agent that has never run", () => {
    expect(activityOf("brand", [])).toEqual({ running: null, last: null });
  });
});
