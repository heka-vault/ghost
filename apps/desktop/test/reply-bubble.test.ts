import { describe, expect, it } from "vitest";

import { postureOf } from "../src/app/posture";
import { bubblePosition } from "../src/floating/bubble";
import {
  initialReply,
  LATE_MS,
  LINGER_MS,
  needsClock,
  PRE_SPEECH_MS,
  REPLY_MAX,
  type ReplyInput,
  replyOf,
  type ReplyState,
  replyTail,
  replyView,
  stepReply,
} from "../src/floating/reply";
import { askAboutShare, isForward, sceneOf } from "../src/floating/scene";

const S = "s1";
const base: ReplyInput = {
  now: 0,
  enabled: true,
  connected: true,
  floatable: true,
  session: S,
  phone: false,
  typed: false,
  dictating: false,
  asking: false,
  speaking: false,
  reply: null,
  said: null,
  operatorMark: null,
  cutMark: null,
  userMark: `${S}|u0`,
  operatorTalking: false,
};
const R1 = { key: `${S}|r1`, text: "The build passed on main." };
const R2 = { key: `${S}|r2`, text: "Two issues are waiting for triage." };

/** Steps a sequence of partial inputs, each on top of the one before. */
function run(steps: Partial<ReplyInput>[], from: ReplyState = initialReply, start: Partial<ReplyInput> = {}) {
  let s = from;
  let input: ReplyInput = { ...base, ...start };
  const views = [];
  for (const p of steps) {
    input = { ...input, ...p };
    s = stepReply(s, input);
    views.push(replyView(s));
  }
  return { state: s, views, last: views[views.length - 1], input };
}

/** Mounted, connected, with nothing said yet. */
const primed = () => run([{ now: 0 }]).state;

describe("a reply said live", () => {
  it("grows with the voice and stays readable after it ends, then goes", () => {
    const { views, state, input } = run(
      [
        { now: 100, reply: R1, said: { chars: 0, cut: false } }, // the turn lands before the voice
        { now: 200, speaking: true },
        { now: 600, said: { chars: 9, cut: false } },
        { now: 1200, said: { chars: 16, cut: false } },
        { now: 1800, speaking: false, said: null },
      ],
      primed(),
    );
    expect(views[0]).toBeNull(); // not before Ghost speaks
    expect(views[1]).toBeNull(); // nothing said yet: no empty balloon
    expect(views[2]?.text).toBe("The build");
    expect(views[3]?.text).toBe("The build passed");
    expect(views[4]).toMatchObject({ text: R1.text, done: true });
    // The balloon is placed once: the same start as the words grow.
    expect(views[2]?.startedAt).toBe(views[4]?.startedAt);
    expect(needsClock(state)).toBe(true);
    expect(replyView(stepReply(state, { ...input, now: 1800 + LINGER_MS - 1 }))).not.toBeNull();
    const gone = stepReply(state, { ...input, now: 1800 + LINGER_MS });
    expect(replyView(gone)).toBeNull();
    expect(needsClock(gone)).toBe(false);
    // Once gone it never comes back for the same reply.
    expect(replyView(stepReply(gone, { ...input, now: 9000, speaking: true, said: { chars: 5, cut: false } }))).toBeNull();
  });

  it("never goes backwards when an estimate dips", () => {
    const { views } = run(
      [{ now: 100, reply: R1, speaking: true, said: { chars: 16, cut: false } }, { now: 200, said: { chars: 4, cut: false } }],
      primed(),
    );
    expect(views[1]?.text).toBe("The build passed");
  });

  it("keeps the newest words of a long reply in view", () => {
    const long = { key: `${S}|long`, text: Array.from({ length: 80 }, (_, i) => `word${i}`).join(" ") };
    const { last } = run([{ now: 100, reply: long, speaking: true, said: { chars: long.text.length, cut: false } }], primed());
    expect(last!.text.length).toBeLessThanOrEqual(REPLY_MAX + 1);
    expect(last!.text.startsWith("…")).toBe(true);
    expect(last!.text.endsWith("word79")).toBe(true);
    expect(last!.text).not.toContain("word0 ");
  });

  it("shows plain words, not markdown", () => {
    expect(replyTail("**Done.** See `ghostd check` and [the docs](https://x).\n\n- one\n- two", 1000)).toBe("Done. See ghostd check and the docs. one two");
    expect(replyTail("snake_case stays", 100)).toBe("snake_case stays");
  });
});

describe("a turn that arrives late", () => {
  it("is drawn whole when it lands just after its voice", () => {
    const { views } = run(
      [{ now: 100, speaking: true }, { now: 2000, speaking: false }, { now: 2000 + LATE_MS - 10, reply: R1 }],
      primed(),
    );
    expect(views[0]).toBeNull();
    expect(views[1]).toBeNull();
    expect(views[2]).toMatchObject({ text: R1.text, done: true });
  });

  it("follows the voice when it lands while Ghost is still speaking", () => {
    const { views } = run(
      [{ now: 100, speaking: true }, { now: 1500, reply: R1, said: { chars: 9, cut: false } }, { now: 1700, speaking: false, said: null }],
      primed(),
    );
    expect(views[1]?.text).toBe("The build");
    expect(views[2]).toMatchObject({ text: R1.text, done: true });
  });

  it("is not drawn when it lands long after the voice", () => {
    const { views } = run(
      [{ now: 100, speaking: true }, { now: 2000, speaking: false }, { now: 2000 + LATE_MS + 1 }, { now: 2000 + LATE_MS + 2, reply: R1 }],
      primed(),
    );
    expect(views.every((v) => v === null)).toBe(true);
  });

  it("re-joins its voice when it lands between an acknowledgment and the answer", () => {
    // "One sec." has no turn; the answer's turn lands, then its voice starts.
    const { views } = run(
      [
        { now: 100, speaking: true },
        { now: 700, speaking: false },
        { now: 1000, reply: R1 },
        { now: 1200, speaking: true, said: { chars: 9, cut: false } },
        { now: 2000, said: { chars: R1.text.length, cut: false } },
        { now: 2100, speaking: false, said: null },
      ],
      primed(),
    );
    expect(views[2]).toMatchObject({ text: R1.text, done: true });
    expect(views[3]).toMatchObject({ done: false });
    expect(views[3]?.startedAt).toBe(views[2]?.startedAt);
    expect(views[5]).toMatchObject({ text: R1.text, done: true });
  });
});

describe("history and stale replies", () => {
  it("never shows a turn that was there on mount, even if Ghost is speaking then", () => {
    const { views } = run([{ now: 0, reply: R1, speaking: true, said: { chars: 9, cut: false } }, { now: 400, said: { chars: 16, cut: false } }, { now: 900, speaking: false }]);
    expect(views.every((v) => v === null)).toBe(true);
  });

  it("treats a reconnect as a new mount", () => {
    const live = run([{ now: 100, reply: R1, speaking: true, said: { chars: 9, cut: false } }], primed());
    expect(live.last).not.toBeNull();
    const { views } = run([{ now: 200, connected: false }, { now: 300, connected: true }, { now: 400, said: { chars: 16, cut: false } }], live.state, live.input);
    expect(views.every((v) => v === null)).toBe(true);
  });

  it("does not show the last turn's reply while the next voice has no turn yet", () => {
    const first = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 900, speaking: false, said: null }, { now: 900 + LINGER_MS }], primed());
    expect(first.last).toBeNull();
    // Ghost speaks again (a harness's `say`, no operator turn): R1 is still the newest turn.
    const { views } = run([{ now: 6000, speaking: true, said: { chars: 25, cut: false } }, { now: 6500 }], first.state, first.input);
    expect(views.every((v) => v === null)).toBe(true);
  });

  it("drops a lingering reply when a new voice starts without its turn", () => {
    const first = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 900, speaking: false, said: null }], primed());
    expect(first.last?.done).toBe(true);
    const { last } = run([{ now: 1500, speaking: true }], first.state, first.input);
    expect(last).toBeNull();
  });

  it("does not show a reply that sat long before the voice", () => {
    const { views } = run([{ now: 100, reply: R1 }, { now: 100 + PRE_SPEECH_MS + 1, speaking: true, said: { chars: 9, cut: false } }], primed());
    expect(views.every((v) => v === null)).toBe(true);
  });

  it("shows the next reply after the operator's next turn", () => {
    const first = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 900, speaking: false, said: null }], primed());
    const { views } = run(
      [
        { now: 1000, operatorMark: "t-you-1", operatorTalking: true },
        { now: 1500, operatorTalking: false },
        // The operator's held turn and the new reply land together (captionTurn flushes both).
        { now: 2500, userMark: `${S}|u1`, reply: R2, said: { chars: 0, cut: false } },
        { now: 2600, speaking: true, said: { chars: 3, cut: false } },
      ],
      first.state,
      first.input,
    );
    expect(views[0]).toBeNull();
    expect(views[2]).toBeNull();
    expect(views[3]?.text).toBe("Two");
  });
});

describe("clearing promptly", () => {
  const speaking = () => run([{ now: 100, reply: R1, speaking: true, said: { chars: 9, cut: false } }], primed());

  it.each<[string, Partial<ReplyInput>]>([
    ["a cut", { cutMark: "t-cut", said: { chars: 9, cut: true } }],
    ["the reply marked cut", { said: { chars: 9, cut: true } }],
    ["the switch off", { enabled: false }],
    ["a disconnect", { connected: false }],
    ["a share Ghost is kept out of, or asking about it", { floatable: false }],
    ["a change or question waiting", { asking: true }],
    ["a dictation", { dictating: true }],
    ["a new session", { session: "s2", reply: null, userMark: null }],
    ["a typed turn", { userMark: `${S}|typed`, reply: null }],
    ["the phone's session", { phone: true }],
    ["a typed session", { typed: true }],
  ])("on %s", (_why, change) => {
    const s = speaking();
    expect(s.last).not.toBeNull();
    const after = stepReply(s.state, { ...s.input, now: 200, ...change });
    expect(replyView(after)).toBeNull();
    // And it does not come back when the condition passes.
    // (A session id never comes back: a new one stays new.)
    const stays = change.session ? change : {};
    const back = stepReply(after, { ...s.input, ...stays, now: 300, cutMark: change.cutMark ?? null, said: { chars: 16, cut: false } });
    expect(replyView(back)).toBeNull();
  });

  it("clears a finished reply when the operator starts to talk", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 900, speaking: false, said: null }], primed());
    expect(s.last?.done).toBe(true);
    expect(replyView(stepReply(s.state, { ...s.input, now: 1000, operatorMark: "t-you", operatorTalking: true }))).toBeNull();
  });

  it("leaves Ghost's own voice to the cut: a turn the VAD opened over it doesn't clear it", () => {
    const s = speaking();
    const after = stepReply(s.state, { ...s.input, now: 200, operatorMark: "t-you", operatorTalking: true, said: { chars: 16, cut: false } });
    expect(replyView(after)?.text).toBe("The build passed");
    // But if the operator is still talking when the voice stops, it is their turn now.
    expect(replyView(stepReply(after, { ...s.input, now: 400, operatorMark: "t-you", operatorTalking: true, speaking: false, said: null }))).toBeNull();
  });

  it("stays readable for its moment when the session ends naturally, then goes", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 9, cut: false } }], primed());
    const ended = run([{ now: 500, session: null, speaking: false, reply: null, said: null, userMark: null }], s.state, s.input);
    expect(ended.last).toMatchObject({ text: R1.text, done: true });
    expect(replyView(stepReply(ended.state, { ...ended.input, now: 500 + LINGER_MS }))).toBeNull();
  });

  it.each<Partial<ReplyInput>>([{ floatable: false }, { enabled: false }, { dictating: true }, { cutMark: "cut" }])(
    "suppression wins over a simultaneous session end %j", (change) => {
      const s = speaking();
      const ended = stepReply(s.state, { ...s.input, now: 500, session: null, speaking: false, reply: null, said: null, userMark: null, ...change });
      expect(replyView(ended)).toBeNull();
      expect(ended.bubble).toBeNull();
    },
  );

  it("never reveals a reply that first arrives with a cut", () => {
    const s = run([{ now: 100, speaking: true }, { now: 300, reply: R1, said: { chars: 9, cut: true } }, { now: 400, speaking: false, said: null }], primed());
    expect(s.views.every((v) => v === null)).toBe(true);
  });

  it("a new session never shows the last session's lingering reply", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 400, session: null, speaking: false, reply: null, userMark: null }], primed());
    expect(s.last).not.toBeNull();
    expect(replyView(stepReply(s.state, { ...s.input, now: 600, session: "s2" }))).toBeNull();
  });

  it("shows a new session's first reply, its voice watched from the start", () => {
    const s = run([{ now: 100, session: "s2", userMark: null }, { now: 200, reply: { key: "s2|r", text: "Hello there." }, speaking: true, said: { chars: 5, cut: false } }], primed());
    expect(s.last?.text).toBe("Hello");
  });
});

describe("privacy", () => {
  it("never takes the operator's or a system turn as the reply", () => {
    const turns = [
      { role: "assistant", via: "voice", session_id: S, at: "a1", text: "Old reply" },
      { role: "user", via: "voice", session_id: S, at: "u1", text: "my private words" },
      { role: "system", via: "system", session_id: S, at: "x1", text: "guidance prompt" },
      { role: "assistant", via: "system", session_id: S, at: "x2", text: "system note" },
      { role: "assistant", via: "voice", session_id: "other", at: "o1", text: "another session" },
    ];
    expect(replyOf(turns, S)).toEqual({ reply: null, userMark: `${S}|u1` });
    const withReply = [...turns, { role: "assistant", via: "voice", session_id: S, at: "a2", text: "New reply" }];
    expect(replyOf(withReply, S)).toEqual({ reply: { key: `${S}|a2`, text: "New reply" }, userMark: `${S}|u1` });
    expect(replyOf(withReply, null).reply).toBeNull();
  });

  it("holds no text once the balloon is gone", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 25, cut: false } }, { now: 900, speaking: false, said: null }, { now: 900 + LINGER_MS }], primed());
    expect(s.state.bubble).toBeNull();
    expect(JSON.stringify(s.state)).not.toContain("build passed");
  });

  it("returns the same state when nothing changed, so the page skips a render", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 9, cut: false } }], primed());
    expect(stepReply(s.state, { ...s.input, now: 150 })).toBe(s.state);
  });
});

describe("bubble only", () => {
  it("asks about a share when the bubble is enabled, even before the next utterance", () => {
    expect(askAboutShare({ room: false, bubble: true, sharing: "asking" })).toBe(true);
    expect(askAboutShare({ room: false, bubble: true, sharing: "hidden" })).toBe(false);
    expect(askAboutShare({ room: false, bubble: false, sharing: "asking" })).toBe(false);
  });

  it("shows the reply with the big room off, which never comes forward for it", () => {
    const s = run([{ now: 100, reply: R1, speaking: true, said: { chars: 9, cut: false } }], primed());
    expect(s.last?.text).toBe("The build");
    // The room's own posture with its switch off (no dictation): desk, the line, nothing forward.
    const posture = postureOf({ deskSession: true, floating: false, windowActive: false });
    expect(posture).toBe("desk");
    const scene = sceneOf({ posture, capture: "no", sharing: "none", phase: "speaking", ending: false, youTalking: false, pending: false, question: false });
    expect(scene).toBe("line");
    expect(isForward(scene)).toBe(false);
  });

  it("places the balloon by the caret and keeps it on screen", () => {
    const at = bubblePosition(1920, 1080, [1800, 1050]);
    expect(at.right).toBe(true);
    expect(at.above).toBe(true);
    expect(at.style.left + at.style.width).toBeLessThanOrEqual(1920 - 12);
    expect(bubblePosition(1920, 1080, null).style.left).toBe((1920 - 416) / 2);
  });
});
