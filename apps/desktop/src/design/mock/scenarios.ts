/**
 * Mock scenarios. Fixtures read these flags rather than scenario names, so a new scenario
 * is one entry here and every owner's fixture adapts. Foundation-owned.
 */
import type { Phase } from "@ghost/client-ts";

import type { DictationDesign } from "./dictation";

export interface Scenario {
  name: string;
  label: string;
  description: string;
  /** false: the daemon is not running (every request fails, the event stream closes). */
  daemon: boolean;
  phase: Phase;
  modelsReady: boolean;
  /** Slug of the conversation a live session is in, or null for no session. */
  session: string | null;
  /** A confirm-level change is waiting. */
  pending: boolean;
  /** Secrets and the model endpoint are configured. */
  configured: boolean;
  /** How much history and configuration exists. */
  data: "empty" | "normal" | "busy";
  /**
   * The daemon answers, then drops after this many ms: the event stream closes and every
   * request fails, so the shell's reconnecting state shows over stale data. Any scenario can
   * drop with ?drop=<ms>; add &back=<ms> to have it come back.
   */
  dropAfterMs?: number;
  /**
   * The waiting change from the fixture expires after this many seconds (audit status
   * "expired", a pending:null event). Without it the fixture's change is held open for
   * design work. Changes proposed while you use the mock always expire after 60s.
   */
  pendingExpiresIn?: number;
  /** Where the live session started: the desk (default) or the paired phone (ADR 0016). */
  origin?: "desk" | "phone";
  /** The live session was started by typing (2026-11-13): no microphone, "Typing with Ghost". */
  typed?: boolean;
  /**
   * The phone listener: off (GHOST_PHONE_LISTEN unset), on with no phone, or a phone paired
   * (on the home network only); `tunnel` adds a tunnel address the phone last came in on, and
   * `tunnel-down` one whose interface isn't up yet (ADR 0020). Without it the settings fixture
   * derives it from `configured` and `data`. Any scenario can override it with
   * ?phone=off|unpaired|paired|tunnel|tunnel-down|pairs|expires (see mock/index.ts).
   */
  phone?: "off" | "unpaired" | "paired" | "tunnel" | "tunnel-down";
  /**
   * Not listening (ADR 0057): the microphone is closed, until turned back on (`true`) or for
   * this many minutes from load. Any scenario can set it with ?listening=off|<minutes>.
   */
  notListening?: true | number;
  /** Debug mode is on (ADR 0074), 42 minutes left. Any scenario can set it with ?debug=on. */
  debugAudio?: boolean;
  /**
   * Plays one spoken turn when the event stream opens, as the daemon sends it: three pieces
   * read at the operator's pauses (0.8 s, 2.6 s, 4.2 s), the turn closing (thinking, 5.2 s),
   * Ghost's reply (speaking, 6.1 s), then listening again (7.7 s).
   */
  pieces?: boolean;
  /**
   * A conversation-screen story (fixtures/session.ts): `thread` a session with tool calls, a
   * handover, a change Ghost made, a pause and an agent's question; `you` the operator speaking;
   * `cut` Ghost cut off mid-reply; `hold` the session going on hold; `ending` Ghost saying
   * goodbye; `error` a turn that failed; `reaching` Ghost thinking with two apps' calls held in
   * flight; `asked` an agent's question waiting in the session. They play out over the first
   * few seconds after load.
   */
  story?: "thread" | "you" | "cut" | "hold" | "ending" | "error" | "reaching" | "asked";
  /**
   * The floating room's sequence (ADR 0059, `floating.html?mock=floating`), over and over: at
   * rest, the wake, the operator's turn, calls, a reply said clause by clause, a change waiting
   * for a yes (answered by voice after 8 s unless pressed), an agent's question (answered by
   * voice after 8 s), and the goodbye. One loop is about 50 seconds.
   */
  floating?: boolean;
  /**
   * The floating room's short tour for the README's pictures (`floating.html?mock=floating-tour`,
   * `scripts/floating-shots.mjs`), played once on a fixed clock: a whole turn in 12 s (the
   * wake at 0.7 s, your turn 1.7–3.0 s, six places 3.2–6.0 s, the reply 6.3–9.5 s, the goodbye
   * from 9.7 s, at rest again by 12 s), then a change waiting for a yes from 14.8 s to 20 s,
   * then an agent's question from 23 s to 30 s. Synthetic words only.
   */
  floatingTour?: boolean;
  /**
   * The site's hero (heyghost.app, `site/src/pages/float.astro`): one turn on the clock of the
   * site's sound (`fixtures/floating-site-turn.json`, from site/audio/turn.json), every 24.6 s:
   * the wake at 1.2 s, six places while Ghost thinks, the reply from 6.1 s, a yes waiting from
   * 11.7 s and said at 17.2 s, "Done" at 18.3 s, the goodbye at 21 s.
   */
  floatingSite?: boolean;
  /** The realtime voice chosen (ADR 0063), its key in the vault, a day of use and a check. */
  realtime?: boolean;
  /**
   * A dictation (ADR 0077 as amended 2026-11-25, `mock/dictation.ts`): `loop` every ending in
   * turn, over and over; `listening` or `writing` held; or a short dictation ending that way,
   * every few seconds. On `floating.html` it floats; in the main window, Ghost's conversation shows it.
   */
  dictation?: DictationDesign;
  /**
   * The AI tools already on this computer (ADR 0068): none (today's first run), Claude Code and
   * Cursor with five apps and Ollama running (`found`), or Cursor with a file Ghost can't read.
   */
  otherTools?: "none" | "found" | "malformed" | "claude-plan" | "claude-key" | "claude-signedout" | "claude-unsupported";
}

export const SCENARIOS: Scenario[] = [
  { name: "passive", label: "Passive", description: "Idle, waiting for the wake word. Normal history.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal" },
  { name: "typed", label: "Typing with Ghost", description: "A typed session: started by typing, the mic stays closed, and the name still wakes Ghost.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", typed: true },
  { name: "session", label: "In a session", description: "A live session on the Accounting line with a multi-turn transcript.", daemon: true, phase: "listening", modelsReady: true, session: "accounting", pending: false, configured: true, data: "normal" },
  { name: "pending", label: "Waiting for okay", description: "Ghost proposed closing an issue and is waiting for a yes.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: true, configured: true, data: "normal" },
  { name: "speaking", label: "Speaking", description: "Mid-session, Ghost is talking.", daemon: true, phase: "speaking", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal" },
  { name: "thinking", label: "Thinking", description: "Mid-session, the model is working on a reply.", daemon: true, phase: "thinking", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal" },
  { name: "starting", label: "Starting", description: "The daemon is up and loading its voice models.", daemon: true, phase: "starting", modelsReady: false, session: null, pending: false, configured: true, data: "normal" },
  { name: "disconnected", label: "Not running", description: "ghostd is not running.", daemon: false, phase: "passive", modelsReady: false, session: null, pending: false, configured: true, data: "normal" },
  { name: "firstrun", label: "First run", description: "Installed, no passwords or model set yet.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty" },
  { name: "firstrun-found", label: "First run, tools found", description: "Installed, nothing set; Claude Code and Cursor are on this computer with five apps between them, and Ollama is running.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "found" },
  { name: "firstrun-claude", label: "First run, Claude Code signed in", description: "Installed, nothing set; Claude Code is on this computer and signed in with a Claude plan.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "claude-plan" },
  { name: "firstrun-claude-key", label: "First run, Claude Code with a key", description: "Installed, nothing set; Claude Code is signed in with an API key.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "claude-key" },
  { name: "firstrun-claude-signedout", label: "First run, Claude Code signed out", description: "Installed, nothing set; Claude Code is on this computer and not signed in.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "claude-signedout" },
  { name: "firstrun-claude-old", label: "First run, an old Claude Code", description: "Installed, nothing set; Claude Code is a version without the switches Ghost needs.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "claude-unsupported" },
  { name: "firstrun-malformed", label: "First run, a file Ghost can't read", description: "Installed, nothing set; Cursor is here, and its mcp.json isn't JSON.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: false, data: "empty", otherTools: "malformed" },
  { name: "empty", label: "Empty", description: "Configured, but nothing has happened yet.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "empty" },
  { name: "always", label: "Yes, and don’t ask again", description: "A change waits in Ghost’s conversation with the choice to make it stick (ADR 0070); Settings › Permissions lists two rules set that way.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal" },
  { name: "always-held", label: "A careful rule holds", description: "A change waits in Ghost’s conversation, and an ask rule of yours covers its tool: the card says so instead of offering “don’t ask again”.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal" },
  { name: "always-live", label: "Live change, made to stick", description: "A live session waits for a yes: the conversation's dock and the floating view offer “More choices” on the same card (ADR 0070).", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: true, configured: true, data: "normal" },
  { name: "expiring", label: "Okay running out", description: "A confirm-level change that expires 8 seconds after load.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: true, configured: true, data: "normal", pendingExpiresIn: 8 },
  { name: "reconnecting", label: "Reconnecting", description: "A live session; the daemon drops 1.5 seconds after load and stays away.", daemon: true, phase: "listening", modelsReady: true, session: "accounting", pending: false, configured: true, data: "normal", dropAfterMs: 1500 },
  { name: "phone", label: "On the phone", description: "A live session the paired phone started; the desk can end it.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", origin: "phone", phone: "paired" },
  { name: "thread", label: "A full session", description: "Ghost used apps, handed a turn over, made a change, paused, and an agent asked a question.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "thread" },
  { name: "reaching", label: "Reaching apps", description: "Mid-session, Ghost is working with two apps' calls in flight (held, for pictures).", daemon: true, phase: "thinking", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "reaching" },
  { name: "asked", label: "A question waiting", description: "Mid-session, Accounting asks the operator something with two choices.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "asked" },
  { name: "you", label: "You're speaking", description: "Mid-session, the operator is talking; Ghost hears them.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "you" },
  { name: "cut", label: "Cut off", description: "Ghost starts a long answer; the operator cuts in after two seconds.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "cut" },
  { name: "hold", label: "On hold", description: "The session goes on hold a moment after load (“hang on, Ghost”).", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "hold" },
  { name: "ending", label: "Hanging up", description: "Ghost says goodbye and the session ends.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "ending" },
  { name: "turn-error", label: "A turn failed", description: "The model failed on the last turn.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", story: "error" },
  { name: "notlistening", label: "Not listening", description: "The microphone is closed until the operator turns it back on: no wake, typing still works.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", notListening: true },
  { name: "debugmode", label: "Debug mode on", description: "Debug mode is on with 42 minutes left: the rail's mark, the waiting note, and Settings › Developer's countdown.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", debugAudio: true },
  { name: "pieces", label: "Said in pieces", description: "A live session; one spoken sentence arrives in three pieces with pauses, then Ghost answers.", daemon: true, phase: "listening", modelsReady: true, session: "ghost", pending: false, configured: true, data: "normal", pieces: true },
  { name: "floating", label: "Floating", description: "Ghost floating, the whole sequence, over and over: the wake, your turn, calls, the reply, a yes, a question, goodbye.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", floating: true },
  { name: "floating-tour", label: "Floating, the tour", description: "The README's pictures: one whole turn in 12 s with six places, then a change waiting for a yes, then an agent's question, once.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", floatingTour: true },
  { name: "floating-site", label: "Floating, the site", description: "The site's hero: one turn with six places, a reply, a change waiting for a yes, the yes and the goodbye, on the clock of the site's sound (every 24.6 s).", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", floatingSite: true },
  { name: "dictation", label: "Dictating", description: "A dictation by the key, over and over: listening with the words as they are read, writing it down, then each ending in turn (typed, on the clipboard, nothing heard, stopped).", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "loop" },
  { name: "dictation-listening", label: "Dictating, listening", description: "A dictation held listening: the level and the words so far.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "listening" },
  { name: "dictation-writing", label: "Dictating, writing", description: "A dictation held while Ghost writes it down.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "writing" },
  { name: "dictation-typed", label: "Dictated, typed", description: "A short dictation that Ghost types, every few seconds.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "typed" },
  { name: "dictation-clipboard", label: "Dictated, on the clipboard", description: "A short dictation that couldn't be typed and is on the clipboard, every few seconds.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "clipboard" },
  { name: "dictation-nothing", label: "Dictated, nothing heard", description: "A dictation that heard nothing, every few seconds.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "nothing_heard" },
  { name: "dictation-stopped", label: "Dictation stopped", description: "A dictation stopped by a session opening, every few seconds.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", dictation: "stopped" },
  { name: "realtime", label: "Realtime voice", description: "The operator chose the realtime voice: Settings › Sound shows the provider, today’s spend, the cap and a check.", daemon: true, phase: "passive", modelsReady: true, session: null, pending: false, configured: true, data: "normal", realtime: true },
  { name: "busy", label: "Busy", description: "Months of use: many lines, 200 audit rows, seven apps, one of them not connecting.", daemon: true, phase: "listening", modelsReady: true, session: "legal", pending: false, configured: true, data: "busy" },
];

export function scenarioByName(name: string): Scenario {
  return SCENARIOS.find((s) => s.name === name) ?? SCENARIOS[0];
}

/** ISO time `minutes` ago (fractions allowed). Fixtures use it so relative times stay fresh. */
export function ago(minutes: number): string {
  return new Date(Date.now() - minutes * 60_000).toISOString();
}

/** A stable pseudo-random generator so busy fixtures are identical on every load. */
export function seeded(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

export function hex(n: number, rand: () => number): string {
  let out = "";
  for (let i = 0; i < n; i++) out += Math.floor(rand() * 16).toString(16);
  return out;
}
