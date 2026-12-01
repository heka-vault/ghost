/**
 * The day's model: what needs the operator, what happened, and what is happening, from the
 * daemon's own records (the waiting list, the audit, the runs, the questions). Pure functions,
 * so the screen, the rail and the tests read the same day the same way.
 *
 * Every line here is text from the operator's own Ghost, but titles, answers and summaries can
 * carry an outside system's words: they are shown as text, never as markup.
 */
import { plainSummary } from "../../ui/always";
import type { AppView, AuditEntry, ModelCheckView, QuestionView, ScheduleRunInfo, WaitingItemView } from "@ghost/client-ts";

// ---------------------------------------------------------------- what needs you

/** What the operator does about an open item: decide a change, answer a question, or know it. */
export type NeedKind = "decide" | "answer" | "know";

/** The kind of an open item, or null when it is not open (heard, or put off until later). */
export function needKind(i: WaitingItemView, now: number = Date.now()): NeedKind | null {
  if (i.state === "acknowledged") return null;
  if (i.state === "snoozed" && i.snoozed_until && Date.parse(i.snoozed_until) > now) return null;
  if (i.change) return "decide";
  if (i.question) return i.question.state === "open" ? "answer" : null;
  return "know";
}

export interface Needs {
  decide: WaitingItemView[];
  answer: WaitingItemView[];
  know: WaitingItemView[];
}

/** The open items by what the operator does about them, oldest decision first, newest news first. */
export function needsOf(items: WaitingItemView[], now: number = Date.now()): Needs {
  const out: Needs = { decide: [], answer: [], know: [] };
  for (const i of items) {
    const k = needKind(i, now);
    if (k) out[k].push(i);
  }
  // A decision and a question age toward their expiry: the one that runs out first leads.
  const expiry = (i: WaitingItemView) => Date.parse(i.change?.expires_at ?? i.question?.expires_at ?? "") || Infinity;
  out.decide.sort((a, b) => expiry(a) - expiry(b));
  out.answer.sort((a, b) => expiry(a) - expiry(b));
  out.know.sort((a, b) => b.first_seen.localeCompare(a.first_seen));
  return out;
}

/** The change's words without the waiting list's prefix: “On ghost#17: close the issue.” */
export function needLine(i: WaitingItemView): string {
  if (i.change) return i.change.summary || i.title.replace(/^Waiting for your yes: /, "");
  if (i.question) return i.question.question;
  return i.title;
}

// ---------------------------------------------------------------- the day

/** Midnight to midnight, local time, for the day that holds `day`. */
export function dayBounds(day: Date): { start: number; end: number } {
  const s = new Date(day);
  s.setHours(0, 0, 0, 0);
  const e = new Date(s);
  e.setDate(e.getDate() + 1);
  return { start: s.getTime(), end: e.getTime() };
}

// ---------------------------------------------------------------- the timeline

/** One moment on the timeline. Kinds map to one mark each (docs/design-system.md, The timeline). */
export type MomentKind = "change" | "run" | "watch" | "question" | "answer" | "note";
export type MomentTone = "ok" | "failed" | "running" | "quiet" | "neutral";

export interface Moment {
  id: string;
  kind: MomentKind;
  /** ISO time the moment happened (a run: when it started). */
  at: string;
  /** A run's end, when it has ended. */
  ends?: string | null;
  /** The agent it belongs to (slug), when one. */
  agent: string | null;
  title: string;
  /** A second line: what a run answered, the comment on a change, a question's detail. */
  detail?: string | null;
  tone: MomentTone;
  /** A run's work: model calls and tool calls. */
  calls?: { model: number; tool: number };
  link?: string | null;
  /** A cluster's members, newest first. */
  children?: Moment[];
  /** Mono detail: the operation, the watch's name, the run's source. */
  mono?: string | null;
}

export interface DayRecords {
  audit: AuditEntry[];
  runs: ScheduleRunInfo[];
  waiting: WaitingItemView[];
  questions: QuestionView[];
}

const SILENT = "[SILENT]";
const DONE_RUN = new Set(["ok", "unchanged"]);
const FAILED_RUN = new Set(["failed", "timed_out", "interrupted", "missed"]);

/** A run's tone: going, ended well, ended with nothing to say, or ended badly. */
export function runTone(status: string): MomentTone {
  if (status === "running" || status === "queued") return "running";
  if (status === "unchanged" || status === "cancelled") return "quiet";
  if (FAILED_RUN.has(status)) return "failed";
  return DONE_RUN.has(status) ? "ok" : "neutral";
}

/** What a run answered, in words: “[SILENT]” and an unchanged check say nothing new. */
export function runAnswer(r: ScheduleRunInfo): string | null {
  if (r.error) return r.error;
  if (r.status === "unchanged") return "Nothing had changed since the last look, so it didn’t need the model.";
  if (!r.answer || r.answer.trim() === SILENT) return r.status === "ok" ? "Nothing to report." : null;
  return r.answer;
}

/** Why a run started, in a few words: its schedule, a watch, or the operator. */
export function runReason(r: ScheduleRunInfo): string {
  if (r.source.startsWith("watch:")) return "for a watch";
  if (r.source === "run_now") return "when asked";
  return "on its schedule";
}

/** A change's summary as a row says it: what was done first, the target behind the row (`plainSummary`). */
export const plainChange = plainSummary;

/** The agent behind an audit entry: the conversation it was made in, Ghost when none. */
function auditAgent(a: AuditEntry): string {
  return a.conversation || "ghost";
}

const inDay = (iso: string | null | undefined, b: { start: number; end: number }) => {
  if (!iso) return false;
  const t = Date.parse(iso);
  return t >= b.start && t < b.end;
};

/**
 * The day's moments, newest first: every change Ghost or an agent made or tried (not the one
 * still waiting, which is in Decide), every run, everything a watch or webhook found, the
 * questions asked and answered, and what outside tools and apps said.
 */
export function momentsOf(r: DayRecords, day: Date): Moment[] {
  const b = dayBounds(day);
  const out: Moment[] = [];
  for (const a of r.audit) {
    if (a.status === "pending" || !inDay(a.created_at, b)) continue;
    const tone: MomentTone = a.status === "executed" ? "ok" : a.status === "failed" ? "failed" : "quiet";
    const plain = plainChange(a.summary);
    out.push({ id: `c-${a.id}`, kind: "change", at: a.created_at, agent: auditAgent(a), title: plain.what, tone, mono: [plain.on, `${a.source}.${a.operation}`].filter(Boolean).join(" · "), detail: tone === "quiet" ? changeAside(a.status) : null });
  }
  for (const run of r.runs) {
    const at = run.started_at ?? run.scheduled_for;
    if (!inDay(at, b)) continue;
    out.push({
      id: `r-${run.id}`,
      kind: "run",
      at,
      ends: run.finished_at ?? null,
      agent: run.agent,
      title: run.name,
      detail: runAnswer(run),
      tone: runTone(run.status),
      calls: { model: run.model_calls, tool: run.tool_calls },
      mono: runReason(run),
    });
  }
  for (const i of r.waiting) {
    if (!inDay(i.first_seen, b) || i.change || i.question) continue;
    const [kind, rest] = i.source.includes(":") ? i.source.split(/:(.*)/s, 2) : [i.source, ""];
    // A run's answer is the run itself on the timeline.
    if (kind === "agent") continue;
    const watch = kind === "watch" || kind === "hook";
    out.push({ id: `w-${i.key}`, kind: watch ? "watch" : "note", at: i.first_seen, agent: null, title: i.title, tone: "neutral", link: i.link, mono: watch ? `${kind === "hook" ? "webhook" : "watch"} ${rest}` : kind === "client" ? `outside tool ${rest}` : kind === "app" ? `app ${rest}` : null });
  }
  for (const q of r.questions) {
    if (q.kind !== "question") continue;
    if (inDay(q.asked_at, b)) out.push({ id: `q-${q.key}`, kind: "question", at: q.asked_at, agent: q.source.startsWith("agent:") ? q.source.slice(6).split(":")[0] : null, title: q.question, mono: q.asked_by, tone: q.state === "open" ? "running" : "neutral" });
    if (q.answered_at && inDay(q.answered_at, b)) {
      const said = q.answer ?? q.choice;
      out.push({ id: `a-${q.key}`, kind: "answer", at: q.answered_at, agent: null, title: said ? `You answered ${q.asked_by}: ${said}` : `You declined ${q.asked_by}’s question`, tone: "ok", mono: q.answered_via ? `by ${q.answered_via}` : null });
    }
  }
  return out.sort((x, y) => y.at.localeCompare(x.at) || x.id.localeCompare(y.id));
}

function changeAside(status: string): string {
  if (status === "cancelled" || status === "canceled") return "You said no; nothing changed.";
  if (status === "expired") return "Nobody answered in time; Ghost left it alone.";
  if (status === "stale") return "It had changed first; Ghost left it alone.";
  return "";
}

/**
 * Folds a run of changes by one agent, each within `gapMin` minutes of the next, into one
 * moment (“Legal made 3 changes”), so a busy agent reads as one thing it did, opened to each.
 */
export function cluster(moments: Moment[], gapMin = 20): Moment[] {
  const out: Moment[] = [];
  let group: Moment[] = [];
  const flush = () => {
    if (group.length >= 3) {
      const failed = group.filter((m) => m.tone === "failed").length;
      out.push({
        id: `g-${group[0].id}`,
        kind: "change",
        at: group[0].at,
        ends: group[group.length - 1].at,
        agent: group[0].agent,
        title: `${group.length} changes`,
        detail: failed ? `${failed} didn’t go through` : null,
        tone: failed ? "failed" : "ok",
        children: group,
      });
    } else out.push(...group);
    group = [];
  };
  for (const m of moments) {
    const last = group[group.length - 1];
    const joins = m.kind === "change" && last && last.agent === m.agent && Date.parse(last.at) - Date.parse(m.at) <= gapMin * 60_000;
    if (!joins) flush();
    if (m.kind === "change") group.push(m);
    else out.push(m);
  }
  flush();
  return out;
}

// ---------------------------------------------------------------- what Ghost can do

export interface Reach {
  apps: number;
  tools: number;
  /** Apps that are not connected right now (signed out, failed). */
  down: number;
}

/** The apps Ghost can reach right now, and their tools. */
export function reachOf(apps: AppView[]): Reach {
  const up = apps.filter((a) => a.state === "connected");
  return { apps: up.length, tools: up.reduce((n, a) => n + a.actions.length, 0), down: apps.filter((a) => a.state === "failed" || a.state === "needs_sign_in").length };
}

/** Elapsed since an ISO time, as a clock: “1:12”, “14:03”, “1:02:07”. */
export function clock(fromIso: string, now: number = Date.now()): string {
  const s = Math.max(0, Math.floor((now - Date.parse(fromIso)) / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}

/** A finished run's length: “40 s”, “3 min”. */
export function took(startIso: string, endIso: string): string {
  const s = Math.max(0, Math.round((Date.parse(endIso) - Date.parse(startIso)) / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.round(s / 60);
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
}

// ---------------------------------------------------------------- a moment in words

function answeredVia(mono: string | null | undefined): string {
  const via = mono?.replace(/^by /, "") ?? "";
  return ({ desktop: "on the desktop", phone: "on your phone", voice: "by voice" } as Record<string, string>)[via] ?? "";
}

/** A moment as a sentence: who, what they did, and a quiet meta part. */
export function rowSentence(m: Moment, who: string | null): { verb: string; what: string; meta: string } {
  switch (m.kind) {
    case "change":
      if (m.children) return { verb: m.tone === "failed" ? "tried" : "made", what: m.title, meta: m.detail ?? "" };
      return { verb: m.tone === "failed" ? "couldn’t:" : m.tone === "quiet" ? "left alone:" : "", what: m.title, meta: m.tone === "failed" ? "failed" : m.detail ?? "" };
    case "run": {
      const length = m.ends ? took(m.at, m.ends) : m.tone === "running" ? "running" : "";
      const calls = m.calls && m.calls.tool + m.calls.model > 0 ? `${m.calls.tool} tool ${m.calls.tool === 1 ? "call" : "calls"}` : "no model needed";
      const verb = m.tone === "failed" ? "couldn’t finish" : m.tone === "running" ? "is running" : "ran";
      return { verb, what: m.title, meta: [m.mono, length, calls].filter(Boolean).join(" · ") };
    }
    // The watch's or the tool's own name is behind the row's disclosure (`mono`), never in the line.
    case "watch":
      return { verb: "", what: m.title, meta: m.mono?.startsWith("webhook") ? "from a webhook" : "a watch found it" };
    case "question":
      return { verb: who ? "asked:" : `${m.mono ?? "Someone"} asked:`, what: m.title, meta: m.tone === "running" ? "waiting for you" : "" };
    case "answer":
      return { verb: "", what: m.title, meta: answeredVia(m.mono) };
    default:
      return { verb: who ? "said" : "", what: m.title, meta: m.mono?.startsWith("outside tool") ? "from an outside tool" : m.mono?.startsWith("app") ? "from an app" : "" };
  }
}
