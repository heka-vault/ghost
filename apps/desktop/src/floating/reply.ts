/**
 * Ghost's spoken reply in the small speech balloon (ADR 0081: the dictation bubble is the one
 * surface over the screen). A pure reducer over what the page already has: the session's
 * phase, its latest reply turn, how much of it has been said (`useSaying`) and the session's
 * activity. The page steps it on every change and on a slow clock while a balloon is up; the
 * tests drive it with plain values.
 *
 * What it holds to:
 * - Only a reply Ghost is saying now, or one whose turn landed just after its voice stopped,
 *   is drawn. Turns already there on mount or a reconnect, a reply of the turn before, and a
 *   reply that arrived while the balloon could not show are history and never come back.
 * - The words grow with the voice and the newest stay in view. A finished reply stays
 *   `LINGER_MS` (a natural end of the session included) and then goes.
 * - It goes at once on a cut, the operator's next turn (spoken or typed), a new session, a
 *   disconnect, the switch off, a share Ghost is kept out of or asking about, a dictation (its
 *   balloon wins), a change or question waiting, a typed session and the phone's.
 * - The text lives in memory only, as long as the balloon is up. Nothing here logs or keeps it.
 */

/** How long a finished reply stays readable. */
export const LINGER_MS = 3_000;
/** A reply turn landing this long after Ghost's voice stopped is still the one it said. */
export const LATE_MS = 2_500;
/** A reply that arrived this long before Ghost's voice started is not what the voice says. */
export const PRE_SPEECH_MS = 15_000;
/** The balloon's most characters: the newest words, cut at a word. */
export const REPLY_MAX = 180;

export interface ReplyTurn {
  /** Unique per turn: the session and the turn's time. */
  key: string;
  text: string;
}

export interface ReplyInput {
  /** A monotonic clock in ms (`performance.now()`). */
  now: number;
  /** The operator's balloon switch (`shell.bubble`). */
  enabled: boolean;
  connected: boolean;
  /** The balloon may be drawn here now: no share it is kept out of or asking about, the main window not in use. */
  floatable: boolean;
  session: string | null;
  /** The session's audio is the phone's. */
  phone: boolean;
  /** A typed session: its reply is read on screen already. */
  typed: boolean;
  /** A dictation's balloon is up: it wins. */
  dictating: boolean;
  /** A change waits for a yes, or a question for an answer. */
  asking: boolean;
  /** The daemon's phase is `speaking`: Ghost's voice is at the speaker. */
  speaking: boolean;
  /** The session's newest assistant turn after its newest operator turn, if any. */
  reply: ReplyTurn | null;
  /** How far the voice got with `reply` (`useSaying`): absent when not known. */
  said: { chars: number; cut: boolean } | null;
  /** The newest `you_started` of the session's activity: a new one is the operator's next turn. */
  operatorMark: string | null;
  /** The newest `cut` of the session's activity: Ghost was interrupted. */
  cutMark: string | null;
  /** The session's newest operator turn (spoken or typed). */
  userMark: string | null;
  /** The operator's turn is open now (`youSpeaking`). */
  operatorTalking: boolean;
}

export interface ReplyBubble {
  key: string;
  text: string;
  /** Characters of `text` said so far. */
  upto: number;
  /** When this reply first came up (the page places the balloon once per `startedAt`). */
  startedAt: number;
  /** When it finished: it goes `LINGER_MS` after. */
  doneAt: number | null;
  /** Its voice was watched here. A reply that came up whole (its turn after its voice) was not, and may still meet its voice. */
  heard: boolean;
}

export interface ReplyState {
  /** A first input while connected has been taken as the baseline. */
  primed: boolean;
  session: string | null;
  /** The reply with this key, and every one before it, is history. */
  stale: string | null;
  /** The reply that may be shown, and when this page first saw it. */
  candidate: { key: string; at: number } | null;
  speaking: boolean;
  /** Ghost's voice as this page watched it start, and when it stopped. */
  episode: { since: number; ended: number | null } | null;
  operator: string | null;
  cut: string | null;
  user: string | null;
  bubble: ReplyBubble | null;
}

export const initialReply: ReplyState = {
  primed: false,
  session: null,
  stale: null,
  candidate: null,
  speaking: false,
  episode: null,
  operator: null,
  cut: null,
  user: null,
  bubble: null,
};

/** What is drawn: the newest words said, and whether the reply is finished. */
export interface ReplyView {
  key: string;
  startedAt: number;
  text: string;
  done: boolean;
}

/** The next state. Returns `prev` itself when nothing changed, so a page can skip a render. */
export function stepReply(prev: ReplyState, i: ReplyInput): ReplyState {
  const next = advance(prev, i);
  return same(prev, next) ? prev : next;
}

function advance(s: ReplyState, i: ReplyInput): ReplyState {
  // Disconnected: nothing, and the next connection is a new baseline.
  if (!i.connected) return initialReply;
  const marks = { operator: i.operatorMark, cut: i.cutMark, user: i.userMark, speaking: i.speaking };
  // The first word after mount or a reconnect: what is there is history, a voice already
  // going was not watched from its start.
  if (!s.primed) return { ...initialReply, primed: true, session: i.session, stale: i.reply?.key ?? null, ...marks };

  // Privacy and interruption take precedence even when the session ends
  // in the very same update. A hidden reply must never enter its linger.
  const blocked = !i.enabled || !i.floatable || i.phone || i.typed || i.dictating || i.asking;
  const cut = i.said?.cut || (i.cutMark && i.cutMark !== s.cut && (!i.session || i.session === s.session));
  if (blocked || cut) {
    return { ...initialReply, ...marks, primed: true, session: i.session, stale: i.reply?.key ?? s.bubble?.key ?? s.stale };
  }

  let st: ReplyState = { ...s };
  // What this step compares against: the last step's, or, in a session just begun, nothing
  // (its voice and its marks are watched from here).
  let was = { speaking: s.speaking, operator: s.operator, user: s.user };
  if (i.session !== s.session) {
    const b = s.bubble;
    if (i.session === null) {
      // A session ending naturally keeps a finished reply that actually spoke for its moment;
      // a turn whose voice never reported any words (TTS error, pre-speech cancel) stays hidden.
      st = { ...st, ...marks, session: null, stale: b?.key ?? s.stale, candidate: null, episode: null, bubble: b && b.upto > 0 ? { ...b, upto: b.text.length, doneAt: b.doneAt ?? i.now } : null };
      return expire(st, i.now);
    }
    // Any other change of session starts with nothing.
    st = { ...st, session: i.session, stale: null, candidate: null, episode: null, bubble: null };
    was = { speaking: false, operator: i.operatorMark, user: i.userMark };
  }

  const latest = i.reply?.key ?? null;
  const clear = (stale: string | null): ReplyState => ({ ...st, ...marks, stale, candidate: null, episode: null, bubble: null });

  // A new operator turn landed (it may land with the new reply itself: only what was up is history).
  if (i.userMark !== was.user) {
    st = { ...st, bubble: null, stale: st.bubble?.key ?? st.stale, episode: was.speaking && i.speaking ? st.episode : null };
  }
  // The operator starts to talk: over Ghost's voice the daemon's cut decides; otherwise it is their turn.
  if (i.operatorMark && i.operatorMark !== was.operator && !i.speaking) return clear(latest ?? st.stale);
  if (i.operatorTalking && !i.speaking && st.bubble) return clear(latest ?? st.stale);

  st = { ...st, ...marks };

  // A new voice: a reply already heard is not what it says now.
  const starts = i.speaking && !was.speaking;
  if (starts && st.bubble?.heard) st = { ...st, stale: st.bubble.key, candidate: null, bubble: null };

  // The reply that may be shown: one this page saw arrive after the history mark.
  const candidate = i.reply && i.reply.key !== st.stale ? (st.candidate?.key === i.reply.key ? st.candidate : { key: i.reply.key, at: i.now }) : null;
  st.candidate = candidate;

  // Ghost's voice, as watched here.
  let episode = st.episode;
  if (starts) episode = { since: i.now, ended: null };
  else if (!i.speaking && was.speaking && episode) episode = { ...episode, ended: i.now };
  st.episode = episode;

  const prevB = st.bubble;
  const sameKey = !!(prevB && candidate && prevB.key === candidate.key);

  if (episode && episode.ended == null) {
    // While the voice speaks: the reply that came with it, as far as it has been said.
    if (candidate && candidate.at >= episode.since - PRE_SPEECH_MS && i.reply) {
      const text = i.reply.text;
      const heard = i.said ? Math.min(text.length, Math.max(0, i.said.chars)) : sameKey ? prevB!.upto : 0;
      st.bubble = {
        key: candidate.key,
        text,
        upto: sameKey ? Math.max(prevB!.upto, heard) : heard,
        startedAt: sameKey ? prevB!.startedAt : i.now,
        doneAt: null,
        heard: true,
      };
    } else {
      // A new voice with no reply turn yet: what was up before is not what it says.
      if (prevB) st.stale = prevB.key;
      st.bubble = null;
    }
  } else if (episode && episode.ended != null) {
    if (sameKey && i.reply) {
      // The voice stopped on its own: said whole.
      st.bubble = { ...prevB!, text: i.reply.text, upto: i.reply.text.length, doneAt: prevB!.doneAt ?? i.now };
    } else if (!prevB && candidate && i.reply && candidate.at >= episode.since - PRE_SPEECH_MS && i.now - episode.ended <= LATE_MS) {
      // The turn landed just after its voice: drawn whole, for its moment.
      st.bubble = { key: candidate.key, text: i.reply.text, upto: i.reply.text.length, startedAt: i.now, doneAt: i.now, heard: false };
    } else if (!prevB && i.now - episode.ended > LATE_MS) {
      // Nothing came for that voice: whatever is there now is history.
      st.episode = null;
      st.stale = latest ?? st.stale;
      st.candidate = null;
    }
  } else if (prevB && prevB.doneAt == null) {
    st.bubble = { ...prevB, upto: prevB.text.length, doneAt: i.now };
  }

  return expire(st, i.now);
}

/** A finished reply goes after its moment, and becomes history. */
function expire(st: ReplyState, now: number): ReplyState {
  const b = st.bubble;
  if (!b || b.doneAt == null || now - b.doneAt < LINGER_MS) return st;
  return { ...st, bubble: null, stale: b.key, candidate: st.candidate?.key === b.key ? null : st.candidate, episode: st.speaking ? st.episode : null };
}

/** The page keeps a clock running while this is true: a balloon is up or a late turn may still land. */
export function needsClock(s: ReplyState): boolean {
  return !!s.bubble || (s.episode?.ended != null && !s.bubble);
}

export function replyView(s: ReplyState): ReplyView | null {
  const b = s.bubble;
  if (!b) return null;
  const text = replyTail(b.text, b.upto);
  if (!text) return null;
  return { key: b.key, startedAt: b.startedAt, text, done: b.doneAt != null };
}

/**
 * The words said so far, as plain text: markdown's marks out, whitespace as single spaces,
 * and past `max` the newest characters cut at a word, so the latest words stay in view.
 */
export function replyTail(text: string, upto: number, max = REPLY_MAX): string {
  const said = plain(text.slice(0, Math.max(0, Math.min(text.length, upto))));
  if (said.length <= max) return said;
  const tail = said.slice(said.length - max);
  const space = tail.indexOf(" ");
  return `…${space >= 0 ? tail.slice(space + 1) : tail}`;
}

function plain(s: string): string {
  return s
    .replace(/```[\s\S]*?(```|$)/g, " ")
    .replace(/`([^`]*)`?/g, "$1")
    .replace(/!?\[([^\]]*)\]\([^)]*\)?/g, "$1")
    .replace(/(^|\s)(?:#{1,6}|[-*+]|\d+[.)]|>)(?=\s)/g, "$1")
    .replace(/\*\*|__|~~/g, "")
    .replace(/(^|\s)[*_]+(?=\S)/g, "$1")
    .replace(/(\S)[*_]+(?=[\s.,!?;:)]|$)/g, "$1")
    .replace(/\s+/g, " ")
    .trim();
}

/** The session's reply after its newest operator turn, and that turn's key, from the turns on screen. */
export function replyOf(
  turns: readonly { role: string; via?: string | null; session_id: string; at: string; text: string }[],
  session: string | null,
): { reply: ReplyTurn | null; userMark: string | null } {
  if (!session) return { reply: null, userMark: null };
  let reply: ReplyTurn | null = null;
  for (let i = turns.length - 1; i >= 0; i--) {
    const t = turns[i];
    if (t.session_id !== session) continue;
    if (t.role === "user") return { reply, userMark: `${t.session_id}|${t.at}` };
    if (!reply && t.role === "assistant" && t.via !== "system" && t.text.trim()) reply = { key: `${t.session_id}|${t.at}`, text: t.text };
  }
  return { reply, userMark: null };
}

function same(a: ReplyState, b: ReplyState): boolean {
  return (
    a.primed === b.primed &&
    a.session === b.session &&
    a.stale === b.stale &&
    a.speaking === b.speaking &&
    a.operator === b.operator &&
    a.cut === b.cut &&
    a.user === b.user &&
    a.candidate?.key === b.candidate?.key &&
    a.candidate?.at === b.candidate?.at &&
    a.episode?.since === b.episode?.since &&
    a.episode?.ended === b.episode?.ended &&
    a.bubble?.key === b.bubble?.key &&
    a.bubble?.text === b.bubble?.text &&
    a.bubble?.upto === b.bubble?.upto &&
    a.bubble?.startedAt === b.bubble?.startedAt &&
    a.bubble?.doneAt === b.bubble?.doneAt &&
    a.bubble?.heard === b.bubble?.heard
  );
}
