/**
 * An in-memory ghostd: every route the client uses, plus the event stream. Mutations
 * update this state and emit the same events the real daemon would, so screens behave
 * as they will against the real thing. Foundation-owned; data lives in fixtures/.
 */
import { parseLook, wordEnds } from "@ghost/ui";

import { speechEnvelope } from "../../ui/VoiceWave";
import siteTurnJson from "./fixtures/floating-site-turn.json";
import type {
  Ack,
  AlwaysResult,
  PermissionChoiceView,
  ActivityView,
  CallPreview,
  QuestionView,
  AppConnect,
  AppConnectResult,
  AppView,
  AuditEntry,
  CatalogEntryView,
  CatalogPage,
  ClientsView,
  ClientView,
  ConversationDetail,
  ConversationView,
  DevicesView,
  GhostEvent,
  ModelDraft,
  ModelsView,
  SpeechModelsView,
  OutcomeView,
  OutputInfo,
  PendingProposal,
  PermissionsUpdate,
  PermissionsView,
  PhonePairing,
  PhoneView,
  PolicyUpdate,
  PolicyView,
  RulesView,
  SettingsUpdate,
  SettingsView,
  PasswordImportResult,
  PasswordResult,
  PasswordsView,
  SkillInfo,
  SkillPreview,
  SkillSearchPage,
  SkillUpdateView,
  SourceInfo,
  Status,
  Turn,
  VoiceInfo,
  WaitingItemView,
  WatchingView,
} from "@ghost/client-ts";
import { pairLink } from "@ghost/client-ts";

import { DESKTOP_BUILD, DESKTOP_VERSION } from "../../app/version";
import { HttpError } from "./errors";
import { type HearDesign, MockHear } from "./hear";
import { MockDictation } from "./dictation";
import { MockReports } from "./reports";
import { uninstallView } from "./uninstall";
import { MockDeveloper } from "./developer";
import { MockLive, type MeterRoom } from "./live";
import { MockWakeTakes } from "./wakeTakes";
import { isConnectionKey, isModelOnly, MockModel } from "./model";
import { MockOtherTools } from "./otherTools";
import { MockSubscriptions } from "./subscriptions";
import { MockSchedules, askedSchedule } from "./schedules";
import { type AppFixture, type CatalogSeed, DEFAULT_LIMITS, GENERIC_TOOLS, TOOLS_BY_CATALOG, githubDeviceSignIn, gmailNeedsClient, needsClientSentence } from "./fixtures/apps";
import type { AgentRecord } from "./fixtures/conversations";
import { CONFIG_DIR } from "./fixtures/folder";
import type { Fixtures } from "./fixtures";
import { renderPolicy } from "./fixtures/policy";
import { PROVIDER_ONLY } from "./fixtures/settings";
import { LONG_REPLY, type SessionFixture } from "./fixtures/session";
import { sourceOf } from "./fixtures/sources";
import { alwaysOffer, choiceSentence, choicesFor, scopeWords } from "./always";
import { AUTONOMY, LISTS, conditionalFor, levelOf, parseRule, readPolicyText, ruleText, withRule } from "./permissions";
import { type CatalogSkill, GHOST_SKILLS_DIR, SKILL_CATALOG, type SkillFixture, missingOf } from "./fixtures/skills";
import { MockMemory, type MemoryDesign } from "./memory";
import { MockReach } from "./reach";
import { MockRealtime } from "./realtime";
import { ago, hex, type Scenario, seeded } from "./scenarios";

export { HttpError };

type Listener = (e: GhostEvent | Status) => void;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const rand = seeded(Date.now() & 0xffff);
const newId = () => hex(32, rand);
const now = () => new Date().toISOString();

/**
 * The steps the gate records for a write, worded as the gate's own describe() does: "closed the issue", "comment: …", "labels: …". A comment carried in the summary
 * ("…, with a comment: “…”") becomes its own step.
 */
function stepsOf(operation: string, summary: string): string[] {
  const comment = /with a comment:\s*[“"]?([\s\S]*?)[”"]?\.?$/.exec(summary)?.[1]?.trim();
  const main: Record<string, string | null> = { close: "closed the issue", reopen: "open the issue", comment: null, approve: "approve", request_changes: "request_changes", set_labels: "set_labels" };
  // The comment lands first, then the state change, as the declaration orders its steps.
  const steps: string[] = [];
  if (comment) steps.push(`comment: ${comment}`);
  const last = operation in main ? main[operation] : operation;
  if (last) steps.push(last);
  return steps.length ? steps : [operation];
}

/** “ghost-mock/app#151” as Ghost says it: “app 151”. */
function shortName(target: string): string {
  return target.replace("ghost-mock/", "").replace("#", " ");
}

/**
 * The script's canned proposal, aimed at the issue the operator typed: “close 151 as a
 * duplicate of 148” proposes ghost-mock/app#151 (infra when the text says so), so the pending
 * card, the audit row and Ghost's reply all name the same issue. No number: the script's own.
 */
function aimAt<T extends { target: string; summary: string }>(p: T, text: string): T {
  const n = /(?:#|\b)(\d{1,6})\b/.exec(text);
  if (!n) return p;
  const repo = /\binfra\b/i.test(text) ? "ghost-mock/infra" : "ghost-mock/app";
  const target = `${repo}#${n[1]}`;
  return { ...p, target, summary: p.summary.split(p.target).join(target) };
}

/** The gate's summary after the write, in the past tense the real rows use ("closed the issue"). */
function doneSummary(summary: string): string {
  return summary.replace(/: close the issue/, ": closed the issue").replace(/: reopen the issue/, ": reopened the issue").replace(/: approve\b/, ": approved");
}

const slugOf = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

/** Another commit than this window's: what a make deploy or the package was built from. */
const MOCK_COMMIT = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
/** A dev daemon runs from the same checkout as this window, so at its commit (vite.config.ts). */
const CHECKOUT_COMMIT = DESKTOP_BUILD.commit ?? MOCK_COMMIT;

/** The status's version and build for ?build= (MockOptions.build). `deploy` and `release` are
 *  this window's version at another commit, so General's notice says the builds differ. */
function mockBuild(kind: MockOptions["build"]): Pick<Status, "version" | "build"> {
  switch (kind) {
    case "dirty":
      return { version: DESKTOP_VERSION, build: { kind: "dev", commit: CHECKOUT_COMMIT, dirty: true, launcher: "make-dev" } };
    case "start":
      return { version: DESKTOP_VERSION, build: { kind: "dev", commit: CHECKOUT_COMMIT, dirty: false, launcher: "make-start" } };
    case "checkout":
      return { version: DESKTOP_VERSION, build: { kind: "dev", commit: CHECKOUT_COMMIT, dirty: false, launcher: null } };
    case "deploy":
      return { version: DESKTOP_VERSION, build: { kind: "deploy", commit: MOCK_COMMIT, dirty: false } };
    case "release":
      return { version: DESKTOP_VERSION, build: { kind: "release", commit: MOCK_COMMIT, dirty: false } };
    case "behind":
      return { version: "2026.9.4", build: { kind: "deploy", commit: "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432", dirty: false } };
    default:
      return { version: DESKTOP_VERSION, build: { kind: "dev", commit: CHECKOUT_COMMIT, dirty: false, launcher: "make-dev" } };
  }
}

/** The site's turn with sound (site/audio/turn.json, rendered): the floating-site loop's clock. */
export interface SiteTurn {
  loop_ms: number;
  wake: number;
  think: number[];
  sleep: number;
  lines: { id: string; who: "you" | "ghost"; text: string; at: number; ms: number }[];
  voice: { window_ms: number; levels: number[] };
}
export const SITE_TURN = siteTurnJson as SiteTurn;

export interface MockOptions {
  /** Called as the `floating-site` loop starts each turn (the site keeps its sound in step). */
  onSiteLoop?: () => void;
  /**
   * The catalog (?catalog=…): `slow`, the first copy takes 4 seconds (as on a first run);
   * `problem`, the copy is three days old and the refresh failed; `empty`, the first copy
   * hasn't arrived yet and doesn't for 8 seconds. First run is `slow` without asking.
   */
  catalog?: "slow" | "problem" | "empty" | null;
  /** Sign-ins that need the person's own client (?signin=client, ADR 0076). */
  signIn?: "client" | null;
  /** The skills catalog (?skillsearch=down, #35): skills.sh doesn't answer, so a search says so. */
  skillSearch?: "down" | null;
  /** The phone pairs this many ms after a code is issued (?phone=pairs). 0: it never does. */
  pairsAfterMs?: number;
  /** How long a pairing code lasts, in seconds (?phone=expires makes it short). The real one: 120. */
  codeTtlSecs?: number;
  /**
   * What the daemon says it is (?build=…, docs/releasing.md): `dev` (default) a checkout at
   * this window's version that make dev started, `dirty` the same with uncommitted changes,
   * `start` one make start started, `checkout` one started some other way (no launcher),
   * `deploy` a make deploy runtime, `release` the .deb, `behind` a deploy of last month's
   * version, so the window and Ghost differ.
   */
  build?: "dev" | "dirty" | "start" | "checkout" | "deploy" | "release" | "behind" | null;
  /**
   * Ghost's vault (?vault=…, ADR 0036): `locked`, the keyring is locked (Unlock opens it after a
   * moment); `import`, plaintext files wait to be imported in any scenario; `broken`, the key in the
   * keyring doesn't open the vault.
   */
  vault?: "locked" | "import" | "broken" | null;
  /**
   * The Hearing test's recorder (?hear=…, ADR 0042): `recording` a held take going when it
   * opens, `countdown` a take across the room counting down, `check` a check with a cut-off
   * waiting, `problem` a take that couldn't be checked, `scoring` a run being scored.
   */
  hear?: HearDesign;
  /** Developer's microphone meter (?meter=…, ADR 0073 as amended): the synthetic room it plays. */
  meterRoom?: MeterRoom | null;
  /** Developer's memory (?memory=…, #196): `empty` no samples or models yet, `noheap` off glibc. */
  memory?: MemoryDesign | null;
}

export class MockDaemon {
  readonly scenario: Scenario;
  private bootedAt = Date.now();
  private listeners = new Set<Listener>();
  private status: Status;
  private turns: Turn[];
  private pending: PendingProposal | null;
  private agents = new Map<string, AgentRecord>();
  /** Ghost's folder (ADR 0035): AGENTS.md, what Ghost made in out/, what it watches. */
  private rules: RulesView;
  private outputs: OutputInfo[];
  private watching: WatchingView;
  /** The apps in apps.json (GET /apps, ADR 0034) and the registry copy to connect more from (GET /catalog). */
  private apps: AppFixture[];
  private catalog: CatalogSeed[];
  /** Ghost's own sources; each connected app adds one when GET /sources answers. */
  private sources: SourceInfo[];
  private policy: PolicyView;
  /** The rules set from a decision on the card (ADR 0070). */
  private choices: PermissionChoiceView[] = [];
  private audit: AuditEntry[];
  private settings: SettingsView;
  /** Ghost's vault (ADR 0036): names and metadata; the mock never keeps a value either. */
  private passwords: PasswordsView;
  /** The model connection (ADR 0037), resolved from the settings above. */
  private model = new MockModel(
    () => this.settings,
    // Its password is the vault's, like every other (ADR 0036).
    (name) => this.passwords.vault.state === "open" && !!this.passwords.passwords.find((x) => x.name === name)?.set,
    (name) => this.keepPasswords([name], "Jev, and the model when it goes through OpenRouter"),
    () => this.passwords.vault.state === "open",
  );
  /** The realtime voice (ADR 0063), resolved from the settings above. */
  private realtime = new MockRealtime(
    () => this.settings,
    (name) => this.passwords.vault.state === "open" && !!this.passwords.passwords.find((x) => x.name === name)?.set,
    false,
  );
  private devices: DevicesView;
  private models: ModelsView;
  /** When the mock's speech download began (ADR 0066): it takes eight seconds. */
  private speechStarted: number | null = null;
  /** The first run's moment is armed (`PUT /first-meeting`, ADR 0059 as amended 2026-11-14). */
  private firstMeeting = false;
  private voices: VoiceInfo[];
  private phone: PhoneView;
  private pairing: PhonePairing | null = null;
  /** The outside tools connected to Ghost (ADR 0048). */
  private clients: ClientView[];
  private options: MockOptions;
  /** The SKILL.md folders Ghost reads (ADR 0023): Ghost's own and the operator's. */
  private skills: SkillFixture[];
  private script: SessionFixture;
  /** What needs the operator (ADR 0029). */
  private waitingItems: WaitingItemView[];
  private timers = new Set<ReturnType<typeof setTimeout>>();
  /** The live session's activity so far (ADR 0055), replayed to each new subscriber. */
  private activity: ActivityView[] = [];
  /** What each call returned, as `GET /calls/{id}` answers (ADR 0058). */
  private callResults = new Map<string, CallPreview>();
  /** The live session's replies, numbered as the daemon's TTS stage numbers them (ADR 0058). */
  private replyNo = -1;
  /** Questions agents asked (ADR 0051). */
  private questions: QuestionView[] = [];
  /** A story plays once, on the first subscriber. */
  private storyPlayed = false;
  /** The Hearing test (ADR 0042): the recorder, its takes, sessions and runs. */
  private hear: MockHear;
  private wakeTakes = new MockWakeTakes();
  private reports = new MockReports();
  /** Settings › Developer (ADR 0073, ADR 0074): the switches, debug mode, the report. */
  private developer: MockDeveloper;
  /** Developer's live views: the meter and the turns' timings, synthetic. */
  private devLive: MockLive;
  /** What the agents do on their own (ADR 0047): the schedules and their runs. */
  private schedules: MockSchedules;
  /** The AI tools already on this computer (ADR 0068), from the scenario. */
  private otherTools: MockOtherTools;
  /** Each call an agent made, as counts and sizes (ADR 0060). */
  private reach: MockReach;
  /** Developer's memory (#196): made up, the parts adding up as the daemon's do. */
  private memory: MockMemory;
  /** The dictation key and a dictation's live view (ADR 0077 as amended 2026-11-25). */
  private dictation: MockDictation;
  /** The operator's own subscriptions (ADR 0078): their programs, installs and sign-ins. */
  private subscriptions!: MockSubscriptions;
  private reachTimer: ReturnType<typeof setInterval> | null = null;

  constructor(scenario: Scenario, f: Fixtures, options: MockOptions = {}) {
    this.scenario = scenario;
    this.developer = new MockDeveloper(
      !!scenario.debugAudio || (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("debug") === "on"),
      () => this.pushStatus({ debug_audio: this.developer.mark() }),
    );
    this.memory = new MockMemory(options.memory ?? null);
    this.devLive = new MockLive(options.meterRoom ?? "quiet", (e) => this.emit(e), () => this.status);
    this.dictation = new MockDictation(
      (e) => this.emit(e),
      typeof window !== "undefined" ? new URLSearchParams(window.location.search) : new URLSearchParams(),
      scenario.dictation ?? null,
      () => this.passwords?.vault.state === "open" && !!this.passwords.passwords.find((x) => x.name === "OPENROUTER_API_KEY")?.set,
    );
    this.phone = f.settings.phone;
    const hoursAgo = (h: number) => new Date(Date.now() - h * 3600_000).toISOString();
    const cursor: ClientView = { name: "cursor", title: "Cursor", created_at: hoursAgo(24 * 3), last_used_at: null };
    this.clients =
      scenario.data === "empty"
        ? []
        : [{ name: "claude-code", title: "Claude Code", created_at: hoursAgo(24 * 12), last_used_at: hoursAgo(0.2) }, ...(scenario.data === "busy" ? [cursor] : [])];
    this.options = options;
    this.script = f.session;
    this.turns = f.session.turns;
    // The sentence it plays is a turn of its own: the session waits after Ghost's last reply.
    if (scenario.pieces) while (this.turns.length && this.turns[this.turns.length - 1].role === "user") this.turns = this.turns.slice(0, -1);
    this.pending = f.session.pending;
    for (const l of f.conversations.agents) this.agents.set(l.detail.slug, l);
    // `&agents=<n>`: that many hired agents besides Ghost, for the rail's cap (2026-11-14): the
    // fixture's first n, or more made up after them, a day apart, the later ones used more lately.
    const many = typeof window !== "undefined" ? Number(new URLSearchParams(window.location.search).get("agents") ?? NaN) : NaN;
    if (Number.isFinite(many) && many >= 0) {
      const hired = [...this.agents.values()].filter((l) => !l.detail.is_ghost && !l.detail.retired_at);
      hired.slice(many).forEach((l) => this.agents.delete(l.detail.slug));
      const NAMES = ["Brand", "Hiring", "Ops", "Support", "Research", "Billing", "Design", "Docs", "Sales", "Security", "Data", "Mobile", "Growth", "Travel", "Inbox"];
      for (let i = hired.length; i < many; i++) {
        const name = NAMES[(i - hired.length) % NAMES.length] + (i - hired.length >= NAMES.length ? ` ${i}` : "");
        const slug = name.toLowerCase().replace(/\s+/g, "-");
        const base = hired[0]?.detail ?? [...this.agents.values()][0].detail;
        this.agents.set(slug, { detail: { ...base, id: newId(), slug, name, aliases: [], is_ghost: false, active: false, look: null, retired_at: null, created_at: ago(60 * 24 * (40 - i)), last_active_at: i % 3 ? ago(60 * (many - i)) : null }, turns: [], compactions: [] });
      }
    }
    this.rules = f.rules;
    this.outputs = f.outputs;
    this.watching = f.watching;
    this.voices = f.conversations.voices;
    this.apps = f.apps;
    if (options.signIn === "client") this.apps = [...this.apps.filter((a) => a.view.name !== "github"), githubDeviceSignIn(), gmailNeedsClient()];
    this.catalog = f.catalog;
    this.sources = f.sources;
    this.policy = f.policy;
    // ADR 0070: `always` has rules set from decisions; `always-held` an ask rule that holds an allow back.
    this.choices = choicesFor(scenario.name);
    if (this.choices.length || scenario.name === "always-held") {
      const p = { ...this.policy.permissions };
      for (const c of this.choices) if (!p[c.choice].includes(c.rule)) p[c.choice] = [...p[c.choice], c.rule];
      if (scenario.name === "always-held") p.ask = [...p.ask, "github.close"];
      this.policy = { ...this.policy, permissions: p, text: renderPolicy(p, this.policy.routes) };
    }
    this.audit = [...f.session.audit, ...f.audit];
    this.activity = f.session.activity;
    for (const [id, p] of Object.entries(f.session.results)) this.callResults.set(id, { ...p, id, session_id: f.session.sessionId ?? "" });
    this.questions = f.session.questions;
    this.settings = f.settings.settings;
    // ?subs=in-use: Claude Code is Ghost's model (ADR 0078), with &llmmodel and &llmfast for its two models.
    const q = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : new URLSearchParams();
    if (q.get("subs") === "in-use") {
      const values: Record<string, string> = { ...this.settings.values, GHOST_LLM_PROVIDER: "claude-code" };
      for (const k of ["GHOST_LLM_ENDPOINT", "GHOST_LLM_PROTOCOL", "GHOST_LLM_BASE_URL", "GHOST_LLM_PASSWORD"]) delete values[k];
      if (q.get("llmmodel")) values.GHOST_LLM_MODEL = q.get("llmmodel") ?? "";
      else delete values.GHOST_LLM_MODEL;
      if (q.get("llmfast")) values.GHOST_LLM_FAST_MODEL = q.get("llmfast") ?? "";
      this.settings = { ...this.settings, values };
    }
    this.subscriptions = new MockSubscriptions(
      typeof window !== "undefined" ? new URLSearchParams(window.location.search) : new URLSearchParams(),
      () => (this.settings.values.GHOST_LLM_PROVIDER ?? "").trim(),
      (provider) => {
        for (const k of ["GHOST_LLM_MODEL", "GHOST_LLM_PROTOCOL", "GHOST_LLM_BASE_URL", "GHOST_LLM_PASSWORD", "GHOST_LLM_HEADERS", "GHOST_LLM_TIMEOUT_SECS"]) delete this.settings.values[k];
        this.settings.values.GHOST_LLM_PROVIDER = provider;
      },
    );
    this.passwords = structuredClone(f.settings.passwords);
    if (options.vault === "locked") this.passwords.vault = { ...this.passwords.vault, state: "locked", problem: "Your keyring is locked" };
    if (options.vault === "broken")
      this.passwords.vault = { ...this.passwords.vault, state: "broken", problem: "the key in your keyring doesn’t open this vault" };
    if (options.vault === "import" && !this.passwords.importable?.length)
      this.passwords.importable = [
        { kind: "file", path: "~/.config/ghost/env" },
        { kind: "file", path: "~/.config/ghost/apps.env" },
      ];
    this.devices = f.settings.devices;
    // `&mic=none`: a computer with no microphone at all (the first run's typed moment).
    if (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("mic") === "none")
      this.devices = { ...this.devices, microphone: null, devices: this.devices.devices.map((d) => ({ ...d, max_input_channels: 0, is_default_input: false })) };
    // `&mic=deaf`: the microphone stopped hearing well (ADR 0064): its note, with Repair.
    if (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("mic") === "deaf" && this.devices.microphone)
      this.devices = { ...this.devices, microphone: { ...this.devices.microphone, problem: "Loud speech has read as nothing four times in the last ten minutes: the microphone may have stopped passing sound." } };
    // `&mic=headset`: a headset, so nothing of Ghost's voice comes back (no echo line on the wake beat).
    if (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("mic") === "headset" && this.devices.microphone)
      this.devices = {
        ...this.devices,
        microphone: { ...this.devices.microphone, case: "headset", summary: "Ghost listens to your headset’s microphone; its voice plays in your ears, so it can’t hear itself.", session_input: "alsa_input.usb-Jabra_Evolve2_65-00.mono-fallback", wake_input: "alsa_input.usb-Jabra_Evolve2_65-00.mono-fallback" },
      };
    this.models = f.settings.models;
    // `floating.html?…&first=1&heyghost=<ms>`: the first run's moment on the floating page alone
    // (no wizard to arm it): armed from the start.
    if (typeof window !== "undefined") {
      const q = new URLSearchParams(window.location.search);
      if (q.get("first") === "1" && q.get("heyghost")) {
        this.firstMeeting = true;
        queueMicrotask(() => this.planHeyGhost());
      }
    }
    // `&speech=fetching`: Ghost's ears already downloading (40 s into three minutes).
    if (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("speech") === "fetching") {
      this.speechStarted = Date.now() - 40_000;
      this.models = { ...this.models, ready: false };
    }
    // `&speech=following`: a terminal's download under way, so the ears aren't here yet either.
    if (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("speech") === "following") this.models = { ...this.models, ready: false };
    this.skills = f.skills;
    this.waitingItems = f.waiting;
    // The daemon's own item while the keyring is locked (ghostd::passwords::problems).
    if (options.vault === "locked") {
      const at = new Date().toISOString();
      this.waitingItems = [
        { key: "passwords:locked", source: "ghost", title: "Unlock your keyring so Ghost can read its passwords", state: "new", first_seen: at, changed_at: at, age_secs: 0, place: "passwords" },
        ...this.waitingItems,
      ];
    }
    const debugMark = this.developer.mark();
    if (debugMark?.until) {
      const at = new Date().toISOString();
      const ends = new Date(debugMark.until).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
      this.waitingItems = [
        { key: "debug:audio", source: "ghost", title: `Debug mode is on: Ghost is logging what it hears and its audio decisions on this computer until ${ends}. Turn it off on Settings › Developer.`, state: "new", first_seen: at, changed_at: at, age_secs: 0, place: "developer" },
        ...this.waitingItems,
      ];
    }
    this.status = {
      phase: scenario.phase,
      session_id: f.session.sessionId,
      models_ready: scenario.modelsReady,
      uptime_secs: 0,
      ...mockBuild(options.build ?? null),
      api_version: "1",
      // `&wake=detector`: the trained detector is the wake, so wake takes are kept (ADR 0065).
      wake_mode: typeof window !== "undefined" && new URLSearchParams(window.location.search).get("wake") === "detector" ? "onnx" : "transcript",
      apps: f.apps.filter((a) => a.view.state === "connected").map((a) => a.view.name),
      pending: this.pending,
      conversation: scenario.session,
      session_origin: scenario.session ? (scenario.origin ?? "desk") : null,
      session_typed: !!scenario.session && !!scenario.typed,
      ending: false,
      waiting: this.waitingItems.filter((i) => i.state === "new" || i.state === "delivered").length,
      not_listening: scenario.notListening === undefined ? null : { until: scenario.notListening === true ? null : new Date(Date.now() + scenario.notListening * 60_000).toISOString() },
      debug_audio: this.developer.mark(),
    };
    if (this.pending && scenario.pendingExpiresIn) {
      const secs = scenario.pendingExpiresIn;
      this.pending = { ...this.pending, expires_in_secs: secs, expires_at: new Date(Date.now() + secs * 1000).toISOString() };
      this.scheduleExpiry(this.pending);
    }
    if (this.pending) {
      this.audit.unshift({
        id: this.pending.id,
        session_id: f.session.sessionId ?? "",
        source: this.pending.source,
        operation: this.pending.operation,
        target: this.pending.target,
        summary: this.pending.summary,
        autonomy: "confirm",
        status: "pending",
        created_at: new Date(Date.now() - 8_000).toISOString(),
        events: [{ at: new Date(Date.now() - 8_000).toISOString(), event: "prepared", detail: { source: this.pending.source, operation: this.pending.operation, target: `github:${this.pending.target}`, autonomy: "confirm" } }],
        conversation: this.status.conversation ?? null,
      });
    }
    // A configured Ghost has checked its model connection once (ADR 0056): Settings › Model shows
    // how fast a reply starts from it. An empty or unconfigured one hasn't yet.
    if (scenario.configured && scenario.data !== "empty") {
      try {
        const c = this.model.check({ values: {} });
        this.model.last = { ...c, checked_at: new Date(Date.now() - 3 * 3600_000).toISOString() };
      } catch {
        /* the check needs nothing the mock lacks; never block the scenario on it */
      }
    }
    if (scenario.realtime) {
      // ADR 0063: the operator chose the realtime voice; its key is in the vault.
      this.settings.values.GHOST_VOICE_MODE = "realtime";
      this.settings.values.GHOST_REALTIME_DAILY_CAP_USD = "2";
      this.keepPasswords(["OPENAI_API_KEY"], "The realtime voice");
      this.realtime = new MockRealtime(
        () => this.settings,
        (name) => this.passwords.vault.state === "open" && !!this.passwords.passwords.find((x) => x.name === name)?.set,
        true,
      );
      this.realtime.check();
    }
    this.schedules = new MockSchedules(f.schedules, {
      agent: (slug) => {
        const a = this.agents.get(slug)?.detail;
        return !a ? "unknown" : a.retired_at != null ? "retired" : "known";
      },
      deliver: (agent, key, title) => {
        const at = new Date().toISOString();
        this.waitingItems = [{ key, source: `agent:${agent}`, title, state: "new", first_seen: at, changed_at: at, age_secs: 0 }, ...this.waitingItems.filter((x) => x.key !== key)];
        this.waitingChanged();
      },
      later: (fn, ms) => this.later(ms, fn),
      ran: (run, phase) => this.emit({ type: "run", run, phase }),
    });
    this.otherTools = new MockOtherTools(scenario.otherTools ?? "none", {
      connect: (name, entry, title) => {
        const made = this.connect({ config: JSON.stringify({ mcpServers: { [name]: { ...entry, title } } }) } as AppConnect);
        return { name: made.apps[0]?.name ?? name, sign_in_url: made.sign_in_url ?? null };
      },
      addClient: (name) => {
        const title = name
          .split("-")
          .map((w) => w[0].toUpperCase() + w.slice(1))
          .join(" ");
        const client: ClientView = { name, title, created_at: new Date().toISOString(), last_used_at: null };
        this.clients = [...this.clients.filter((c) => c.name !== name), client].sort((x, y) => x.name.localeCompare(y.name));
        return client;
      },
    });
    // What the day's agents read (ADR 0060), made up from its runs and the session.
    this.reach = new MockReach([...f.apps.filter((a) => a.view.state === "connected").map((a) => a.view.name), "ghost"]);
    if (scenario.data !== "empty") this.reach.seed(this.schedules.allRuns(), { id: f.session.sessionId, agent: scenario.session ?? "ghost" });
    this.hear = new MockHear(
      f.hear,
      {
        emit: (e) => this.emit(e),
        setPhase: (phase) => this.pushStatus({ phase }),
        unavailable: () =>
          !this.status.models_ready ? "Ghost is still loading its models." : this.status.session_id || this.status.phase !== "passive" ? "Ghost is in a session: end it first." : null,
      },
      options.hear ?? null,
    );
  }

  // ------------------------------------------------------------------ events
  subscribe(l: Listener): () => void {
    this.listeners.add(l);
    queueMicrotask(() => {
      l(this.snapshot());
      for (const activity of this.activity) l({ type: "activity", activity });
    });
    queueMicrotask(() => this.devLive.seed());
    this.startVoice();
    this.startReach();
    if (!this.storyPlayed) {
      this.storyPlayed = true;
      this.playStory();
    }
    this.playPieces();
    this.playFloating();
    this.playFloatingTour();
    this.playFloatingSite();
    this.dictation.play();
    return () => this.listeners.delete(l);
  }
  /**
   * Ghost's voice loudness, as the daemon sends it: a level every 50 ms while the phase is
   * speaking, from the stand-in voice the previews use, then one 0 when it stops.
   */
  private voiceTimer: ReturnType<typeof setInterval> | null = null;
  private startVoice() {
    if (this.voiceTimer) return;
    let speaking = false;
    let from = 0;
    this.voiceTimer = setInterval(() => {
      const now = this.status.phase === "speaking";
      if (now && !speaking) from = performance.now();
      const site = now ? this.siteLevel() : null;
      if (now) this.emit({ type: "voice", level: site ?? Math.round(speechEnvelope((performance.now() - from) / 1000) * 1000) / 1000 });
      else if (speaking) this.emit({ type: "voice", level: 0 });
      speaking = now;
    }, 50);
  }
  /** What the session did, as the daemon's pipeline observer reports it (ADR 0055). */
  private act(kind: ActivityView["kind"], extra: Partial<ActivityView> = {}) {
    if (!this.status.session_id) return;
    const activity: ActivityView = { kind, session_id: this.status.session_id, at: now(), names: [], ...extra };
    this.activity = [...this.activity, activity];
    this.emit({ type: "activity", activity });
    if (kind === "result" && extra.id && extra.name && !this.callResults.has(extra.id)) {
      const read = !/_(write|close|create|update|delete)$/.test(extra.name);
      this.callResults.set(extra.id, { id: extra.id, session_id: activity.session_id, name: extra.name, read, at: activity.at, preview: resultFor(extra.name), dropped: 0 });
    }
  }
  /**
   * Which words of a reply are heard, as the daemon stamps them (ADR 0058): one `saying` per
   * clause, spread over the time the reply takes, the words counted as the TTS stage counts them.
   */
  private stamp(text: string, ms: number) {
    const sid = this.status.session_id;
    if (!sid) return;
    const no = ++this.replyNo;
    const clauses = text.split(/(?<=[,.;:?!])\s+/);
    let words = 0;
    let chars = 0;
    for (const clause of clauses) {
      const from = words;
      words += wordEnds(clause).length;
      const to = words;
      const at = (chars / Math.max(1, text.length)) * ms;
      chars += clause.length;
      if (to > from)
        this.later(Math.round(at) + 60, () => {
          if (this.status.session_id === sid && this.status.phase === "speaking") this.emit({ type: "saying", saying: { session_id: sid, reply: no, from, to } });
        });
    }
  }
  /** The operator's turn closed with these words, as the daemon heard it whole (ADR 0044, ADR 0058). */
  private heard(text: string) {
    if (!this.status.session_id) return;
    this.emit({ type: "heard", heard: { session_id: this.status.session_id, at: now(), text, reopened: false } });
  }
  /**
   * The conversation-screen stories (`Scenario.story`), played over the first seconds after load
   * so the moving states can be seen and shot.
   */
  private playStory() {
    // `speaking`: the reply on screen is being said; stamp it as the daemon would, once.
    if (!this.scenario.story && this.status.phase === "speaking") {
      const last = [...this.turns].reverse().find((t) => t.role === "assistant");
      this.replyNo = 0;
      if (last) this.stamp(last.text, (last.text.length / 14) * 1000);
    }
    switch (this.scenario.story) {
      case "cut":
        this.later(400, () => this.reply(LONG_REPLY, 60_000));
        this.later(3000, () => {
          this.act("cut");
          this.act("you_started");
          this.pushStatus({ phase: "listening" });
        });
        this.later(4200, () => {
          this.act("you_stopped");
          this.addTurn("user", "Wait, who\u2019s on the iOS question?", "voice");
          this.heard("Wait, who\u2019s on the iOS question?");
          this.pushStatus({ phase: "thinking" });
        });
        break;
      case "hold":
        this.later(400, () => this.reply("Take your time.", 900));
        this.later(1500, () => this.pushStatus({ phase: "hold" }));
        break;
      case "ending":
        this.later(400, () => {
          this.addTurn("assistant", "Okay. Talk soon.", "voice");
          this.pushStatus({ phase: "speaking", ending: true });
        });
        break;
    }
  }
  /**
   * `?mock=pieces`: one spoken sentence the way the daemon sends it, a turn event per stretch
   * of speech read at each pause, the status's `thinking` when the turn closes, then the reply.
   */
  private piecesPlayed = false;
  private playPieces() {
    if (!this.scenario.pieces || this.piecesPlayed) return;
    this.piecesPlayed = true;
    const pieces: [number, string][] = [
      [800, "Can you check on the deploy"],
      [2600, "for the billing service"],
      [4200, "and tell me if it finished."],
    ];
    // The operator's turn opens at their first word and closes with it (ADR 0055).
    this.later(600, () => this.act("you_started"));
    for (const [ms, text] of pieces) this.later(ms, () => this.addTurn("user", text, "voice"));
    // The turn closes: read again whole (ADR 0044), the words the model was given replace the pieces (ADR 0058).
    this.later(5200, () => {
      this.act("you_stopped");
      this.heard("Can you check on the deploy for the billing service, and tell me if it finished?");
      this.pushStatus({ phase: "thinking" });
    });
    this.later(6100, () => this.reply("It finished at 3:12 PM, and every check passed."));
  }
  /**
   * `?mock=floating`: a whole spoken session as the daemon sends it, for the floating room
   * (ADR 0059), then rest, then again, about 95 s a loop. Every state in order: the wake, your
   * turn, one place (Memory), a slow model then three calls in flight and a long reply, six
   * places and a reply with a list and numbers, a change waiting for a yes, an agent's
   * question, the goodbye. Synthetic words only.
   */
  private floatingPlayed = false;
  private playFloating() {
    if (!this.scenario.floating || this.floatingPlayed) return;
    this.floatingPlayed = true;
    const loop = () => {
      let at = 0;
      const step = (ms: number, f: () => void) => {
        at += ms;
        this.later(at, f);
      };
      const turn = (words: string, speakMs: number) => {
        step(900, () => this.act("you_started"));
        step(speakMs, () => {
          this.act("you_stopped");
          this.addTurn("user", words, "voice");
          this.heard(words);
          this.pushStatus({ phase: "thinking" });
        });
      };
      const call = (name: string, id: string) => () => this.act("call", { name, id });
      const done = (name: string, id: string) => () => this.act("result", { name, id });
      let n = 0;
      const ids = () => `fl${Date.now().toString(36)}${n++}`;

      // 1. The wake and a turn with one place: Memory.
      step(2500, () => this.wake("ghost"));
      turn("What's on my plate this morning?", 2100);
      const m1 = ids();
      step(500, call("ghost_recall", m1));
      step(1100, done("ghost_recall", m1));
      step(500, () => this.reply("Three meetings, the billing deploy, and a review Dana asked for yesterday."));

      // 2. A slow model, then three calls in flight at once, then a long reply.
      step(5200, () => undefined);
      turn("And what's blocking the billing deploy?", 2300);
      const [g1, c1, s1] = [ids(), ids(), ids()];
      step(5600, call("github_issue_list", g1)); // the model took 5.6 s to decide (a slow provider)
      step(250, call("calendar_events_today", c1));
      step(300, call("github-acme_actions_runs", s1));
      step(1500, done("calendar_events_today", c1));
      step(700, done("github_issue_list", g1));
      step(900, done("github-acme_actions_runs", s1));
      step(400, () =>
        this.reply(
          "The deploy is blocked on its migration step: the job that adds the invoice currency column timed out twice last night, both times after about twelve minutes, and the retry policy gave up. Issue 212 tracks it and nobody is assigned. The release window Dana booked is at three this afternoon, so there are about five hours. The quickest way through is to run the migration by hand with the longer timeout, then rerun the deploy; I can open a change for that if you want.",
        ),
      );

      // 3. Six places at once, then a reply with a list and numbers.
      step(30_500, () => undefined);
      turn("Check everything for the launch.", 1800);
      const six: [string, string][] = [
        ["github_issue_list", ids()],
        ["calendar_events_week", ids()],
        ["ghost_recall", ids()],
        ["github-acme_pull_requests", ids()],
        ["mobbin_screens_search", ids()],
        ["ghost_ask_agent", ids()],
      ];
      step(900, call(...six[0]));
      step(200, call(...six[1]));
      step(150, call(...six[2]));
      step(250, call(...six[3]));
      step(600, done(...six[2]));
      step(200, call(...six[4]));
      step(300, call(...six[5]));
      step(700, done(...six[1]));
      step(500, done(...six[0]));
      step(600, done(...six[4]));
      step(900, done(...six[3]));
      step(1400, done(...six[5]));
      step(400, () => this.reply("Four things for the launch: 3 issues still open, 2 pull requests waiting on review, 1 failing check, and Accounting wants the pricing page signed off by Friday."));

      // 4. A change waiting for a yes.
      step(10_500, () => {
        this.propose({
          source: "github",
          operation: "github_issue_write",
          target: "ghost-mock/app#151",
          summary: "Close app#151 as a duplicate of #148",
          rationale: "Same Safari cookie bug; 148 has the fix in review.",
        });
        this.reply("Close app 151 as a duplicate? Say yes, or press Yes.", 3200);
      });
      step(8000, () => {
        if (!this.pending) return;
        this.act("you_started");
      });
      step(900, () => {
        if (!this.pending) return;
        this.act("you_stopped");
        this.addTurn("user", "Yes.", "voice");
        this.heard("Yes.");
        this.confirm();
      });

      // 5. An agent's question.
      step(4200, () => {
        const q: QuestionView = {
          key: `question:float-${Date.now()}`, kind: "question", source: "agent:accounting", asked_by: "Accounting", asked_at: now(),
          question: "Send the Q3 summary to Dana now, or wait for the Stripe fees line?", detail: null,
          choices: ["Send it", "Wait"], choices_only: true, state: "open", urgency: "notify", in_run: true,
          expires_at: new Date(Date.now() + 3_600_000).toISOString(), answer: null, answered_at: null, answered_via: null, choice: null, change_id: null,
        };
        this.questions = [...this.questions, q];
        this.emit({ type: "question", question: q });
        this.reply("Accounting asks: send the summary now, or wait?", 3000);
      });
      step(8000, () => {
        const q = this.questions.find((x) => x.key.startsWith("question:float-") && x.state === "open");
        if (!q) return;
        this.addTurn("user", "Wait.", "voice");
        this.heard("Wait.");
        const answered: QuestionView = { ...q, state: "answered", answer: "Wait", choice: "Wait", answered_at: now(), answered_via: "voice" };
        this.questions = this.questions.map((x) => (x.key === q.key ? answered : x));
        this.emit({ type: "question", question: answered });
      });

      // 6. The goodbye.
      step(800, () => {
        this.pushStatus({ ending: true });
        this.reply("Okay. I'll tell Accounting to wait. Talk soon.", 3200);
      });
      step(9000, loop);
    };
    loop();
  }
  /**
   * `?mock=floating-tour`: the README's pictures (`scripts/floating-shots.mjs`), once, on a fixed
   * clock from the first subscriber: a whole turn in 12 s, then a yes, then a question
   * (`Scenario.floatingTour` has the times). Synthetic words only.
   */
  private tourPlayed = false;
  private playFloatingTour() {
    if (!this.scenario.floatingTour || this.tourPlayed) return;
    this.tourPlayed = true;
    // The pictures are taken on this clock (scripts/floating-shots.mjs reads it).
    (globalThis as { ghostTourStart?: number }).ghostTourStart = Date.now();
    let n = 0;
    const id = () => `tour${n++}`;
    const at = (ms: number, f: () => void) => this.later(ms, f);
    const call = (ms: number, name: string, cid: string) => at(ms, () => this.act("call", { name, id: cid }));
    const done = (ms: number, name: string, cid: string) => at(ms, () => this.act("result", { name, id: cid }));
    const turn = (from: number, to: number, words: string) => {
      at(from, () => this.act("you_started"));
      at(to, () => {
        this.act("you_stopped");
        this.addTurn("user", words, "voice");
        this.heard(words);
        this.pushStatus({ phase: "thinking" });
      });
    };

    // 1. A whole turn: the wake, your words, six places, the reply, the goodbye.
    at(700, () => this.wake("ghost"));
    turn(1700, 3000, "Get me ready for the launch review.");
    // Linear isn't connected in the mock: a tool no app claims is named from its own name.
    const six: [string, string, number, number][] = [
      ["github_pull_requests_list", id(), 3200, 5500],
      ["calendar_events_today", id(), 3350, 5100],
      ["ghost_recall", id(), 3500, 4900],
      ["ghost_ask_agent", id(), 3700, 6000],
      ["ghost_docs_search", id(), 3900, 5300],
      ["linear_issues_search", id(), 4050, 5700],
    ];
    for (const [name, cid, out, back] of six) {
      call(out, name, cid);
      done(back, name, cid);
    }
    at(6300, () => this.reply("Three issues are still open, two pull requests wait on review, and the review is at four.", 3200));
    at(9700, () => {
      this.pushStatus({ ending: true });
      this.reply("Talk soon.", 1300);
    });

    // 2. A change waiting for a yes, held long enough to be seen, then said yes to.
    at(13_000, () => this.wake("ghost"));
    turn(13_400, 14_200, "Close the duplicate.");
    const g = id();
    call(14_300, "github_issue_list", g);
    done(14_700, "github_issue_list", g);
    at(14_800, () => {
      this.propose({
        source: "github",
        operation: "github_issue_write",
        target: "ghost-mock/app#151",
        summary: "Close app#151 as a duplicate of #148",
        rationale: "Same login bug; 148 has the fix in review.",
      });
      this.reply("Close app 151 as a duplicate? Say yes, or press Yes.", 2600);
    });
    at(20_000, () => {
      if (!this.pending) return;
      this.addTurn("user", "Yes.", "voice");
      this.heard("Yes.");
      this.confirm();
    });

    // 3. An agent's question, held, then answered by voice.
    at(23_000, () => {
      const q: QuestionView = {
        key: `question:tour-${Date.now()}`, kind: "question", source: "agent:accounting", asked_by: "Accounting", asked_at: now(),
        question: "Send the Q3 summary to Dana now, or wait for the card fees line?", detail: null,
        choices: ["Send it", "Wait"], choices_only: true, state: "open", urgency: "notify", in_run: true,
        expires_at: new Date(Date.now() + 3_600_000).toISOString(), answer: null, answered_at: null, answered_via: null, choice: null, change_id: null,
      };
      this.questions = [...this.questions, q];
      this.emit({ type: "question", question: q });
      this.reply("Accounting asks: send the summary now, or wait?", 2600);
    });
    at(30_000, () => {
      const q = this.questions.find((x) => x.key.startsWith("question:tour-") && x.state === "open");
      if (!q) return;
      const answered: QuestionView = { ...q, state: "answered", answer: "Wait", choice: "Wait", answered_at: now(), answered_via: "voice" };
      this.questions = this.questions.map((x) => (x.key === q.key ? answered : x));
      this.emit({ type: "question", question: answered });
      this.pushStatus({ ending: true });
      this.reply("Okay.", 1000);
    });
  }
  /**
   * `?mock=floating-site`: the site's hero (heyghost.app, docs/site.md), one turn on the clock
   * of the site's sound (`fixtures/floating-site-turn.json`, written by `pnpm --dir site
   * site:audio` from site/audio/turn.json), so the beams, the light and the words line up with
   * what the visitor hears: the wake as "Hey Ghost" ends, the request, the README hero's six
   * places while Ghost thinks, the reply, a change waiting for a yes, the yes, "Done", the
   * goodbye, a rest, and again. Ghost's voice level is the clip's own, window by window.
   * Synthetic words only.
   */
  private sitePlayed = false;
  /** When the site's loop last started (Date.now()), for the voice level; null when not playing. */
  private siteLoopAt: number | null = null;
  private playFloatingSite() {
    if (!this.scenario.floatingSite || this.sitePlayed) return;
    this.sitePlayed = true;
    const t = SITE_TURN;
    const line = (id: string) => {
      const l = t.lines.find((x) => x.id === id);
      if (!l) throw new Error(`floating-site-turn.json has no line "${id}"`);
      return l;
    };
    const [request, reply, ask, yes, done, bye] = ["request", "reply", "ask", "yes", "done", "bye"].map(line);
    let n = 0;
    const loop = () => {
      this.siteLoopAt = Date.now();
      this.options.onSiteLoop?.();
      const id = () => `site${n++}`;
      const at = (ms: number, f: () => void) => this.later(ms, f);
      const call = (ms: number, name: string, cid: string) => at(ms, () => this.act("call", { name, id: cid }));
      const done_ = (ms: number, name: string, cid: string) => at(ms, () => this.act("result", { name, id: cid }));
      at(t.wake, () => this.wake("ghost"));
      at(request.at, () => this.act("you_started"));
      at(request.at + request.ms, () => {
        this.act("you_stopped");
        this.addTurn("user", "Get me ready for the launch review.", "voice");
        this.heard("Get me ready for the launch review.");
        this.pushStatus({ phase: "thinking" });
      });
      // The README hero's places, reached while Ghost thinks: GitHub, Calendar, Memory, Agents, Docs, Linear.
      const from = request.at + request.ms + 200;
      const span = reply.at - 300 - from;
      const six: [string, number, number][] = [
        ["github_pull_requests_list", 0, 0.8],
        ["calendar_events_today", 0.06, 0.6],
        ["ghost_recall", 0.12, 0.5],
        ["ghost_ask_agent", 0.2, 1],
        ["ghost_docs_search", 0.28, 0.7],
        ["linear_issues_search", 0.34, 0.9],
      ];
      for (const [name, out, back] of six) {
        const cid = id();
        call(from + Math.round(out * span), name, cid);
        done_(from + Math.round(back * span), name, cid);
      }
      at(reply.at, () => this.reply(reply.text, reply.ms));
      const g = id();
      call(reply.at + reply.ms + 50, "github_issue_list", g);
      done_(ask.at - 50, "github_issue_list", g);
      at(ask.at, () => {
        this.propose({
          source: "github",
          operation: "github_issue_write",
          target: "ghost-mock/app#151",
          summary: "Close app#151 as a duplicate of #148",
          rationale: "Same login bug; 148 has the fix in review.",
        });
        this.reply(ask.text, ask.ms);
      });
      at(yes.at, () => {
        if (this.pending) this.act("you_started");
      });
      at(yes.at + yes.ms, () => {
        if (!this.pending) return;
        this.act("you_stopped");
        this.addTurn("user", yes.text, "voice");
        this.heard(yes.text);
      });
      at(done.at, () => {
        if (this.pending) this.confirm(done.ms);
      });
      at(bye.at, () => {
        this.pushStatus({ ending: true });
        this.reply(bye.text, bye.ms);
      });
      at(t.loop_ms, loop);
    };
    loop();
  }
  /** Ghost's level now on the site's loop, from the rendered clip; null outside it. */
  private siteLevel(): number | null {
    if (this.siteLoopAt === null) return null;
    const v = SITE_TURN.voice;
    return v.levels[Math.floor((Date.now() - this.siteLoopAt) / v.window_ms)] ?? 0;
  }
  private emit(e: GhostEvent) {
    for (const l of this.listeners) l(e);
  }
  /** The waiting change with its seconds left counted now, as the real daemon reports it. */
  private live(): PendingProposal | null {
    const p = this.pending;
    return p ? this.withOffer({ ...p, expires_in_secs: Math.max(0, (new Date(p.expires_at).getTime() - Date.now()) / 1000) }) : null;
  }
  /** A waiting change with what its card may offer to make the decision stick, under the permissions now (ADR 0070). */
  private withOffer(p: PendingProposal): PendingProposal {
    const always = alwaysOffer(this.policy.permissions, p.source, p.operation);
    return always ? { ...p, always } : { ...p, always: undefined };
  }
  /** POST /proposals/{id}/always: the rule from the change's own tool, then the change run or dropped. */
  private decideAlways(id: string, choice: unknown): AlwaysResult {
    if (choice !== "allow" && choice !== "block") throw new HttpError(422, "choice must be allow or block");
    const item = this.waitingItems.find((i) => i.change?.id === id);
    const change = item?.change ?? (this.pending?.id === id ? this.pending : null);
    if (!change) throw new HttpError(409, "that change isn't waiting");
    const offer = alwaysOffer(this.policy.permissions, change.source, change.operation);
    if (!offer) throw new HttpError(409, "Ghost can’t name this tool in a rule, so it can’t remember this choice. Decide it with Yes or No.");
    if (choice === "allow" && !offer.allow) throw new HttpError(409, offer.held ?? "");
    const p = { ...this.policy.permissions };
    if (!p[choice].includes(offer.rule)) p[choice] = [...p[choice], offer.rule];
    this.policy = { ...this.policy, exists: true, permissions: p, text: renderPolicy(p, this.policy.routes) };
    const row: PermissionChoiceView = {
      id: Math.max(0, ...this.choices.map((c) => c.id)) + 1,
      rule: offer.rule,
      choice,
      sentence: choiceSentence(choice, scopeWords(change.source, change.operation)),
      set_at: now(),
      proposal_id: id,
      in_file: true,
    };
    this.choices = [row, ...this.choices];
    this.appsChanged(null);
    let outcome: OutcomeView | undefined;
    if (item) {
      this.dropWaiting(item.key);
      if (choice === "allow") outcome = { proposal_id: id, target: change.target, status: "success", applied: [change.summary], summary: `Applied on ${change.target}.` };
    } else if (choice === "allow") outcome = this.confirm();
    else this.settlePending("cancelled", { reason: "ui" });
    return outcome ? { choice: row, outcome } : { choice: row };
  }
  private removeChoice(id: number): Ack {
    const row = this.choices.find((c) => c.id === id);
    if (!row) throw new HttpError(404, "no such choice");
    this.choices = this.choices.filter((c) => c.id !== id);
    const p = { ...this.policy.permissions, [row.choice]: this.policy.permissions[row.choice].filter((r) => r !== row.rule) };
    this.policy = { ...this.policy, permissions: p, text: renderPolicy(p, this.policy.routes) };
    this.appsChanged(null);
    return { ok: true };
  }
  private snapshot(): Status {
    return { ...this.status, uptime_secs: (Date.now() - this.bootedAt) / 1000 + 2731, pending: this.live() };
  }
  private pushStatus(patch: Partial<Status> = {}) {
    this.status = { ...this.status, ...patch, pending: this.pending };
    this.emit({ type: "status", status: this.snapshot() });
  }
  /** While runs are going, each makes a call every second or two (ADR 0060). */
  private startReach() {
    if (this.reachTimer) return;
    this.reachTimer = setInterval(() => {
      for (const run of this.schedules.allRuns().filter((r) => r.status === "running")) {
        if (rand() < 0.45) continue;
        this.emit({ type: "reach", reach: this.reach.call(`run-${run.id}`, run.agent, new Date(), rand() > 0.12) });
      }
    }, 1400);
  }
  private later(ms: number, f: () => void) {
    const t = setTimeout(() => {
      this.timers.delete(t);
      f();
    }, ms);
    this.timers.add(t);
  }
  private addTurn(role: Turn["role"], text: string, via: Turn["via"]) {
    const t: Turn = { role, text, via, at: now(), session_id: this.status.session_id ?? "" };
    this.turns = [...this.turns, t];
    this.emit({ type: "turn", turn: t });
    const agent = this.agents.get(this.status.conversation ?? "ghost");
    if (agent && role !== "system") {
      agent.turns.push({ id: agent.turns.length + 1, role, text, at: t.at, session_id: t.session_id, compacted: false });
      agent.detail.turn_count = agent.turns.length;
      agent.detail.last_active_at = t.at;
    }
  }
  private conversationEvent(changed: string | null) {
    this.emit({ type: "conversation", active: this.status.session_id ? (this.status.conversation ?? null) : null, changed });
  }

  /**
   * The speech models (ADR 0066): every file here (loaded or loading) unless the address says
   * `&speech=missing`, a fresh install's 2.9 GB, which Download fetches in eight seconds, or
   * `&speech=following`, the same download already under way from a terminal's `ghostd models
   * fetch` (#135), which the daemon follows from 41% without Download being pressed.
   */
  private speech(): SpeechModelsView {
    const total = 2_903_552_740;
    const base = { folder: "/home/you/.cache/ghost/models/parakeet-tdt-0.6b-v3", free_bytes: 120e9 };
    const how = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("speech") : null;
    const following = how === "following";
    const fresh = how === "missing" || how === "slow" || how === "fetching" || following;
    // `&speech=slow` and `&speech=fetching` take three minutes, so the time left reads.
    const takes = how === "slow" || how === "fetching" ? 180_000 : 8000;
    // The terminal's download started before the app opened: 41% done, eight seconds to go.
    if (following && this.speechStarted === null && !this.models.ready) this.speechStarted = Date.now() - 0.41 * 8000;
    if (this.models.ready || (!fresh && this.speechStarted === null)) return { ...base, ready: this.models.ready, missing: [], missing_bytes: 0, fetch: { state: "idle", done_bytes: 0, total_bytes: 0, file: null, error: null, following: false } };
    const missing = [
      { model: "Parakeet", name: "encoder-model.onnx.data", bytes: 2_435_420_160 },
      { model: "Kokoro", name: "kokoro-v1.0.onnx", bytes: 325_532_387 },
    ];
    if (this.speechStarted === null) return { ...base, ready: false, missing, missing_bytes: total, fetch: { state: "idle", done_bytes: 0, total_bytes: 0, file: null, error: null, following: false } };
    const share = Math.min(1, (Date.now() - this.speechStarted) / takes);
    if (share >= 1) {
      this.models = { ...this.models, ready: true, kokoro_present: true };
      this.status = { ...this.status, models_ready: true };
      return { ...base, ready: true, missing: [], missing_bytes: 0, fetch: { state: "done", done_bytes: total, total_bytes: total, file: null, error: null, following: false } };
    }
    const done = Math.round(total * share);
    return { ...base, ready: false, missing, missing_bytes: total - done, fetch: { state: "fetching", done_bytes: done, total_bytes: total, file: share < 0.85 ? "encoder-model.onnx.data" : "kokoro-v1.0.onnx", error: null, following } };
  }

  // ------------------------------------------------------------------ session
  private requireReady() {
    if (!this.status.models_ready) throw new HttpError(409, "Ghost is still loading its voice models.");
  }
  /**
   * The first meeting's words, as the daemon has them (`ghostd::first_meeting`): Ghost's own,
   * never a model's.
   */
  private meetingLine(request: boolean): string {
    const hello = "Hi, I'm Ghost. Good to meet you.";
    if (!this.model.view().ready) return `${hello} I can hear you, but I need a model to think with before I can answer. It's the first step on your screen.`;
    return request ? hello : `${hello} I come forward whenever you say my name. What can I do for you?`;
  }
  /** How long the first meeting's line is still being said, for a typed request after it. */
  private meetingMs = 0;
  /**
   * `&heyghost=<ms>` with the first run's moment armed: the person says “Hey Ghost” that long
   * after, then asks something, then lets Ghost go. Synthetic words only.
   */
  private heyGhostPlanned = false;
  private planHeyGhost() {
    const ms = typeof window !== "undefined" ? Number(new URLSearchParams(window.location.search).get("heyghost")) : NaN;
    if (!Number.isFinite(ms) || ms <= 0 || this.heyGhostPlanned) return;
    this.heyGhostPlanned = true;
    this.later(ms, () => {
      if (!this.firstMeeting || this.status.session_id || !this.status.models_ready) return;
      this.wake("ghost");
      const ready = this.model.view().ready;
      const after = this.meetingMs + 900;
      if (!ready) {
        this.later(after + 3000, () => {
          this.pushStatus({ ending: true });
          this.reply("Talk soon.", 1200);
        });
        return;
      }
      this.later(after, () => this.act("you_started"));
      this.later(after + 1400, () => {
        this.act("you_stopped");
        const words = "What can you do?";
        this.addTurn("user", words, "voice");
        this.heard(words);
        this.pushStatus({ phase: "thinking" });
      });
      this.later(after + 2400, () => this.reply("I watch your apps, make changes you allow, and hand work to agents. Ask me for today’s issues, or to draft a reply.", 5200));
      this.later(after + 9500, () => {
        this.pushStatus({ ending: true });
        this.reply("Talk soon.", 1200);
      });
    });
  }
  /** A session opens with Ghost, or with the agent a Call names; a retired or unknown agent is refused, as the daemon does. */
  private wake(conversation?: string | null, request = false): boolean {
    this.requireReady();
    if (this.status.phase === "recording") throw new HttpError(409, "The Hearing test has the mic: close it first.");
    if (this.status.session_id) return true;
    const slug = conversation || "ghost";
    const target = this.agents.get(slug)?.detail;
    if (!target || target.retired_at) throw new HttpError(409, `There's no working agent called ${slug}.`);
    this.turns = [];
    this.replyNo = -1;
    this.setActive(slug);
    this.pushStatus({ session_id: newId(), phase: "listening", conversation: slug, session_origin: "desk", session_typed: false });
    // The first run's moment: Ghost's own first line, once (the daemon's `first_meeting`).
    if (this.firstMeeting && target.is_ghost) {
      this.firstMeeting = false;
      const line = this.meetingLine(request);
      this.meetingMs = Math.max(1600, (line.length / 14) * 1000);
      this.reply(line, this.meetingMs);
      return this.model.view().ready;
    }
    this.meetingMs = 0;
    this.addTurn("assistant", target.is_ghost ? "Ghost here." : `${target.name} here.`, "system");
    return true;
  }
  private setActive(slug: string | null) {
    for (const l of this.agents.values()) l.detail.active = l.detail.slug === slug;
  }
  private say(text: string, conversation?: string | null) {
    // Typed with no session open: a typed session, the mic closed (the daemon, 2026-11-13).
    if (!this.status.session_id) {
      const goOn = this.wake(conversation, true);
      this.pushStatus({ session_typed: true });
      // The first meeting: its line first; with no model the request goes nowhere.
      if (!goOn) return void this.addTurn("user", text, "text");
      if (this.meetingMs) {
        const ms = this.meetingMs;
        this.meetingMs = 0;
        this.addTurn("user", text, "text");
        this.later(ms, () => this.answerTyped(text));
        return;
      }
    }
    this.addTurn("user", text, "text");
    this.answerTyped(text);
  }
  /** The model's answer to a typed line (the mock's script). */
  private answerTyped(text: string) {
    this.pushStatus({ phase: "thinking" });
    // A reply that reads an app first: the calls go out, come back, then Ghost answers.
    const calls = this.script.replies.find((r) => r.match.test(text))?.calls ?? [];
    const ids = calls.map((name) => ({ name, id: newId().slice(0, 8) }));
    if (ids.length) this.later(500, () => ids.forEach((c) => this.act("call", c)));
    this.later(ids.length ? 1600 : 900, () => {
      ids.forEach((c) => this.act("result", c));
      const own = this.onItsOwn(text);
      if (own) return this.reply(own);
      const patch = /(?:patch me (?:through )?to|transfer me to|switch to|get me|back to)\s+(?:the\s+)?([\w -]+?)(?:\s+(?:line|agent))?[.!?]*$/i.exec(text);
      if (patch) {
        const want = patch[1].trim().toLowerCase();
        // A retired agent has left voice routing: its name no longer transfers.
        const agent = [...this.agents.values()].find((l) => !l.detail.retired_at && (l.detail.slug === want || l.detail.name.toLowerCase() === want || l.detail.aliases.includes(want)));
        if (agent) {
          this.switchTo(agent.detail.slug);
          return this.reply(`${agent.detail.is_ghost ? "Ghost" : agent.detail.name} here.`);
        }
      }
      const rule = this.script.replies.find((r) => r.match.test(text));
      if (rule?.propose && !this.pending) {
        const p = aimAt(rule.propose, text);
        this.propose(p);
        // The reply names the same issue the card shows: “Close app 151? Say yes, or press Confirm.”
        return this.reply(rule.reply.replace(/\bthat issue\b/, shortName(p.target)));
      }
      this.reply(rule?.reply ?? this.script.fallbackReply);
    });
  }
  /** A watch asked for in words, written once the operator says yes (ADR 0052 asks by default). */
  private pendingWatch: WatchingView["watches"][number] | null = null;
  /**
   * On its own (2026-11-14): a typed sentence asking for something done on its own. The mock's
   * stand-in for the agent calling `ghost_schedule_manage` (Ghost's own app runs it quietly and
   * says so) or `ghost_watch_manage` (asks first): the reply, or null when the words ask for neither.
   */
  private onItsOwn(text: string): string | null {
    const agentOf = (n: string) => [...this.agents.values()].find((a) => !a.detail.retired_at && (a.detail.slug === n.toLowerCase() || a.detail.name.toLowerCase() === n.toLowerCase()))?.detail.slug ?? null;
    const asked = askedSchedule(text, agentOf);
    if (asked) {
      const id = newId().slice(0, 8);
      this.act("call", { name: "ghost_schedule_manage", id });
      const s = this.schedules.addByAgent(asked.req, this.status.conversation ?? "ghost");
      this.act("result", { name: "ghost_schedule_manage", id });
      const who = s.agent === "ghost" ? "I" : (this.agents.get(s.agent)?.detail.name ?? s.agent);
      // The mock echoes the operator's own “when” (the words before the first comma).
      const when = text.split(",")[0].trim();
      return `Done. ${when.charAt(0).toUpperCase()}${when.slice(1)}, ${who === "I" ? "I’ll" : `${who} will`} ${s.instruction.charAt(0).toLowerCase()}${s.instruction.slice(1).replace(/\.$/, "")}. It’s on the list now.`;
    }
    const w = /^(?:tell me|let me know) when (.+?)[.!]*$/i.exec(text.trim());
    if (w && !this.pending) {
      this.pendingWatch = { name: w[1].toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 32) || "new-watch", app: "github", read: "list_issues", every_secs: 900, steps: ["check"], response: "tell", urgency: "notify", last_run: null, last_ok: null, error: null, open: 0, seen: 0, made_by: `agent:${this.status.conversation ?? "ghost"}`, paused: false };
      this.propose({ source: "ghost", operation: "watch_manage", target: "watches.json", summary: `Add a watch: tell you when ${w[1]}.`, rationale: "Setting up a watch asks you first." });
      return "I can watch for that. Say yes, or press Confirm, and I’ll set it up.";
    }
    return null;
  }
  /** Ghost says `text`: speaking for about as long as the words take (Kokoro, ~14 characters a second). */
  private reply(text: string, ms = Math.max(1600, (text.length / 14) * 1000)) {
    this.addTurn("assistant", text, "system");
    this.pushStatus({ phase: "speaking" });
    this.stamp(text, ms);
    this.later(ms, () => {
      if (!this.status.session_id || this.status.phase !== "speaking") return;
      if (this.status.ending) return this.sleepNow();
      this.pushStatus({ phase: "listening" });
    });
  }
  private propose(p: Omit<PendingProposal, "id" | "expires_at" | "expires_in_secs">) {
    const where = { conversation: this.status.conversation ?? null };
    this.pending = { ...p, id: newId(), expires_at: new Date(Date.now() + 60_000).toISOString(), expires_in_secs: 60 };
    this.audit.unshift({
      id: this.pending.id, session_id: this.status.session_id ?? "", source: p.source, operation: p.operation, target: p.target,
      summary: p.summary, autonomy: "confirm", status: "pending", created_at: now(),
      events: [{ at: now(), event: "prepared", detail: { source: p.source, operation: p.operation, target: `github:${p.target}`, autonomy: "confirm" } }],
      ...where,
    });
    this.emit({ type: "pending", pending: this.pending });
    this.pushStatus();
    this.scheduleExpiry(this.pending);
  }
  /** A waiting change lapses: audit "expired", a pending:null event, and Ghost says so. */
  private scheduleExpiry(p: PendingProposal) {
    const ms = new Date(p.expires_at).getTime() - Date.now();
    this.later(Math.max(0, ms), () => {
      if (this.pending?.id !== p.id) return;
      const entry = this.audit.find((a) => a.id === p.id);
      if (entry) {
        entry.status = "expired";
        entry.events.push({ at: now(), event: "expired" });
      }
      this.pending = null;
      this.emit({ type: "pending", pending: null });
      this.pushStatus();
      if (this.status.session_id) this.reply("I didn’t hear a yes, so I left it alone.");
    });
  }
  /**
   * `GET /activity`: what the sessions did, kept beside the transcript (ADR 0058). The live
   * session's from the story; an earlier one's calls made up from its turns (one read after the
   * operator's first question), so history shows its work.
   */
  private storedActivity(sessions: string[]): ActivityView[] {
    const out: ActivityView[] = [];
    for (const sid of sessions.slice(0, 40)) {
      if (sid === this.status.session_id) {
        out.push(...this.activity.filter((a) => a.kind !== "you_started" && a.kind !== "you_stopped"));
        continue;
      }
      const turns = [...this.agents.values()].flatMap((l) => l.turns).filter((t) => t.session_id === sid);
      const asked = turns.find((t) => t.role === "user");
      if (!asked || turns.some((t) => /^\[scheduled run/.test(t.text))) continue;
      const at = (s: number) => new Date(new Date(asked.at).getTime() + s * 1000).toISOString();
      const id = `h-${sid.slice(0, 8)}`;
      out.push({ kind: "call", session_id: sid, at: at(1.5), name: "github_issue_list", id, names: [] }, { kind: "result", session_id: sid, at: at(2.7), name: "github_issue_list", id, names: [] });
    }
    return out;
  }
  private listeningView() {
    return { listening: !this.status.not_listening, until: this.status.not_listening?.until ?? null };
  }

  /** PUT /listening, with the daemon's own checks: a time goes with off, 1 to 1440 minutes. */
  private setListening(b: Record<string, unknown>) {
    const listening = b.listening === true;
    const minutes = typeof b.minutes === "number" ? b.minutes : null;
    if (minutes !== null && (listening || minutes < 1 || minutes > 1440)) throw new HttpError(422, "minutes is 1 to 1440, with listening false");
    if (listening) {
      this.pushStatus({ not_listening: null });
    } else {
      // Turning it off ends a session at the desk; the phone's own call goes on.
      if (this.status.session_id && this.status.session_origin !== "phone") this.sleepNow();
      const until = minutes ? new Date(Math.floor((Date.now() + minutes * 60_000) / 1000) * 1000).toISOString() : null;
      this.pushStatus({ not_listening: { until } });
    }
    return this.listeningView();
  }

  private sleepNow() {
    if (this.pending) this.settlePending("cancelled", { reason: "session ended" });
    this.setActive(null);
    this.activity = [];
    this.pushStatus({ session_id: null, phase: "passive", conversation: null, session_origin: null, session_typed: false, ending: false });
    this.conversationEvent(null);
  }
  private settlePending(status: "executed" | "cancelled", detail?: Record<string, unknown>): AuditEntry | null {
    const p = this.pending;
    if (!p) return null;
    const entry = this.audit.find((a) => a.id === p.id);
    if (entry) {
      entry.status = status;
      if (status === "executed") {
        entry.summary = doneSummary(entry.summary);
        entry.events.push(
          { at: now(), event: "user_turn", detail: { verdict: "affirmative", classifier: "ui" } },
          { at: now(), event: "claimed" },
          ...stepsOf(entry.operation, entry.summary).map((step, index) => ({ at: now(), event: "step_applied", detail: { index, step } })),
          { at: now(), event: "finished", detail: { status: "success" } },
        );
      } else {
        entry.events.push({ at: now(), event: "cancelled", detail: detail ?? { reason: "cancelled" } });
      }
    }
    this.pending = null;
    this.emit({ type: "pending", pending: null });
    this.pushStatus();
    return entry ?? null;
  }
  /** Says yes to the waiting change; `replyMs` is how long "Done" takes when a clip sets it. */
  private confirm(replyMs?: number): OutcomeView {
    const p = this.pending;
    if (!p) throw new HttpError(409, "Nothing is waiting for your okay.");
    this.settlePending("executed");
    const outcome: OutcomeView = { proposal_id: p.id, status: "success", summary: p.summary.replace(/^On [^:]+: /, ""), target: p.target, applied: [p.operation], state_now: "closed", error: null, failed_step: null };
    this.emit({ type: "outcome", outcome, via: "ui" });
    if (p.operation === "watch_manage" && this.pendingWatch) {
      this.watching = { ...this.watching, watches: [...this.watching.watches, this.pendingWatch] };
      this.pendingWatch = null;
      this.reply("Done. I’m watching for it, and it’s on the list.", replyMs);
      return outcome;
    }
    const short = shortName(p.target);
    this.reply(`Done. ${short[0].toUpperCase()}${short.slice(1)} is closed.`, replyMs);
    return outcome;
  }

  // ------------------------------------------------------------------ agents (ADR 0014, ADR 0035)
  private view(d: ConversationDetail): ConversationView {
    const { id, slug, name, aliases, job, voice, speed, own_voice, created_at, last_active_at, retired_at, active, is_ghost, look } = d;
    return { id, slug, name, aliases, job, voice, speed, own_voice, created_at, last_active_at, retired_at, active, is_ghost, look };
  }
  private agent(slug: string): AgentRecord {
    const l = this.agents.get(slug);
    if (!l) throw new HttpError(404, `No agent called ${slug}.`);
    return l;
  }
  /** The voice an agent without its own speaks in: Ghost's. */
  private ghostVoice(): string {
    return this.agents.get("ghost")?.detail.voice ?? "af_heart";
  }
  /** The old agent speaks the transfer, as ghost_voice::conversation does, then the new one is active. */
  private switchTo(slug: string) {
    const target = this.agent(slug);
    if (!this.status.session_id) throw new HttpError(409, "Wake Ghost first: switching transfers a live session.");
    if (target.detail.retired_at) throw new HttpError(409, `${target.detail.name} is retired. Rehire it to transfer.`);
    if (this.status.conversation !== slug) this.addTurn("assistant", target.detail.is_ghost ? "Back to Ghost." : `Transferring you to ${target.detail.name}.`, "system");
    this.setActive(slug);
    this.pushStatus({ conversation: slug });
    this.conversationEvent(slug);
  }
  private audited(source: string, operation: string, target: string, summary: string, autonomy = "announce") {
    this.audit.unshift({
      id: newId(), session_id: this.status.session_id ?? "ui", source, operation, target, summary, autonomy, status: "executed", created_at: now(),
      events: [{ at: now(), event: "prepared", detail: { source, operation, target, autonomy } }, { at: now(), event: "claimed" }, { at: now(), event: "finished", detail: { status: "success" } }],
      conversation: this.status.conversation ?? null,
    });
  }

  // ------------------------------------------------------------------ Ghost's folder (ADR 0035)
  /**
   * POST /rules: the operator's own click, through the gate as rules.add at quiet (the
   * daemon's apply_internal): the permissions' block still refuses it (409, the gate's own
   * sentence), anything else runs at once. Appended verbatim, as ghost_core::rules does: a
   * heading when the file is new, the rule as its own paragraph.
   */
  private addRule(text: string): OutcomeView {
    const rule = text.trim();
    if (!rule) throw new HttpError(409, "the rule is required, in the operator's words");
    if (rule.length > 1000) throw new HttpError(409, "that rule is too long; keep it to a few sentences");
    if (levelOf(this.policy.permissions, "rules", "add", false) === "block") throw new HttpError(409, "rules.add is blocked by the operator's permissions");
    const current = this.rules.text.trim() ? this.rules.text.replace(/\n*$/, "\n") : "# Ghost\n";
    this.rules = { ...this.rules, text: `${current}\n${rule}\n` };
    const id = newId();
    this.audit.unshift({
      id, session_id: "ui", source: "rules", operation: "add", target: "rules:ghost", summary: `On Ghost's rules: add the rule: ${rule}`, autonomy: "quiet", status: "executed", created_at: now(),
      events: [
        { at: now(), event: "prepared", detail: { source: "rules", operation: "add", target: "rules:ghost", autonomy: "quiet" } },
        { at: now(), event: "claimed" },
        { at: now(), event: "step_applied", detail: { index: 0, step: `add the rule: ${rule}` } },
        { at: now(), event: "finished", detail: { status: "success" } },
      ],
      conversation: null,
    });
    return { proposal_id: id, status: "success", summary: `add the rule: ${rule}`, target: "rules:ghost", applied: ["add_rule"], state_now: null, error: null, failed_step: null };
  }

  // ------------------------------------------------------------------ skills (ADR 0023)
  /** GET /skills as the daemon reports it: `missing` re-read from the apps connected now. */
  private skillList(): SkillInfo[] {
    const connected = new Set(this.connectedApps());
    return this.skills.map((f) => ({ ...f.info, missing: missingOf(f.info.requires, connected) }));
  }
  private skillNamed(name: string): SkillFixture | null {
    return this.skills.find((f) => f.info.name === name) ?? null;
  }
  /**
   * POST /skills without a file system: the folder's last name is the skill's. The refusals
   * are worded as ghost_core::skills words them (409), so the screen shows the real sentences:
   * not a folder, no SKILL.md, inside Ghost's own directory, already installed.
   */
  private addSkill(raw: string, wanted: string | null, replace: boolean): SkillInfo {
    const path = raw.trim().replace(/\/+$/, "");
    if (!path) throw new HttpError(409, "path is required: the folder holding SKILL.md");
    if (!/^(~|\/)/.test(path)) throw new HttpError(409, `${path} is not a folder`);
    const folder = path.replace(/\/SKILL\.md$/, "");
    const last = folder.split("/").pop() ?? "";
    if (/\.[a-z0-9]{1,5}$/i.test(last)) throw new HttpError(409, `${path} is not a folder`);
    if (folder.startsWith(`${GHOST_SKILLS_DIR}/`) || /\/\.config\/ghost\/skills\//.test(folder)) throw new HttpError(409, `${path} is already in Ghost's skills`);
    // The mock can't look inside: a home folder, a desktop or a downloads folder is plainly not a skill.
    if (!last || /^(home|desktop|documents|downloads|tmp|projects|src)$/i.test(last)) throw new HttpError(409, `${path} has no SKILL.md with a name`);
    const name = (wanted ?? last).trim();
    if (!/^[a-z0-9][a-z0-9.-]*$/i.test(name)) throw new HttpError(409, `${JSON.stringify(name)} is not a skill name (letters, digits, dots, dashes)`);
    const existing = this.skillNamed(name);
    if (existing && existing.info.source === "ghost" && !replace) throw new HttpError(409, `${name} is already installed`);
    const title = name.replace(/[-.]+/g, " ");
    const added: SkillFixture = {
      info: { name, description: `${title[0].toUpperCase()}${title.slice(1)}, added from ${folder}.`, source: "ghost", path: `${GHOST_SKILLS_DIR}/${name}`, requires: [], missing: [], files: [], problem: null },
      body: `# ${title[0].toUpperCase()}${title.slice(1)}\n\nCopied from ${folder}. Edit SKILL.md in ${GHOST_SKILLS_DIR}/${name} to change what Ghost reads.\n`,
    };
    if (existing && existing.info.source === "ghost") this.skills[this.skills.indexOf(existing)] = added;
    else this.skills.push(added);
    this.audited("skills", "add", `skill:${name}`, existing ? `Replaced the ${name} skill from ${folder}.` : `Added the ${name} skill from ${folder}.`, "quiet");
    return this.skillList().find((i) => i.name === name)!;
  }
  // ------------------------------------------------------------------ the skills catalog (#35)
  /** Skills staged from "GitHub", waiting for the operator: by token. */
  private skillPreviews = new Map<string, { preview: SkillPreview; body: string }>();

  /** The installed skill a listing came from, as the daemon matches it: same repository, and its folder or name is the id. */
  private installedFrom(source: string, skill: string): string | null {
    const f = this.skills.find((s) => s.info.origin?.source === source && (s.info.origin.skill_path.split("/").slice(-2, -1)[0] === skill || s.info.name === skill));
    return f?.info.name ?? null;
  }
  private async searchSkills(search: string): Promise<SkillSearchPage> {
    const q = search.trim().replace(/\s+/g, " ").slice(0, 100);
    if (q.length < 2) return { query: q, skills: [], problem: null, fetched_at: null };
    await sleep(250); // skills.sh takes a moment
    if (this.options.skillSearch === "down") return { query: q, skills: [], problem: "couldn't reach skills.sh (ConnectTimeout)", fetched_at: null };
    const words = q.toLowerCase().split(" ");
    const hits = SKILL_CATALOG.filter((c) => words.every((w) => c.listing.id.toLowerCase().includes(w)));
    return { query: q, skills: hits.map((c) => ({ ...c.listing, installed: this.installedFrom(c.listing.source, c.listing.skill) })), problem: null, fetched_at: now() };
  }
  /** What the operator named, resolved as ghost_core::skill_catalog does, with its sentences. */
  private catalogSkill(raw: string, skill: string | null): CatalogSkill {
    const text = raw.trim();
    if (!text) throw new HttpError(409, "name a repository, like anthropics/skills");
    let source: string;
    let id = skill;
    let folder: string | null = null;
    if (text.includes("://") || text.startsWith("github.com/")) {
      const url = new URL(text.includes("://") ? text : `https://${text}`);
      if (url.protocol !== "https:" || !/^(www\.)?github\.com$/.test(url.hostname)) throw new HttpError(409, "Ghost installs skills from GitHub only: a github.com address");
      const parts = url.pathname.split("/").filter(Boolean);
      if (parts.length < 2) throw new HttpError(409, `${text} doesn't name a repository`);
      source = `${parts[0]}/${parts[1].replace(/\.git$/, "")}`;
      if (parts.length >= 4 && (parts[2] === "tree" || parts[2] === "blob")) folder = parts.slice(4).filter((x) => x !== "SKILL.md").join("/");
    } else {
      const parts = text.replace(/^\/|\/$/g, "").split("/");
      if (parts.length === 3 && !id) [source, id] = [`${parts[0]}/${parts[1]}`, parts[2]];
      else if (parts.length === 2) source = text;
      else throw new HttpError(409, `${JSON.stringify(text)} isn't owner/repo, owner/repo/skill or a github.com address`);
    }
    const inRepo = SKILL_CATALOG.filter((c) => c.listing.source.toLowerCase() === source.toLowerCase());
    if (inRepo.length === 0) throw new HttpError(409, `GitHub has no repository ${source} (or it is private)`);
    if (folder !== null) {
      const hit = inRepo.find((c) => c.skillPath === `${folder}/SKILL.md`);
      if (!hit) throw new HttpError(409, `${source} has no SKILL.md at ${folder || "the top"}`);
      return hit;
    }
    if (id) {
      const hit = inRepo.find((c) => c.listing.skill === id.toLowerCase());
      if (!hit) throw new HttpError(409, `${source} has no skill called ${id}`);
      return hit;
    }
    if (inRepo.length === 1) return inRepo[0];
    // As the daemon says it: each skill by its folder's path, never by a name two can share.
    const folders = inRepo.map((c) => c.skillPath.replace(/\/?SKILL\.md$/, "") || "the top folder");
    throw new HttpError(409, `${source} has ${folders.length} skills; name one, like ${source}/${inRepo[0].listing.skill}. Its skills' folders: ${folders.join(", ")}`);
  }
  /** Stage a skill: what the daemon hands back after fetching it, pinned to a commit. */
  private stageSkill(c: CatalogSkill, commit: string, updateOf: string | null): SkillPreview {
    const front = /^---\n([\s\S]*?)\n---\n?/.exec(c.skillMd);
    const description = /^description:\s*(.*)$/m.exec(front?.[1] ?? "")?.[1]?.trim() ?? "";
    const name = c.listing.skill;
    const existing = this.skillNamed(updateOf ?? name);
    const token = hex(16, rand);
    const preview: SkillPreview = {
      token,
      name,
      description,
      source: c.listing.source,
      source_url: `https://github.com/${c.listing.source}`,
      skill_path: c.skillPath,
      commit,
      folder_hash: hex(40, rand),
      ref: null,
      skill_md: c.skillMd,
      files: c.files.map((f) => ({ ...f })),
      scripts: c.files.filter((f) => f.script).map((f) => f.path),
      installed: existing ? (existing.info.source === "ghost" ? "ghost" : "home") : null,
      update_of: updateOf,
    };
    this.skillPreviews.set(token, { preview, body: c.skillMd.replace(/^---\n[\s\S]*?\n---\n?/, "").trim() + "\n" });
    return preview;
  }
  private async previewSkill(raw: string, skill: string | null): Promise<SkillPreview> {
    await sleep(700); // a commit, a tree and the files from GitHub
    return this.stageSkill(this.catalogSkill(raw, skill), hex(40, rand), null);
  }
  private async skillUpdates(): Promise<SkillUpdateView[]> {
    await sleep(400);
    return this.skills
      .filter((f) => f.info.origin)
      .map((f) => {
        const o = f.info.origin!;
        return { name: f.info.name, source: o.source, commit: o.commit, latest_commit: f.latest ?? o.commit, update: !!f.latest && f.latest !== o.commit, problem: null };
      });
  }
  private async previewSkillUpdate(name: string): Promise<SkillPreview> {
    const f = this.skillNamed(name);
    if (!f?.info.origin) throw new HttpError(404, `${name} wasn't installed from GitHub`);
    await sleep(700);
    const o = f.info.origin;
    const listed = SKILL_CATALOG.find((c) => c.listing.source === o.source && c.skillPath === o.skill_path);
    const c: CatalogSkill = listed ?? {
      listing: { id: `${o.source}/${name}`, source: o.source, skill: name, name, installs: 0 },
      skillPath: o.skill_path,
      skillMd: `---\nname: ${name}\ndescription: ${f.info.description}\n---\n\n${f.body}`,
      files: f.info.files.map((p) => ({ path: p, bytes: 1200, script: /\.(py|sh|js|ts)$/.test(p) })),
    };
    return this.stageSkill(c, f.latest ?? o.commit, name);
  }
  private installSkill(token: string, wanted: string | null, replace: boolean): SkillInfo {
    const staged = this.skillPreviews.get(token);
    if (!staged) throw new HttpError(404, "that preview is gone; look at the skill again");
    const p = staged.preview;
    const name = (wanted ?? p.name).trim().toLowerCase();
    if (!/^[a-z0-9][a-z0-9._-]{0,63}$/.test(name)) throw new HttpError(409, `${JSON.stringify(name)} is not a skill name (letters, digits, dots, dashes)`);
    const existing = this.skillNamed(name);
    if (existing && existing.info.source !== "ghost") throw new HttpError(409, `${name} is already one of yours, in ~/.agents/skills; install this one under another name`);
    if (existing && !replace) throw new HttpError(409, `the ${name} skill is already installed`);
    const installed: SkillFixture = {
      info: {
        name,
        description: p.description,
        source: "ghost",
        path: `${GHOST_SKILLS_DIR}/${name}`,
        requires: [],
        missing: [],
        files: p.files.map((f) => f.path),
        problem: null,
        origin: { source: p.source, source_url: p.source_url, skill_path: p.skill_path, commit: p.commit, folder_hash: p.folder_hash, ref: p.ref, installed_at: now() },
      },
      body: staged.body,
    };
    if (existing) this.skills[this.skills.indexOf(existing)] = installed;
    else this.skills.push(installed);
    this.skillPreviews.delete(token);
    this.audited("skills", "install", `skill:${name}`, `${existing ? "Updated" : "Installed"} the ${name} skill from ${p.source} at ${p.commit.slice(0, 7)}.`, "quiet");
    return this.skillList().find((i) => i.name === name)!;
  }

  private removeSkill(name: string) {
    const f = this.skillNamed(name);
    if (!f) throw new HttpError(409, `no skill named ${JSON.stringify(name)}`);
    if (f.info.source !== "ghost") throw new HttpError(409, `${name} lives in ${f.info.source}; Ghost only removes its own`);
    this.skills = this.skills.filter((x) => x !== f);
    this.audited("skills", "remove", `skill:${name}`, `Removed the ${name} skill.`, "quiet");
  }

  // ------------------------------------------------------------------ waiting (ADR 0029)
  private waitingView() {
    // As the daemon does: every change waiting for a yes (`change:<id>`, ADR 0030) and every open
    // question (`question:<id>`, ADR 0051) is an item, the live session's own included.
    const at = new Date().toISOString();
    const extra: WaitingItemView[] = [];
    if (this.pending && !this.waitingItems.some((i) => i.change?.id === this.pending!.id))
      extra.push({ key: `change:${this.pending.id}`, source: "gate", title: `Waiting for your yes: ${this.pending.summary}`, state: "new", first_seen: at, changed_at: at, age_secs: 0, change: this.pending });
    for (const q of this.questions)
      if (q.kind === "question" && q.state === "open" && !this.waitingItems.some((i) => i.key === q.key || i.question?.key === q.key))
        extra.push({ key: q.key, source: q.source, title: q.question, state: "new", first_seen: q.asked_at, changed_at: q.asked_at, age_secs: 0, question: q });
    const all = [...extra, ...this.waitingItems];
    const count = all.filter((i) => i.state === "new" || i.state === "delivered").length;
    return { items: all.map((i) => (i.change ? { ...i, change: this.withOffer(i.change) } : i)), count };
  }
  private markWaiting(key: string, patch: Partial<WaitingItemView>): boolean {
    const i = this.waitingItems.findIndex((x) => x.key === key);
    if (i < 0) return false;
    this.waitingItems[i] = { ...this.waitingItems[i], ...patch };
    this.waitingChanged();
    return true;
  }
  private dropWaiting(key: string) {
    this.waitingItems = this.waitingItems.filter((x) => x.key !== key);
    this.waitingChanged();
  }
  private waitingChanged() {
    const { count } = this.waitingView();
    this.emit({ type: "waiting", count });
    this.pushStatus({ waiting: count });
  }

  // ------------------------------------------------------------------ apps (ADR 0034)
  private connectedApps(): string[] {
    return this.apps.filter((a) => a.view.state === "connected").map((a) => a.view.name);
  }
  /** GET /apps/{name}: each tool at the level the permissions give it now, once the app is connected. */
  private appView(f: AppFixture): AppView {
    const p = this.policy.permissions;
    const name = f.view.name;
    const actions =
      f.view.state === "connected"
        ? f.tools.map((t) => ({ name: t.name, description: t.description, reads: t.reads, level: levelOf(p, name, t.name, t.reads), rule: `${name}.${t.name}`, conditional: conditionalFor(p, name, t.name) }))
        : [];
    return { ...structuredClone(f.view), limits: structuredClone(f.view.limits ?? DEFAULT_LIMITS), actions };
  }
  /** GET /sources: Ghost's own, then each connected app, every operation at the level its name gets. */
  private sourceList(): SourceInfo[] {
    const p = this.policy.permissions;
    const all = [...this.sources, ...this.apps.filter((a) => a.view.state === "connected").map(sourceOf)];
    return all.map((src) => ({ ...src, operations: src.operations.map((op) => ({ ...op, autonomy: AUTONOMY[levelOf(p, src.name, op.name, false)] })) }));
  }
  /** PUT /apps/{name}/limits: the four settings, checked as the daemon checks them. */
  private setLimits(f: AppFixture, b: Record<string, unknown>): AppView {
    const within = (key: string, lo: number, hi: number): number | null => {
      const v = b[key];
      if (v == null) return null;
      if (typeof v !== "number" || v < lo || v > hi) throw new HttpError(422, `${key} is ${lo} to ${hi}`);
      return v;
    };
    const pinned = [...new Set((Array.isArray(b.pinned) ? b.pinned : []).map((p) => String(p).trim()).filter(Boolean))];
    f.view.limits = {
      ...DEFAULT_LIMITS,
      timeout: within("timeout", 1, 3600),
      connect_timeout: within("connect_timeout", 1, 600),
      result_chars: within("result_chars", 1000, 100000),
      pinned,
    };
    this.appsChanged(f.view.name);
    return this.appView(f);
  }
  private appsChanged(changed: string | null, sign_in_url: string | null = null) {
    this.emit({ type: "apps", changed, sign_in_url });
    this.pushStatus({ apps: this.connectedApps() });
  }
  private freeName(base: string): string {
    const taken = new Set(this.apps.map((a) => a.view.name));
    if (!taken.has(base)) return base;
    let n = 2;
    while (taken.has(`${base}-${n}`)) n++;
    return `${base}-${n}`;
  }
  private entryView(e: CatalogSeed): CatalogEntryView {
    const { app, needs_client, ...rest } = structuredClone(e);
    return {
      ...rest,
      listed_by_ghost: e.listed_by_ghost ?? false,
      version: e.version ?? "1.0.0",
      website: e.website ?? null,
      repository: e.repository ?? null,
      suggested_name: this.freeName(app),
      connected: this.apps.filter((a) => a.view.catalog === e.name).map((a) => a.view.name),
      others: [],
    };
  }
  private async catalogPage(search: string, offset: number, limit: number): Promise<CatalogPage> {
    const opt = this.options.catalog ?? (this.scenario.configured ? null : "slow");
    // The first copy arrives 4 seconds after Ghost starts; every request before then waits for it.
    if (opt === "slow") await sleep(Math.max(0, this.bootedAt + 4000 - Date.now()));
    if (opt === "empty" && Date.now() - this.bootedAt < 8000) return { entries: [], total: 0, fetched_at: null, refreshing: true, problem: null };
    const q = search.trim().toLowerCase();
    // As the daemon ranks (#37): the maker's own app whose title matches first, then first-party
    // ones; "io.github." in a name doesn't count. Another publisher's app for a product whose
    // maker's own is among the results folds under it.
    const first = (c: CatalogSeed) => (c.maker && c.title.toLowerCase().includes(q) ? 0 : 1);
    const ranked = q
      ? this.catalog
          .filter((c) => [c.title, c.description, c.name.replace(/^io\.github\./i, "")].some((x) => x.toLowerCase().includes(q)))
          .sort((a, b) => first(a) - first(b) || Number(b.featured) - Number(a.featured))
      : [...this.catalog].sort((a, b) => Number(b.featured) - Number(a.featured));
    const leads = new Set(ranked.filter((c) => c.maker).map((c) => c.name));
    const folded = ranked.filter((c) => !c.maker && c.product_maker && leads.has(c.product_maker));
    const all = ranked.filter((c) => !folded.includes(c));
    return {
      entries: all.slice(offset, offset + limit).map((e) => ({ ...this.entryView(e), others: folded.filter((f) => f.product_maker === e.name).map((f) => this.entryView(f)) })),
      total: all.length,
      fetched_at: new Date(Date.now() - (opt === "problem" ? 3 * 86400000 : 20 * 60000)).toISOString(),
      refreshing: false,
      problem: opt === "problem" ? "Couldn't reach registry.modelcontextprotocol.io: timed out after 20 seconds" : null,
    };
  }
  /** The address a sign-in opens, as the authorization server would hand it back. */
  private signInUrl(name: string, website: string | null | undefined): string {
    const host = website ? new URL(website).host : `${name}.example.com`;
    return `https://${host}/oauth/authorize?client_id=ghost-${hex(8, rand)}&redirect_uri=${encodeURIComponent("http://127.0.0.1:53682/callback")}&response_type=code&state=${hex(16, rand)}`;
  }
  /** Bring an app up a moment later: a sign-in finishes in the browser, a key or a command just connects. */
  private settle(f: AppFixture, after: number, outcome: { problem?: string | null } = {}) {
    this.later(after, () => {
      if (!this.apps.includes(f)) return;
      f.view.sign_in_url = null;
      if (outcome.problem) Object.assign(f.view, { state: "failed", problem: outcome.problem });
      else Object.assign(f.view, { state: "connected", problem: null });
      this.appsChanged(f.view.name);
    });
  }
  private connect(b: AppConnect): AppConnectResult {
    const values = b.values ?? {};
    const made: AppFixture[] = [];
    let website: string | null = null;
    if (b.config != null) {
      let parsed: unknown;
      try {
        parsed = JSON.parse(b.config);
      } catch (e) {
        throw new HttpError(422, `the pasted config: not JSON (${(e as Error).message})`);
      }
      const root = (parsed && typeof parsed === "object" ? ((parsed as Record<string, unknown>).mcpServers ?? parsed) : null) as Record<string, Record<string, unknown>> | null;
      if (!root || typeof root !== "object" || !Object.keys(root).length) throw new HttpError(422, "no apps in it");
      for (const [key, entry] of Object.entries(root)) {
        const name = key.toLowerCase().replace(/[^a-z]+/g, "-").replace(/^-|-$/g, "");
        const secrets = Object.keys({ ...((entry.env as object) ?? {}), ...((entry.headers as object) ?? {}) }).map((k) => `GHOST_APP_${name.toUpperCase().replace(/-/g, "_")}_${k.toUpperCase().replace(/[^A-Z0-9]+/g, "_")}`);
        made.push({
          view: { name, title: key, kind: entry.command ? "local" : secrets.length ? "key" : "custom", state: "connecting", problem: null, catalog: null, icon: null, sign_in_url: null, settings: secrets },
          tools: GENERIC_TOOLS,
        });
      }
    } else if (b.url != null) {
      let u: URL | null = null;
      try {
        u = new URL(b.url);
      } catch {
        u = null;
      }
      if (!u || !/^https?:$/.test(u.protocol)) throw new HttpError(422, "the address must start with https://");
      let name = b.name || u.hostname.toLowerCase().replace(/[^a-z0-9]+/g, "-");
      name = name.replace(/^mcp-/, "").replace(/-com$/, "").replace(/^-+|-+$/g, "").slice(0, 40) || "app";
      const key = (values.key ?? "").trim();
      made.push({
        view: { name, title: values.title || name, kind: key ? "key" : "sign_in", state: "connecting", problem: null, catalog: null, icon: null, sign_in_url: null, settings: key ? [`GHOST_APP_${name.toUpperCase().replace(/-/g, "_")}_KEY`] : [] },
        tools: GENERIC_TOOLS,
      });
      website = `${u.protocol}//${u.host}`;
    } else {
      if (!b.catalog || !b.option) throw new HttpError(422, "give catalog and option, a url, or a config");
      const entry = this.catalog.find((c) => c.name === b.catalog);
      if (!entry) throw new HttpError(404, `${b.catalog} is not in the catalog`);
      const option = entry.options.find((o) => o.id === b.option);
      if (!option) throw new HttpError(422, `${entry.title} has no way to connect called ${b.option}`);
      for (const s of option.settings) if (s.required && !(values[s.key] ?? "").trim() && !s.default) throw new HttpError(422, `${s.label} is required to connect ${entry.title}`);
      const name = b.name || this.freeName(entry.app);
      const env = name.toUpperCase().replace(/-/g, "_");
      const mine = (b.client_id ?? "").trim();
      const client = entry.needs_client ? { ...entry.needs_client, client_id: mine || null, has_secret: !!(b.client_secret ?? "").trim() } : option.kind === "sign_in" ? { client_id: mine || null, has_secret: !!(b.client_secret ?? "").trim(), service: null, make_a_client: null, secret: "optional" as const } : null;
      made.push({
        view: { name, title: entry.title, kind: option.kind, state: "connecting", problem: null, catalog: entry.name, icon: entry.icon ?? null, sign_in_url: null, sign_in_client: client, settings: option.settings.filter((s) => s.secret).map((s) => `GHOST_APP_${env}_${s.key.toUpperCase()}`) },
        tools: TOOLS_BY_CATALOG[entry.name] ?? GENERIC_TOOLS,
      });
      website = entry.website ?? null;
    }
    for (const f of made) {
      if (!/^[a-z][a-z-]*$/.test(f.view.name)) throw new HttpError(422, `'${f.view.name}': a name is lower-case letters and -`);
      if (this.apps.some((a) => a.view.name === f.view.name) && !b.replace) throw new HttpError(409, `an app is already connected as ${f.view.name}`);
    }
    // A key goes into the vault before apps.json changes, and a locked vault refuses it (423); so
    // does one the vault won't take (422), checked first so a refusal changes nothing.
    if (made.some((f) => f.view.kind !== "sign_in" && f.view.settings?.length)) this.requireVault();
    for (const v of Object.values(values)) {
      if (v != null && v.length > 16_000) throw new HttpError(422, "a password is at most 16000 characters");
      if (v != null && /[\n\0]/.test(v)) throw new HttpError(422, "a password is one line");
    }
    for (const f of made) if (f.view.kind !== "sign_in") this.keepPasswords(f.view.settings ?? [], f.view.title);
    let url: string | null = null;
    for (const f of made) {
      this.apps = [...this.apps.filter((a) => a.view.name !== f.view.name), f];
      const c = f.view.sign_in_client;
      if (c?.service && !c.client_id) {
        // Its sign-in lets in only registered apps (ADR 0076): the person's own client is asked for.
        Object.assign(f.view, { state: "needs_client", problem: needsClientSentence(f.view.title, c) });
        continue;
      }
      if (f.view.kind === "sign_in") {
        url = f.view.sign_in_url = this.signInUrl(f.view.name, website);
        this.settle(f, 7000);
      } else this.settle(f, 1400);
    }
    this.appsChanged(made[0]?.view.name ?? null, url);
    return { apps: made.map((f) => this.appView(f)), sign_in_url: url, problems: [] };
  }
  /** DELETE /apps/{name}, as the daemon does it: the passwords Ghost kept for the app (its own
   *  GHOST_APP_ names no other app refers to) are forgotten with it, so while the keyring is
   *  locked nothing changes (423). */
  private disconnect(f: AppFixture): Ack {
    const others = new Set(this.apps.filter((a) => a !== f).flatMap((a) => a.view.settings ?? []));
    const own = (f.view.settings ?? []).filter((n) => n.startsWith("GHOST_APP_") && !others.has(n));
    if (own.length && this.passwords.vault.state !== "open")
      throw new HttpError(423, "Your keyring is locked, so Ghost can’t forget this app’s passwords. Unlock it on Settings › Passwords, then disconnect again.");
    this.apps = this.apps.filter((a) => a !== f);
    if (own.length) {
      this.passwords.passwords = this.passwords.passwords.filter((x) => !own.includes(x.name));
      this.settings = { ...this.settings, secrets: this.settings.secrets.filter((x) => !own.includes(x.name)) };
      this.syncSecrets();
    }
    this.appsChanged(f.view.name);
    return { ok: true, detail: null };
  }
  /* ------------------------------------------------------------- passwords (ADR 0036) */
  /** While the keyring is locked nothing is readable, not even which are set (`set: null`). */
  private passwordsView(): PasswordsView {
    const p = this.passwords;
    const closed = p.vault.state !== "open";
    // A provider's own key is listed once it is set, or while its provider is in use (ADR 0037).
    const inUse = this.model.view().password;
    const listed = p.passwords.filter((x) => !PROVIDER_ONLY.includes(x.name) || (x.set && !closed) || x.name === inUse);
    return {
      ...p,
      passwords: listed.map((x) => (closed ? { ...x, set: null, added: null, updated: null, last_used: null } : { ...x })),
      importable: [...(p.importable ?? [])],
    };
  }
  private requireVault() {
    const v = this.passwords.vault;
    if (v.state !== "open") throw new HttpError(423, `${v.problem ?? "The vault isn’t open"}. Unlock it, then try again.`);
  }
  /** Ghost's own: Set or not on the Settings view too, which the setup checks read. */
  private syncSecrets() {
    const set = new Set(this.passwords.passwords.filter((x) => x.set).map((x) => x.name));
    this.settings = { ...this.settings, secrets: this.settings.secrets.map((x) => ({ ...x, set: set.has(x.name) })) };
  }
  /** Keys a connection saves (POST /apps), into the vault like the daemon's. */
  private keepPasswords(names: string[], usedBy: string) {
    if (!names.length) return;
    this.requireVault();
    for (const name of names) {
      const at = new Date().toISOString();
      const row = this.passwords.passwords.find((x) => x.name === name);
      if (row) Object.assign(row, { set: true, updated: at, used_by: row.used_by.length ? row.used_by : [usedBy] });
      else this.passwords.passwords.push({ name, set: true, ghost: false, used_by: [usedBy], added: at, updated: at, last_used: null, from_environment: false, offered: false });
      if (!this.settings.secrets.some((x) => x.name === name)) this.settings.secrets.push({ name, set: true });
    }
    this.syncSecrets();
  }
  private setPassword(name: string, value: string): PasswordResult {
    if (!/^[A-Z][A-Z0-9_]{0,63}$/.test(name)) throw new HttpError(422, "a password’s name is capital letters, digits and _, starting with a letter");
    if (!value.trim()) throw new HttpError(422, "a password can’t be empty");
    if (/\n/.test(value)) throw new HttpError(422, "a password is one line");
    this.requireVault();
    const at = new Date().toISOString();
    const row = this.passwords.passwords.find((x) => x.name === name);
    if (row) Object.assign(row, { set: true, updated: at, added: row.added ?? at, from_environment: false });
    else this.passwords.passwords.push({ name, set: true, ghost: false, used_by: [], added: at, updated: at, last_used: null, from_environment: false, offered: false });
    this.syncSecrets();
    // The model connection reads its own by name at each session (ADR 0037): no restart.
    return { passwords: this.passwordsView(), restart_required: !!row?.ghost && !isModelOnly(name) };
  }
  private deletePassword(name: string): PasswordResult {
    this.requireVault();
    const row = this.passwords.passwords.find((x) => x.name === name);
    if (!row?.set) throw new HttpError(404, `no password called ${name}`);
    // A name nothing refers to leaves the list; one Ghost or an app names stays, not set.
    if (row.ghost || row.used_by.length) Object.assign(row, { set: false, added: null, updated: null, last_used: null });
    else this.passwords.passwords = this.passwords.passwords.filter((x) => x !== row);
    this.syncSecrets();
    return { passwords: this.passwordsView(), restart_required: row.ghost };
  }
  private async importPasswords(): Promise<PasswordImportResult> {
    this.requireVault();
    await sleep(800);
    const files = this.passwords.importable ?? [];
    const heka = files.some((f) => f.kind === "heka_vault");
    const kept = this.passwords.passwords.filter((x) => x.set).map((x) => x.name);
    const imported = files.length ? ["GITHUB_TOKEN", "HF_TOKEN"].filter((n) => !kept.includes(n)) : [];
    for (const n of imported) {
      const row = this.passwords.passwords.find((x) => x.name === n);
      const at = new Date().toISOString();
      if (row) Object.assign(row, { set: true, added: at, updated: at });
    }
    this.passwords.importable = [];
    this.syncSecrets();
    return {
      imported,
      kept: files.length ? kept : [],
      settings: files.length ? ["ANTHROPIC_BASE_URL"] : [],
      removed: files.filter((f) => f.kind === "file").map((f) => f.path),
      notes: heka
        ? ["~/.config/heka-vault/ghost.env still holds the password Ghost read heka-vault with. Ghost doesn’t read it any more; delete it when nothing else needs it."]
        : files.length
          ? []
          : ["There was nothing to import."],
      passwords: this.passwordsView(),
      restart_required: imported.length > 0,
    };
  }
  /** POST /apps/{name}/sign-in: sign in again, or reconnect an app that isn't connected. */
  private signIn(f: AppFixture): AppConnectResult {
    const problem = f.view.state === "failed" && f.view.kind === "local" ? f.view.problem : null;
    Object.assign(f.view, { state: "connecting", problem: null });
    let url: string | null = null;
    if (f.view.kind === "sign_in") {
      const website = this.catalog.find((c) => c.name === f.view.catalog)?.website;
      url = f.view.sign_in_url = this.signInUrl(f.view.name, website);
      this.settle(f, 7000);
    } else this.settle(f, 1500, { problem });
    this.appsChanged(f.view.name, url);
    return { apps: [this.appView(f)], sign_in_url: url, problems: [] };
  }
  /** PUT /apps/{name}/sign-in-client (ADR 0076): the person's own client, then a sign-in with it. */
  private setSignInClient(f: AppFixture, b: { client_id?: string | null; client_secret?: string | null; forget_secret?: boolean | null }): AppConnectResult {
    if (f.view.kind !== "sign_in") throw new HttpError(422, "a client ID is for an app Ghost signs in to");
    const id = (b.client_id ?? "").trim();
    const secret = (b.client_secret ?? "").trim();
    if (!id && secret) throw new HttpError(422, "a client secret goes with a client ID");
    if (secret && b.forget_secret) throw new HttpError(422, "give a new client secret or forget the stored one, not both");
    if (/\s/.test(id)) throw new HttpError(422, "a client ID has no spaces in it");
    const was = f.view.sign_in_client ?? { client_id: null, has_secret: false, service: null, make_a_client: null, secret: "optional" as const };
    // An empty secret keeps the stored one; only forget_secret takes it away (as the daemon).
    const hasSecret = !id ? false : secret ? true : b.forget_secret ? false : was.has_secret;
    f.view.sign_in_client = { ...was, client_id: id || null, has_secret: hasSecret };
    if (!id && was.service) {
      Object.assign(f.view, { state: "needs_client", problem: needsClientSentence(f.view.title, was), sign_in_url: null });
      this.appsChanged(f.view.name);
      return { apps: [this.appView(f)], sign_in_url: null, problems: [] };
    }
    return this.signIn(f);
  }
  /** PUT /permissions: the mode, whole lists, or one rule moved; only [permissions] is rewritten. */
  private updatePermissions(u: PermissionsUpdate): PermissionsView {
    let p: PermissionsView = { ...this.policy.permissions };
    if (u.mode != null) {
      if (!["open", "ask", "read-only"].includes(u.mode)) throw new HttpError(422, `'${u.mode}' is not a mode: open, ask or read-only`);
      p.mode = u.mode;
    }
    for (const list of LISTS) {
      const v = u[list];
      if (v == null) continue;
      p[list] = v.map((r) => {
        try {
          return ruleText(parseRule(r));
        } catch (e) {
          throw new HttpError(422, `${list}: ${(e as Error).message}`);
        }
      });
    }
    if (u.set) p = withRule(p, u.set.rule, u.set.level ?? null);
    this.policy = { ...this.policy, exists: true, permissions: p, text: renderPolicy(p, this.policy.routes) };
    this.appsChanged(null);
    return p;
  }

  // ------------------------------------------------------------------ router
  async handle(method: string, path: string, query: URLSearchParams, body: unknown): Promise<unknown> {
    const b = (body ?? {}) as Record<string, unknown>;
    const m = (re: RegExp) => re.exec(path);
    let r: RegExpExecArray | null;

    if (method === "GET" && path === "/status") return this.snapshot();
    if (path.startsWith("/hear")) {
      const answer = await this.hear.handle(method, path, query, b);
      if (answer !== undefined) return answer;
    }
    if (method === "GET" && path === "/uninstall") return uninstallView();
    if (path === "/memory" || path === "/memory/history") {
      const answer = this.memory.handle(method, path, query);
      if (answer !== undefined) return answer;
    }
    if (path === "/developer/meter" || path === "/developer/checks") {
      const answer = this.devLive.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (path.startsWith("/debug-audio") || path.startsWith("/developer") || path.startsWith("/diagnose")) {
      const answer = this.developer.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (path.startsWith("/subscriptions")) {
      const answer = this.subscriptions.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (path.startsWith("/dictation/key")) {
      const answer = await this.dictation.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (path.startsWith("/reports")) {
      const answer = this.reports.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (path.startsWith("/wake/takes")) {
      const answer = this.wakeTakes.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    if (method === "GET" && path === "/first-meeting") return { armed: this.firstMeeting };
    if (method === "PUT" && path === "/first-meeting") {
      if (typeof b.armed !== "boolean") throw new HttpError(422, "armed is required");
      this.firstMeeting = b.armed;
      if (b.armed) this.planHeyGhost();
      return { armed: this.firstMeeting };
    }
    if (method === "GET" && path === "/listening") return this.listeningView();
    if (method === "PUT" && path === "/listening") return this.setListening(b);
    if (method === "POST" && path === "/wake") {
      // ADR 0057: a voice session would open the microphone; typed words still open one.
      if (this.status.not_listening && !(typeof b.text === "string" && b.text)) throw new HttpError(409, "Ghost isn’t listening. Turn listening on to talk to it.");
      this.wake(typeof b.conversation === "string" ? b.conversation : null);
      if (typeof b.text === "string" && b.text) this.say(b.text);
      return { ok: true };
    }
    if (method === "POST" && path === "/sleep") return this.sleepNow(), { ok: true };
    if (method === "POST" && path === "/session/say") {
      this.requireReady();
      this.say(String(b.text ?? ""), typeof b.conversation === "string" ? b.conversation : null);
      return { ok: true };
    }
    if (method === "GET" && path === "/session/turns") return this.turns;
    if (method === "GET" && path === "/proposals/pending") return this.live();
    if (method === "POST" && path === "/proposals/pending/confirm") return this.confirm();
    if (method === "POST" && path === "/proposals/pending/cancel") {
      if (!this.pending) throw new HttpError(409, "Nothing is waiting for your okay.");
      this.settlePending("cancelled", { reason: "ui" });
      this.reply("Okay, I won't.");
      return { ok: true };
    }
    if (method === "GET" && path === "/waiting") return this.waitingView();
    if (method === "GET" && path === "/questions") return { questions: this.questions };
    if (method === "GET" && path === "/activity") return this.storedActivity((query.get("sessions") ?? "").split(",").filter(Boolean));
    const called = /^\/calls\/([^/]+)$/.exec(path);
    if (called && method === "GET") {
      const got = this.callResults.get(decodeURIComponent(called[1]));
      if (!got) throw new HttpError(404, "that call's result is no longer kept");
      return got;
    }
    if (method === "POST" && path === "/questions/answer") {
      const q = this.questions.find((x) => x.key === b.key);
      if (!q) throw new HttpError(404, "There's no question with that key.");
      if (q.state !== "open") throw new HttpError(409, "That question is already settled.");
      const text = String(b.text ?? "");
      const answered: QuestionView = { ...q, state: "answered", answer: text, choice: q.choices.includes(text) ? text : null, answered_at: now(), answered_via: "desktop" };
      this.questions = this.questions.map((x) => (x.key === q.key ? answered : x));
      this.emit({ type: "question", question: answered });
      return { question: answered };
    }
    if (method === "POST" && path === "/waiting/ack") return { ok: this.markWaiting(String(b.key ?? ""), { state: "acknowledged", acknowledged_at: now() }) };
    if (method === "POST" && path === "/waiting/snooze") {
      const until = new Date(Date.now() + Number(b.minutes ?? 30) * 60000).toISOString();
      return { ok: this.markWaiting(String(b.key ?? ""), { state: "snoozed", snoozed_until: until }) };
    }
    if ((r = m(/^\/proposals\/([^/]+)\/always$/)) && method === "POST") return this.decideAlways(r[1], b.choice);
    if (method === "GET" && path === "/permissions/choices") return this.choices;
    if ((r = m(/^\/permissions\/choices\/(\d+)$/)) && method === "DELETE") return this.removeChoice(Number(r[1]));
    if ((r = m(/^\/proposals\/([^/]+)\/(confirm|cancel)$/))) {
      const item = this.waitingItems.find((i) => i.change?.id === r![1]);
      if (!item) throw new HttpError(409, "that change isn't waiting");
      this.dropWaiting(item.key);
      if (r[2] === "cancel") return { ok: true };
      return { proposal_id: r[1], target: item.change!.target, status: "success", applied: [item.change!.summary], summary: `Applied on ${item.change!.target}.` } satisfies OutcomeView;
    }
    if (method === "GET" && path === "/reach") {
      const since = query.get("since");
      if (!since) throw new HttpError(422, "since is required");
      return this.reach.view(since, query.get("until"), (query.get("sessions") ?? "").split(",").filter(Boolean));
    }
    if (method === "GET" && path === "/audit") {
      let items = this.audit;
      // A stretch of time (ADR 0060).
      const since = query.get("since"), until = query.get("until");
      if (since) items = items.filter((e) => e.created_at >= since);
      if (until) items = items.filter((e) => e.created_at < until);
      const source = query.get("source"), status = query.get("status"), sid = query.get("session_id");
      if (source) items = items.filter((e) => e.source === source);
      if (status) items = items.filter((e) => e.status === status);
      if (sid) items = items.filter((e) => e.session_id === sid);
      const limit = Number(query.get("limit") ?? 50), offset = Number(query.get("offset") ?? 0);
      return { items: items.slice(offset, offset + limit), total: items.length, limit, offset };
    }

    if (method === "GET" && path === "/sources") return this.sourceList();
    if (method === "GET" && path === "/apps") return this.apps.map((a) => this.appView(a));
    if (method === "POST" && path === "/apps") return this.connect(b as AppConnect);
    if ((r = m(/^\/apps\/([^/]+)(\/sign-in-client|\/sign-in|\/limits)?$/))) {
      const name = decodeURIComponent(r[1]);
      const f = this.apps.find((a) => a.view.name === name);
      if (!f) throw new HttpError(404, `no app called '${name}'`);
      if (method === "GET" && !r[2]) return this.appView(f);
      if (method === "POST" && r[2] === "/sign-in") return this.signIn(f);
      if (method === "PUT" && r[2] === "/sign-in-client") return this.setSignInClient(f, b as { client_id?: string | null; client_secret?: string | null });
      if (method === "PUT" && path.endsWith("/limits")) return this.setLimits(f, b);
      if (method === "DELETE" && !r[2]) return this.disconnect(f);
    }
    if (method === "GET" && path === "/catalog") return this.catalogPage(query.get("search") ?? "", Number(query.get("offset") ?? 0), Number(query.get("limit") ?? 40));
    if (method === "GET" && (r = m(/^\/catalog\/(.+)$/))) {
      const name = decodeURIComponent(r[1]);
      const e = this.catalog.find((c) => c.name === name);
      if (!e) throw new HttpError(404, `${name} is not in the catalog`);
      return this.entryView(e);
    }
    if (method === "GET" && path === "/permissions") return this.policy.permissions;
    if (method === "PUT" && path === "/permissions") return this.updatePermissions(b as PermissionsUpdate);
    if (method === "GET" && path === "/policy") return this.policy;
    if (method === "PUT" && path === "/policy") {
      const u = b as PolicyUpdate;
      if (u.text != null) {
        // As the daemon does: the file is read before it is written, and refused when it can't be.
        const permissions = readPolicyText(u.text, this.policy.path);
        // ADR 0070: a save made from an older copy of the file is refused, never written over a rule set meanwhile.
        if (u.base != null && u.base !== this.policy.text) throw new HttpError(409, "The file changed since you opened it (a rule was set meanwhile). Nothing was saved: reload it and make your edit again.");
        this.policy = { ...this.policy, text: u.text, exists: true, permissions };
        this.appsChanged(null);
      } else if (u.routes) {
        if (u.routes.escalate_after < 1) throw new HttpError(422, "[routes].escalate_after is a whole number from 1 to 1440");
        const routes = { ...u.routes, enabled: (["digest", "desk", "desktop", "phone", "call", "sms", "whatsapp"] as const).filter((x) => u.routes!.enabled.includes(x)) };
        this.policy = { ...this.policy, routes, exists: true, text: renderPolicy(this.policy.permissions, routes) };
      }
      return { applied: true, policy: this.policy };
    }
    if (method === "GET" && path === "/settings") return this.settings;
    if (method === "PUT" && path === "/settings") {
      const u = b as SettingsUpdate;
      const applied: string[] = [];
      let restart = false;
      for (const [k, v] of Object.entries(u.values ?? {})) {
        if (v == null) delete this.settings.values[k];
        else this.settings.values[k] = v;
        if (k.startsWith("GHOST_WAKE") || isConnectionKey(k) || k === "GHOST_VOICE_MODE" || k.startsWith("GHOST_REALTIME_")) applied.push(k);
        else restart = true;
      }
      for (const [k, v] of Object.entries(u.secrets ?? {})) {
        const s = this.settings.secrets.find((x) => x.name === k);
        if (s) s.set = v != null && v !== "";
        restart = true;
      }
      this.settings = { ...this.settings, values: { ...this.settings.values }, secrets: [...this.settings.secrets] };
      return { applied, restart_required: restart, settings: this.settings };
    }
    if (method === "GET" && path === "/passwords") return this.passwordsView();
    if (method === "PUT" && (r = m(/^\/passwords\/([^/]+)$/))) return this.setPassword(decodeURIComponent(r[1]), (b as { value?: string })?.value ?? "");
    if (method === "DELETE" && (r = m(/^\/passwords\/([^/]+)$/))) return this.deletePassword(decodeURIComponent(r[1]));
    if (method === "POST" && path === "/passwords/unlock") {
      await sleep(900); // the keyring's own prompt, answered
      if (this.passwords.vault.state === "locked") {
        this.passwords.vault = { ...this.passwords.vault, state: "open", problem: null };
        this.dropWaiting("passwords:locked");
      }
      return this.passwordsView();
    }
    if (method === "POST" && path === "/passwords/import") return this.importPasswords();
    if (method === "GET" && path === "/model") return this.model.view();
    if (method === "POST" && path === "/model/models") return await sleep(300), this.model.list(b as ModelDraft);
    if (method === "POST" && path === "/model/check") return await sleep(1400), this.model.check(b as ModelDraft);
    if (method === "GET" && path === "/model/check") return { check: this.model.last };
    if (method === "POST" && path === "/model/sign-in") return this.model.startSignIn();
    if (method === "GET" && path === "/voice/realtime") return this.realtime.view();
    if (method === "POST" && path === "/voice/realtime/check") return await sleep(1100), this.realtime.check();
    if (method === "GET" && path === "/devices") return this.devices;
    if (method === "POST" && path === "/setup/echo-cancel") {
      await sleep(700);
      const uninstall = query.get("uninstall") === "true";
      this.devices = { ...this.devices, echo_cancel_active: !uninstall, echo_cancel_source_present: !uninstall };
      return { ok: true, detail: uninstall ? "Removed the ghost.mic echo-cancel source." : "Installed ghost.mic." };
    }
    if (method === "GET" && path === "/setup/models") return this.models;
    if (method === "GET" && path === "/speech-models") return this.speech();
    if (method === "POST" && path === "/speech-models/fetch") return (this.speechStarted ??= Date.now()), this.speech();
    if (method === "GET" && path === "/voices") return this.voices;
    if (method === "POST" && (r = m(/^\/voices\/([^/]+)\/sample$/))) {
      this.requireReady();
      await sleep(900);
      return { ok: true, detail: `Spoke a sample in ${decodeURIComponent(r[1])}.` };
    }

    if (method === "GET" && path === "/skill-catalog") return this.searchSkills(query.get("search") ?? "");
    if (method === "POST" && path === "/skill-catalog/preview") return this.previewSkill(String(b.source ?? ""), typeof b.skill === "string" ? b.skill : null);
    if (method === "POST" && path === "/skill-catalog/install") return this.installSkill(String(b.token ?? ""), typeof b.name === "string" ? b.name : null, b.replace === true);
    if (method === "GET" && path === "/skill-catalog/updates") return this.skillUpdates();
    if (method === "POST" && (r = m(/^\/skill-catalog\/updates\/([^/]+)$/))) return this.previewSkillUpdate(decodeURIComponent(r[1]));
    if (method === "GET" && path === "/skills") return this.skillList();
    if (method === "POST" && path === "/skills") return this.addSkill(String(b.path ?? ""), typeof b.name === "string" ? b.name : null, b.replace === true);
    if ((r = m(/^\/skills\/([^/]+)$/))) {
      const name = decodeURIComponent(r[1]);
      if (method === "GET") {
        const f = this.skillNamed(name);
        if (!f) throw new HttpError(404, `no skill ${JSON.stringify(name)}`);
        return { name: f.info.name, body: f.body, files: [...f.info.files] };
      }
      if (method === "DELETE") return this.removeSkill(name), { ok: true, detail: null };
    }

    if (method === "GET" && path === "/rules") return structuredClone(this.rules);
    if (method === "POST" && path === "/rules") return this.addRule(String(b.text ?? ""));
    if (method === "GET" && path === "/outputs") return structuredClone(this.outputs);
    if (method === "GET" && path === "/watches") return structuredClone(this.watching);
    if ((r = m(/^\/watches\/([^/]+)(\/pause|\/resume)?$/)) && (method === "POST" || method === "DELETE")) {
      // ADR 0052: the operator's say over a watch an agent made; their own are the file's.
      const name = decodeURIComponent(r[1]);
      const w = this.watching.watches.find((x) => x.name === name);
      if (!w) throw new HttpError(404, `there is no watch called ${name}`);
      if (!w.made_by) throw new HttpError(409, `${name} is your own watch: change it in watches.json`);
      if (method === "DELETE" && !r[2]) this.watching = { ...this.watching, watches: this.watching.watches.filter((x) => x !== w) };
      else if (r[2] === "/pause") w.paused = true;
      else if (r[2] === "/resume") w.paused = false;
      return structuredClone(this.watching);
    }
    {
      const answer = this.schedules.handle(method, path, query, b);
      if (answer !== undefined) return answer;
    }

    if (path.startsWith("/other-tools")) {
      const answer = this.otherTools.handle(method, path, b);
      if (answer !== undefined) return answer;
    }
    // Outside tools (ADR 0048): a token is made up here and shown once, as the daemon does.
    if (method === "GET" && path === "/clients") return this.clientsView();
    if (method === "POST" && path === "/clients") {
      const name = String(b.name ?? "");
      if (!/^[a-z0-9]([a-z0-9-]{0,38}[a-z0-9])?$/.test(name)) throw new HttpError(422, "a client's name is lowercase letters, digits and hyphens");
      if (this.clients.some((c) => c.name === name)) throw new HttpError(409, `there is already a client called ${name}; remove it first for a new token`);
      const title = name
        .split("-")
        .map((w) => w[0].toUpperCase() + w.slice(1))
        .join(" ");
      const client: ClientView = { name, title, created_at: new Date().toISOString(), last_used_at: null };
      this.clients = [...this.clients, client].sort((x, y) => x.name.localeCompare(y.name));
      const token = `ghost.${name}.mock-token-shown-once-0123456789abcdefghijk`;
      const url = "http://127.0.0.1:47824/mcp";
      const config = b.command
        ? { mcpServers: { ghost: { command: "ghostd", args: ["mcp", "serve", "--client", name] } } }
        : { mcpServers: { ghost: { type: "http", url, headers: { Authorization: `Bearer ${token}` } } } };
      return {
        client,
        token,
        claude_code: b.command ? `claude mcp add ghost -- ghostd mcp serve --client ${name}` : `claude mcp add --transport http ghost ${url} --header "Authorization: Bearer ${token}"`,
        config_json: JSON.stringify(config, null, 2),
        note: null,
        clients: this.clientsView(),
      };
    }
    const clientPath = path.match(/^\/clients\/([^/]+)$/);
    if (method === "DELETE" && clientPath) {
      const name = decodeURIComponent(clientPath[1]);
      if (!this.clients.some((c) => c.name === name)) throw new HttpError(404, `no client called ${name}`);
      this.clients = this.clients.filter((c) => c.name !== name);
      return this.clientsView();
    }

    if (method === "GET" && path === "/phone") return this.phone;
    if (method === "POST" && path === "/phone/pairing") return this.newPairing();
    if (method === "DELETE" && path === "/phone") {
      if (!this.phone.device) return { ok: true, detail: "No phone was paired." };
      const name = this.phone.device.name;
      this.phone = { ...this.phone, device: null };
      if (this.status.session_id && this.status.session_origin === "phone") this.sleepNow();
      return { ok: true, detail: `Forgot ${name}.` };
    }

    if (method === "GET" && path === "/conversations") {
      let out = [...this.agents.values()].map((l) => this.view(l.detail));
      const retired = query.get("retired");
      if (retired != null) out = out.filter((a) => (a.retired_at != null) === (retired === "true"));
      return out;
    }
    if (method === "POST" && path === "/conversations") {
      const name = String(b.name ?? "").trim();
      if (!name) throw new HttpError(422, "An agent needs a name.");
      const slug = slugOf(name);
      if (this.agents.has(slug)) throw new HttpError(409, `There is already an agent called ${name}.`);
      // seed_from: a retired agent's memory is the new one's starting memory, a handoff to edit.
      let memory = typeof b.memory === "string" ? b.memory : "";
      const seed = typeof b.seed_from === "string" && b.seed_from ? this.agents.get(b.seed_from) : null;
      if (b.seed_from && !seed) throw new HttpError(422, `No agent called ${String(b.seed_from)} to start from.`);
      if (seed) memory = seed.detail.memory;
      const own = typeof b.voice === "string" && !!b.voice;
      const detail: ConversationDetail = {
        id: newId(), slug, name, aliases: (b.aliases as string[]) ?? [], job: String(b.job ?? ""),
        voice: own ? (b.voice as string) : this.ghostVoice(), speed: (b.speed as number) ?? 1, own_voice: own,
        persona: String(b.persona ?? ""), memory, notes: [], created_at: now(), last_active_at: null, retired_at: null, active: false, is_ghost: false,
        look: typeof b.look === "string" && parseLook(b.look) ? b.look : null,
        turn_count: 0, compactions: memory ? 1 : 0, dir: `${CONFIG_DIR}/agents/${slug}`,
      };
      this.agents.set(slug, { detail, turns: [], compactions: memory ? [{ id: newId(), at: now(), source: "manual", summary: memory, through_turn_id: null }] : [] });
      this.audited("conversations", "create", `agent:${slug}`, `On ${slug.replace(/-/g, " ")}: hire ${JSON.stringify(name)}${detail.job ? ` for ${detail.job}` : ""}${seed ? " with a handoff memory" : ""}.`);
      this.conversationEvent(slug);
      return detail;
    }
    if ((r = m(/^\/conversations\/([^/]+)(\/[a-z]+)?$/))) {
      const slug = decodeURIComponent(r[1]);
      const sub = r[2] ?? "";
      const l = this.agent(slug);
      const d = l.detail;
      const spoken = slug.replace(/-/g, " ");
      if (method === "GET" && sub === "") return d;
      if (method === "GET" && sub === "/turns") return l.turns.slice(-Number(query.get("limit") ?? 200));
      if (method === "GET" && sub === "/compactions") return l.compactions;
      if (method === "PATCH" && sub === "") {
        if (d.retired_at) throw new HttpError(409, `${d.name} is retired. Rehire it to change it.`);
        if (d.is_ghost && typeof b.name === "string" && slugOf(b.name) !== slug) throw new HttpError(409, "Ghost keeps its name");
        // A look, as the daemon checks it: a known shape and colour, "" back to the slug's; never Ghost's.
        if (typeof b.look === "string") {
          if (d.is_ghost) throw new HttpError(422, "Ghost is always Wisp");
          if (b.look && !parseLook(b.look)) throw new HttpError(422, "a shape (wisp, drop, bell, cloud, lantern, star, moth), a colon and a colour 0 to 7");
          d.look = b.look || null;
        }
        for (const k of ["name", "aliases", "job", "speed", "persona", "memory", "notes"] as const) {
          if (b[k] != null) (d as unknown as Record<string, unknown>)[k] = b[k];
        }
        if (typeof b.voice === "string") {
          d.own_voice = b.voice !== "";
          d.voice = b.voice || this.ghostVoice();
        }
        if (typeof b.memory === "string") {
          d.compactions += 1;
          l.compactions.unshift({ id: newId(), at: now(), source: "edit", summary: b.memory, through_turn_id: null });
        }
        this.audited("conversations", "update", `agent:${slug}`, `On ${spoken}: updated ${Object.keys(b).join(", ")}.`);
        this.conversationEvent(slug);
        return d;
      }
      // Retire and rehire: announce-level, nothing is destroyed.
      if (method === "POST" && sub === "/retire") {
        if (d.is_ghost) throw new HttpError(409, "Ghost stays; it is where every wake lands");
        if (d.active) throw new HttpError(409, "Switch away from this agent before retiring it.");
        if (!d.retired_at) {
          d.retired_at = now();
          this.audited("conversations", "retire", `agent:${slug}`, `On ${spoken}: retire the agent.`);
          this.conversationEvent(slug);
        }
        return { ok: true, detail: `Retired ${d.name}.` };
      }
      if (method === "POST" && sub === "/rehire") {
        if (d.retired_at) {
          d.retired_at = null;
          this.audited("conversations", "rehire", `agent:${slug}`, `On ${spoken}: bring the agent back.`);
          this.conversationEvent(slug);
        }
        return { ok: true, detail: `${d.name} is back.` };
      }
      if (method === "POST" && sub === "/notes") {
        d.notes = [...d.notes, String(b.text ?? "")];
        this.audited("conversations", "remember", `agent:${slug}`, `On ${spoken}: remember: ${b.text}.`);
        this.conversationEvent(slug);
        return d;
      }
      if (method === "DELETE" && sub === "") {
        if (d.is_ghost) throw new HttpError(409, "Ghost stays; it is where every wake lands");
        if (d.active) throw new HttpError(409, "Switch away from this agent before deleting it.");
        this.agents.delete(slug);
        this.audited("conversations", "delete", `agent:${slug}`, `On ${spoken}: delete the agent.`, "confirm");
        this.conversationEvent(slug);
        return { ok: true };
      }
      if (method === "POST" && sub === "/reset") {
        if (d.active) throw new HttpError(409, "Switch away from this agent before resetting it.");
        Object.assign(d, { memory: "", notes: [], turn_count: 0, compactions: 0 });
        l.turns = [];
        l.compactions = [];
        this.audited("conversations", "reset", `agent:${slug}`, `On ${spoken}: reset: forget everything.`, "confirm");
        this.conversationEvent(slug);
        return { ok: true };
      }
      if (method === "POST" && sub === "/switch") return this.switchTo(slug), { ok: true };
      if (method === "POST" && sub === "/compact") {
        if (!d.active) throw new HttpError(409, "Compaction runs in a live session with this agent.");
        this.later(1500, () => {
          const summary = `${d.memory}\nCompacted ${new Date().toLocaleString()}: ${l.turns.length} turns folded in.`.trim();
          d.memory = summary;
          d.compactions += 1;
          l.turns.forEach((t) => (t.compacted = true));
          l.compactions.unshift({ id: newId(), at: now(), source: "operator", summary, through_turn_id: l.turns.length });
          this.conversationEvent(slug);
        });
        return { ok: true, detail: "Compaction started." };
      }
    }
    throw new HttpError(404, `The mock has no route for ${method} ${path}.`);
  }

  private clientsView(): ClientsView {
    return { clients: structuredClone(this.clients), listening: ["127.0.0.1:47824"], problem: null };
  }

  // ------------------------------------------------------------------ phone (ADR 0016)
  /** A fresh six-digit code that replaces the last one; with ?phone=pairs the phone spends it. */
  private newPairing(): PhonePairing {
    if (!this.phone.address) throw new HttpError(409, "the phone listener is off (set GHOST_PHONE_LISTEN)");
    const code = String(Math.floor(rand() * 1_000_000)).padStart(6, "0");
    const ttl = this.options.codeTtlSecs ?? 120;
    const addresses = this.phone.addresses?.length ? this.phone.addresses : [this.phone.address];
    const p: PhonePairing = { code, address: this.phone.address, addresses, expires_at: new Date(Date.now() + ttl * 1000).toISOString(), link: pairLink(code, addresses) };
    this.pairing = p;
    const after = this.options.pairsAfterMs ?? 0;
    if (after > 0) {
      this.later(after, () => {
        if (this.pairing?.code !== code || Date.now() > new Date(p.expires_at).getTime()) return;
        this.pairing = null;
        // The phone's first /hello comes in on the home address, right after it pairs.
        const device = { id: hex(12, rand), name: "Pixel 9", paired_at: now(), last_seen: now(), last_address: addresses[0], last_network: "home" as const };
        this.phone = { ...this.phone, device };
      });
    }
    return p;
  }

  dispose() {
    this.hear.dispose();
    this.dictation.dispose();
    for (const t of this.timers) clearTimeout(t);
    if (this.voiceTimer) clearInterval(this.voiceTimer);
    if (this.reachTimer) clearInterval(this.reachTimer);
    this.voiceTimer = null;
    this.reachTimer = null;
    this.siteLoopAt = null;
    this.listeners.clear();
  }
}

/** A believable result for a tool the mock calls live (ADR 0058's preview). */
function resultFor(name: string): string {
  if (/issue_list|search/.test(name))
    return JSON.stringify({ issues: [{ number: 212, title: "Invoice PDFs round euro totals down a cent", labels: ["billing"] }, { number: 208, title: "Annual plan shows the monthly price on the receipt", labels: ["billing", "needs-review"] }, { number: 77, title: "Nightly ledger export failed twice", repo: "ghost-mock/infra" }] }, null, 2);
  if (/issue_read/.test(name)) return JSON.stringify({ number: 163, title: "Typo in the footer", state: "open", author: "dana", comments: 2 }, null, 2);
  if (/_(write|close|create|update|delete)$/.test(name)) return JSON.stringify({ ok: true, status: "success", summary: "closed the issue" }, null, 2);
  return JSON.stringify({ ok: true }, null, 2);
}
