/**
 * The roster's line for each agent: what it is doing right now, or what it last did on its own
 * and what it said. From the runs (ADR 0047); plain, so it is tested. When it next runs is not
 * shown: schedules are set up and changed by asking (ADR 0079).
 */
import type { ScheduleRunInfo } from "@ghost/client-ts";

import { runAnswer } from "../../app/day/model";

export interface AgentActivity {
  /** A run going now. */
  running: ScheduleRunInfo | null;
  /** The newest finished run, with what it said in a line. */
  last: { run: ScheduleRunInfo; said: string | null } | null;
}

export function activityOf(slug: string, runs: ScheduleRunInfo[]): AgentActivity {
  const mine = runs.filter((r) => r.agent === slug);
  const running = mine.find((r) => r.status === "running" || r.status === "queued") ?? null;
  const done = mine.filter((r) => r.finished_at).sort((a, b) => (b.finished_at ?? "").localeCompare(a.finished_at ?? ""))[0] ?? null;
  return { running, last: done ? { run: done, said: runAnswer(done) } : null };
}
