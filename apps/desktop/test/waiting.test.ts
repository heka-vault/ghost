/**
 * What waits for the operator, as messages in Ghost's conversation (ADR 0079): one thread,
 * oldest first, with nothing the conversation already shows said twice.
 */
import type { PendingProposal, QuestionView, WaitingItemView } from "@ghost/client-ts";
import { describe, expect, it } from "vitest";

import { needsOf } from "../src/app/day/model";
import { senderOf, waitingShown } from "../src/screens/session/Waiting";

const at = (m: number) => new Date(Date.UTC(2026, 11, 1, 9, m)).toISOString();
const item = (key: string, over: Partial<WaitingItemView>): WaitingItemView => ({ key, source: "ghost", title: key, state: "new", first_seen: at(0), changed_at: at(0), age_secs: 0, ...over });
const change = (id: string) => ({ id, summary: `change ${id}`, source: "github", operation: "issues_close", target: "app#1", rationale: "", expires_at: at(59) }) as unknown as PendingProposal;
const question = (key: string, asked_by = "Ledger") => ({ key, kind: "question", state: "open", question: "Which?", asked_by, choices: [], choices_only: false, source: "agent:ledger", asked_at: at(1), expires_at: at(59) }) as unknown as QuestionView;

describe("the waiting list as messages", () => {
  const items = [
    item("note", { first_seen: at(5) }),
    item("change:c1", { source: "agent:ledger", first_seen: at(3), change: change("c1") }),
    item("q:1", { source: "agent:ledger", first_seen: at(4), question: question("q:1") }),
    item("change:c2", { source: "gate", first_seen: at(1), change: change("c2") }),
    item("heard", { state: "acknowledged" }),
  ];

  it("is one thread, oldest first, decisions, questions and news alike, without what is settled", () => {
    expect(waitingShown(needsOf(items)).map((i) => i.key)).toEqual(["change:c2", "change:c1", "q:1", "note"]);
  });

  it("leaves out the live session's change, which the dock shows, and the session's questions, which the transcript shows", () => {
    const shown = waitingShown(needsOf(items), { id: "c2" }, [{ key: "q:1" }]);
    expect(shown.map((i) => i.key)).toEqual(["change:c1", "note"]);
  });

  it("is from the agent that asked or ran, else Ghost, who relays the rest", () => {
    expect(senderOf(items[1])).toEqual({ slug: "ledger", name: null });
    expect(senderOf(items[2])).toEqual({ slug: "ledger", name: "Ledger" });
    expect(senderOf(items[0])).toEqual({ slug: "ghost", name: null });
    expect(senderOf(item("client:q", { source: "client:cursor", question: question("client:q", "Cursor") }))).toEqual({ slug: "ghost", name: "Cursor" });
  });
});
