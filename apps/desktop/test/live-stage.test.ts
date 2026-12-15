/**
 * A session that doesn't float is seen on the desk (2026-11-14, the room view removed), in the
 * conversation screen's stage's own words; and the rail's floating switch.
 */
import type { QuestionView, WaitingItemView } from "@ghost/client-ts";
import type { Call } from "@ghost/ui";
import { describe, expect, it } from "vitest";

import { floatingSwitchLabel } from "../src/app/FloatingSwitch";
import type { FloatingStatus } from "../src/app/floating";
import { stageState, stageWords } from "../src/screens/session/Stage";
import { cutDuringReply } from "../src/screens/session/live";

it("orders a speech interruption correctly across a whole-second timestamp", () => {
  const whole = "2026-12-14T21:00:00Z";
  const later = "2026-12-14T21:00:00.100Z";
  expect(cutDuringReply(later, whole)).toBe(true);
  expect(cutDuringReply(whole, later)).toBe(false);
  expect(cutDuringReply(whole, whole)).toBe(true);
  expect(cutDuringReply(later, "2026-12-14T21:00:00.100001Z")).toBe(false);
  expect(cutDuringReply("2026-12-14T21:00:00.100001Z", later)).toBe(true);
  expect(cutDuringReply(whole, "2026-12-14T21:00:00.000000Z")).toBe(true);
});

const q = (key: string, state: QuestionView["state"], at: string): QuestionView => ({
  key, kind: "question", source: "agent:accounting", asked_by: "Accounting", asked_at: at, question: "Send it?", detail: null,
  choices: ["Yes", "No"], choices_only: true, state, urgency: "notify", in_run: false, expires_at: "2026-11-14T11:00:00Z", answer: null, answered_at: null, answered_via: null, choice: null, change_id: null,
});
const item = (key: string, extra: Partial<WaitingItemView> = {}): WaitingItemView => ({ key, source: "gate", title: key, state: "new", first_seen: "2026-11-14T10:00:00Z", changed_at: "2026-11-14T10:00:00Z", age_secs: 0, ...extra });

describe("the live strip's words, from the conversation screen's stage", () => {
  const words = (s: Parameters<typeof stageState>[0], calls: Parameters<typeof stageWords>[2] = []) => stageWords(stageState(s), "Ghost", calls).title;
  const live = { online: true, youTalking: false, ending: false, onPhone: false };
  it("says each phase a person at the desk needs to read at a glance", () => {
    expect(words({ ...live, phase: "listening" })).toBe("Listening");
    expect(words({ ...live, phase: "listening", youTalking: true })).toBe("Listening to you");
    expect(words({ ...live, phase: "thinking" })).toBe("Working on it");
    expect(words({ ...live, phase: "speaking" })).toBe("Ghost is speaking");
    expect(words({ ...live, phase: "hold" })).toBe("On hold");
    expect(words({ ...live, phase: "listening", onPhone: true })).toBe("On your phone");
  });
  it("names what Ghost is reaching while its calls are out", () => {
    const calls: Call[] = [
      { id: "1", name: "github_issue_list", app: "github", tool: "issue list", startedAt: "2026-11-14T10:00:00Z", endedAt: null },
      { id: "2", name: "mobbin_search_screens", app: "mobbin", tool: "search screens", startedAt: "2026-11-14T10:00:00Z", endedAt: null },
    ];
    expect(words({ ...live, phase: "thinking" }, calls)).toBe("Using GitHub and Mobbin");
  });
});

describe("the rail's floating switch, where the room button was", () => {
  const st = (on: boolean, support: FloatingStatus["support"] = { kind: "xwayland" }): FloatingStatus => ({
    support, settings: { on, monitor: "other" }, running: on, capture: "no", monitors: [], helper: false,
  });
  it("says what it does in one line, on or off", () => {
    expect(floatingSwitchLabel(st(true))).toMatch(/floats over your work/);
    expect(floatingSwitchLabel(st(false))).toMatch(/^Float over the desktop/);
  });
  it("is not there where the desktop can't float, or before the shell has said", () => {
    expect(floatingSwitchLabel(st(false, { kind: "no", why: "No X11." }))).toBeNull();
    expect(floatingSwitchLabel(null)).toBeNull();
  });
  it("never mentions a room in the window", () => {
    for (const on of [true, false]) expect(floatingSwitchLabel(st(on))).not.toMatch(/\broom\b/i);
  });
});
