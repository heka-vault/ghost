/**
 * Counted once (ADR 0079): the rail's count on Ghost and what Ghost's conversation shows agree in
 * every scenario with a change waiting, a question, both, and a live session. The session's own
 * change is in the dock, the session's questions are in the transcript, and the rest of the
 * waiting list are messages; each is shown once, and the session's change is counted even before
 * the waiting list has caught up with it.
 */
import type { PendingProposal, QuestionView, Status, WaitingItemView, WaitingView } from "@ghost/client-ts";
import { describe, expect, it } from "vitest";

import { MockDaemon } from "../src/design/mock/daemon";
import { composeFixtures } from "../src/design/mock/fixtures";
import { scenarioByName } from "../src/design/mock/scenarios";
import { liveNeeds } from "../src/app/day/live";
import { needsOf } from "../src/app/day/model";
import { waitingShown } from "../src/screens/session/Waiting";

const q = new URLSearchParams();

/** What the rail and the conversation each read for a scenario, as they read it. */
async function read(name: string) {
  const s = scenarioByName(name);
  const d = new MockDaemon(s, composeFixtures(s), {});
  const status = (await d.handle("GET", "/status", q, null)) as Status;
  const waiting = (await d.handle("GET", "/waiting", q, null)) as WaitingView;
  const { questions } = (await d.handle("GET", "/questions", q, null)) as { questions: QuestionView[] };
  const inSession = !!status.session_id;
  const pending = inSession ? (status.pending ?? null) : null;
  // In a session the transcript shows the questions asked in it.
  const asked = inSession ? questions.filter((x) => x.kind === "question" && x.state === "open") : [];
  return { needs: needsOf(waiting.items), pending, asked };
}

/** The rail's count (app/Rail.tsx). */
const railCount = (needs: ReturnType<typeof needsOf>, pending: PendingProposal | null) => {
  const all = liveNeeds(needs, pending);
  return all.decide.length + all.answer.length;
};

/** The cards that ask the operator something, wherever the conversation shows them. */
function shown(needs: ReturnType<typeof needsOf>, pending: PendingProposal | null, asked: readonly QuestionView[]) {
  const messages = waitingShown(needs, pending, asked).filter((i) => i.change || i.question);
  const inTranscript = needs.answer.filter((i) => asked.some((a) => a.key === i.question?.key || a.key === i.key)).length;
  return { dock: pending ? 1 : 0, messages: messages.length, transcript: inTranscript };
}

describe("the rail's count and Ghost's conversation agree", () => {
  for (const name of ["passive", "pending", "always", "always-live", "always-held", "asked", "expiring", "busy", "session", "thread"]) {
    it(`in the ${name} scenario`, async () => {
      const { needs, pending, asked } = await read(name);
      const s = shown(needs, pending, asked);
      expect(s.dock + s.messages + s.transcript).toBe(railCount(needs, pending));
    });
  }

  it("counts a change waiting in the session and one on the list as two, each shown once", async () => {
    const { needs, pending, asked } = await read("pending");
    expect(pending).not.toBeNull();
    expect(shown(needs, pending, asked)).toMatchObject({ dock: 1, messages: 1 });
    expect(railCount(needs, pending)).toBe(2);
  });
});

describe("the session's change before the waiting list has it", () => {
  const pending = { id: "p1", source: "github", operation: "close", target: "app#1", summary: "On app#1: close the issue.", rationale: "", expires_at: "2026-11-14T10:01:00Z", expires_in_secs: 60 } as PendingProposal;
  const listed: WaitingItemView = { key: "change:p1", source: "gate", title: "Waiting for your yes: On app#1: close the issue.", state: "new", first_seen: "2026-11-14T10:00:00Z", changed_at: "2026-11-14T10:00:00Z", age_secs: 0, change: pending };
  const empty = { decide: [], answer: [], know: [] };
  it("is counted once whether or not the list has caught up, and shown only in the dock", () => {
    expect(railCount(empty, pending)).toBe(1);
    expect(railCount({ ...empty, decide: [listed] }, pending)).toBe(1);
    expect(waitingShown({ ...empty, decide: [listed] }, pending)).toEqual([]);
  });
  it("is a message outside a session", () => {
    expect(railCount({ ...empty, decide: [listed] }, null)).toBe(1);
    expect(waitingShown({ ...empty, decide: [listed] }, null).map((i) => i.key)).toEqual(["change:p1"]);
  });
});
