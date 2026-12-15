/**
 * Typed client for the Ghost control API (ADR 0013).
 *
 * The daemon listens on a Unix socket, which a browser or a WebView cannot open directly,
 * so this package is transport-agnostic: give it a `fetch` and a way to open the event
 * stream. Two transports ship with it:
 *
 *  - `httpTransport(baseUrl)`: plain fetch + WebSocket. Used in development, where Vite's
 *    dev server proxies `/api` and `/api/events` to the socket.
 *  - `tauriTransport()` (in apps/desktop): Tauri commands that talk to the socket from Rust.
 *
 * Everything typed here comes from `schema.d.ts`, generated from packages/api/openapi.json.
 * Never hand-edit the schema; run `pnpm gen`.
 */
import createClient, { type Client } from "openapi-fetch";

import type { components, paths } from "./schema";

export type Schemas = components["schemas"];
export type Status = Schemas["Status"];
export type Build = Schemas["Build"];
export type Phase = Schemas["Phase"];
export type NotListening = Schemas["NotListening"];
export type DebugAudioMark = Schemas["DebugAudioMark"];
export type DebugAudioView = Schemas["DebugAudioView"];
export type SwitchView = Schemas["SwitchView"];
export type SwitchesView = Schemas["SwitchesView"];
export type SwitchesResult = Schemas["SwitchesResult"];
export type DiagnoseRequest = Schemas["DiagnoseRequest"];
/** One turn of a live session, timed (Developer's timing overlay). Numbers only. */
export type TimingView = Schemas["TimingView"];
/** One reading of Developer's microphone meter: levels and decisions by kind, never words. */
export type MeterView = Schemas["MeterView"];
export type MeterDecisionView = Schemas["MeterDecisionView"];
export type MeterLeaseView = Schemas["MeterLeaseView"];
export type ChecksView = Schemas["ChecksView"];
/** What the daemon's memory is made of now, and its 15-minute samples (#196). Numbers only. */
export type MemoryView = Schemas["MemoryView"];
export type MemoryHistoryView = Schemas["MemoryHistoryView"];
export type MemorySampleView = Schemas["MemorySampleView"];
export type ModelLoadView = Schemas["ModelLoadView"];
export type CheckLine = Schemas["CheckLine"];
export type ReportTestView = Schemas["ReportTestView"];
export type DiagnosePreview = Schemas["DiagnosePreview"];
export type DiagnosePart = Schemas["DiagnosePart"];
export type DiagnoseSaved = Schemas["DiagnoseSaved"];
export type ListeningView = Schemas["ListeningView"];
export type Turn = Schemas["Turn"];
export type PendingProposal = Schemas["PendingProposal"];
export type OutcomeView = Schemas["OutcomeView"];
export type AlwaysOffer = Schemas["AlwaysOffer"];
export type AlwaysChoice = Schemas["AlwaysChoice"];
export type AlwaysResult = Schemas["AlwaysResult"];
export type PermissionChoiceView = Schemas["PermissionChoiceView"];
export type AuditPage = Schemas["AuditPage"];
export type AuditEntry = Schemas["AuditEntry"];
export type SourceInfo = Schemas["SourceInfo"];
export type OperationInfo = Schemas["OperationInfo"];
export type ReadToolInfo = Schemas["ReadToolInfo"];
/** A connected app (ADR 0034): how it is reached, whether it is up, what each tool may do. */
export type AppView = Schemas["AppView"];
export type AppAction = Schemas["AppAction"];
export type AppLimits = Schemas["AppLimits"];
export type AppConnect = Schemas["AppConnect"];
export type SignInClientView = Schemas["SignInClientView"];
export type AppConnectResult = Schemas["AppConnectResult"];
export type CatalogPage = Schemas["CatalogPage"];
export type CatalogEntryView = Schemas["CatalogEntryView"];
export type CatalogOption = Schemas["CatalogOption"];
export type CatalogPublisher = Schemas["CatalogPublisher"];
export type CatalogMaker = Schemas["CatalogMaker"];
export type CatalogSetting = Schemas["CatalogSetting"];
/** `[permissions]` in policy.toml: everything runs unless a rule blocks it or asks first. */
export type PermissionsView = Schemas["PermissionsView"];
export type PermissionsUpdate = Schemas["PermissionsUpdate"];
export type PermissionLevel = Schemas["RuleSet"]["level"];
export type PolicyView = Schemas["PolicyView"];
export type PolicyUpdate = Schemas["PolicyUpdate"];
export type PolicyResult = Schemas["PolicyResult"];
export type SettingsView = Schemas["SettingsView"];
export type SettingsUpdate = Schemas["SettingsUpdate"];
export type SettingsResult = Schemas["SettingsResult"];
/** Ghost's vault (ADR 0036): names and metadata only; a value never comes back. */
export type PasswordsView = Schemas["PasswordsView"];
export type PasswordInfo = Schemas["PasswordInfo"];
export type PasswordResult = Schemas["PasswordResult"];
export type PasswordImportResult = Schemas["PasswordImportResult"];
export type VaultView = Schemas["VaultView"];
/** The model connection (ADR 0037): a provider, its model, the Password's name. */
export type ModelConnectionView = Schemas["ModelConnectionView"];
export type ModelProviderView = Schemas["ModelProviderView"];
export type ModelDraft = Schemas["ModelDraft"];
export type ModelListView = Schemas["ModelListView"];
export type ModelCheckView = Schemas["ModelCheckView"];
export type RealtimeView = Schemas["RealtimeView"];
export type RealtimeCheckView = Schemas["RealtimeCheckView"];
export type RealtimeProviderView = Schemas["RealtimeProviderView"];
export type RealtimeSpendView = Schemas["RealtimeSpendView"];
export type ModelCheckModel = Schemas["ModelCheckModel"];
export type ModelCheckVerdict = Schemas["ModelCheckVerdict"];
export type ModelCheckLatest = Schemas["ModelCheckLatest"];
export type ModelSignInResult = Schemas["ModelSignInResult"];
export type DevicesView = Schemas["DevicesView"];
/** The microphone path (ADR 0064): the machine's case, what Ghost listens on, its health. */
export type MicrophoneView = Schemas["MicrophoneView"];
export type ModelsView = Schemas["ModelsView"];
export type SpeechModelsView = Schemas["SpeechModelsView"];
export type Ack = Schemas["Ack"];
/** An agent (ADR 0014, ADR 0035): a conversation with a persona and a job. The wire keeps the word conversation. */
export type ConversationView = Schemas["ConversationView"];
export type ConversationDetail = Schemas["ConversationDetail"];
export type ConversationCreate = Schemas["ConversationCreate"];
export type ConversationUpdate = Schemas["ConversationUpdate"];
export type TurnView = Schemas["TurnView"];
export type CompactionView = Schemas["CompactionView"];
export type VoiceInfo = Schemas["VoiceInfo"];
/** An outside tool the operator connected to Ghost (ADR 0048). Never its token. */
export type ClientView = Schemas["ClientView"];
export type ClientsView = Schemas["ClientsView"];
export type OtherToolsView = Schemas["OtherToolsView"];
export type OtherToolView = Schemas["OtherToolView"];
export type FoundAppView = Schemas["FoundAppView"];
export type FoundModelView = Schemas["FoundModelView"];
export type ClaudeCodeView = Schemas["ClaudeCodeView"];
export type OtherImportResult = Schemas["OtherImportResult"];
export type OtherLinkResult = Schemas["OtherLinkResult"];
/** The operator's own AI subscriptions (ADR 0078): Claude Code, OpenAI Codex, Google Antigravity. */
export type SubscriptionsView = Schemas["SubscriptionsView"];
export type SubscriptionView = Schemas["SubscriptionView"];
/** An install or a sign-in, as it goes. Never the pasted code. */
export type SubscriptionJobView = Schemas["SubscriptionJobView"];
export type SubscriptionUseResult = Schemas["SubscriptionUseResult"];
/** What connecting a tool answers, once: its token and what to paste into the tool. */
export type ClientCreated = Schemas["ClientCreated"];
export type SkillInfo = Schemas["SkillInfo"];
export type SkillBody = Schemas["SkillBody"];
export type SkillAdd = Schemas["SkillAdd"];
/** The skills catalog (#35): skills.sh results, a skill staged from GitHub, an update check. */
export type SkillOriginView = Schemas["SkillOriginView"];
export type SkillListing = Schemas["SkillListing"];
export type SkillSearchPage = Schemas["SkillSearchPage"];
export type SkillPreview = Schemas["SkillPreview"];
export type SkillFileView = Schemas["SkillFileView"];
export type SkillUpdateView = Schemas["SkillUpdateView"];
/** Ghost's AGENTS.md (ADR 0035): the rules in every agent's prompt. */
export type RulesView = Schemas["RulesView"];
export type RuleAdd = Schemas["RuleAdd"];
/** What Ghost watches (ADR 0035): watches.json, hooks.json, the listener and what is wrong. */
export type WatchingView = Schemas["WatchingView"];
export type WaitingItemView = Schemas["WaitingItemView"];
export type WaitingView = Schemas["WaitingView"];
/** Questions for the operator (ADR 0051): who asked, the choices, the answer. */
export type QuestionView = Schemas["QuestionView"];
export type QuestionsView = Schemas["QuestionsView"];
export type QuestionResult = Schemas["QuestionResult"];
export type WatchInfo = Schemas["WatchInfo"];
export type HookInfo = Schemas["HookInfo"];
export type RoutesView = Schemas["RoutesView"];
export type OutputInfo = Schemas["OutputInfo"];
/** Schedules (ADR 0047): what an agent does on its own and when, and what each run said. */
export type SchedulesView = Schemas["SchedulesView"];
export type ScheduleInfo = Schemas["ScheduleInfo"];
export type ScheduleRequest = Schemas["ScheduleRequest"];
export type ScheduleRunInfo = Schemas["ScheduleRunInfo"];
export type ScheduleRunsView = Schemas["ScheduleRunsView"];
/** The Hearing test (ADR 0042): the recorder, a take's check, the take list, sessions and score runs. */
export type HearView = Schemas["HearView"];
/** Kept wake takes (ADR 0065). */
export type WakeTakesView = Schemas["WakeTakesView"];
export type ReportsView = Schemas["ReportsView"];
export type KeptReportView = Schemas["KeptReportView"];
export type UninstallView = Schemas["UninstallView"];
export type LeftoverCategoryView = Schemas["LeftoverCategoryView"];
export type LeftoverItemView = Schemas["LeftoverItemView"];
export type WakeTakeView = Schemas["WakeTakeView"];
export type WakeTakesChoice = Schemas["WakeTakesChoice"];
export type WakeTakeLabel = Schemas["WakeTakeLabel"];
export type WakeTakeOutcome = Schemas["WakeTakeOutcome"];
export type HearState = Schemas["HearState"];
export type HearScoring = Schemas["HearScoring"];
export type TakeEnding = Schemas["TakeEnding"];
export type HearCheck = Schemas["HearCheck"];
export type HearWord = Schemas["HearWord"];
export type HearWarning = Schemas["HearWarning"];
export type HearKind = Schemas["HearKind"];
export type HearPlan = Schemas["HearPlan"];
export type HearBlock = Schemas["HearBlock"];
export type HearPlanTake = Schemas["HearPlanTake"];
export type HearPlanView = Schemas["HearPlanView"];
export type HearSession = Schemas["HearSession"];
export type HearSessionSummary = Schemas["HearSessionSummary"];
export type HearTake = Schemas["HearTake"];
export type HearRunInfo = Schemas["HearRunInfo"];
export type HearRun = Schemas["HearRun"];
export type HearReport = Schemas["HearReport"];
export type HearSection = Schemas["HearSection"];
export type HearPart = Schemas["HearPart"];
export type HearTable = Schemas["HearTable"];
export type HearRow = Schemas["HearRow"];
export type HearFact = Schemas["HearFact"];
export type HearVerdict = Schemas["HearVerdict"];
/** What a live session did (ADR 0055). */
export type ActivityView = Schemas["ActivityView"];
export type ActivityKind = ActivityView["kind"];
/** The operator's spoken turn as it closed, with the words the model was given (ADR 0058). */
export type HeardView = Schemas["HeardView"];
/** Which words of Ghost's reply are heard now (ADR 0058). */
export type SayingView = Schemas["SayingView"];
/** What one call of the live session returned, as the model was given it (ADR 0058). */
export type CallPreview = Schemas["CallPreview"];
/** How much Ghost read and did (ADR 0060): one call's counts and sizes, and totals over a stretch of time. Never contents. */
export type ReachCall = Schemas["ReachCall"];
export type ReachTotalView = Schemas["ReachTotalView"];
export type ReachView = Schemas["ReachView"];
/**
 * A dictation as the operator watches it (ADR 0077 as amended 2026-11-25): its scene, the
 * microphone's level, the words read so far and Ghost's sentence at the end. The one view that
 * carries dictated words: shown, never kept or logged.
 */
export type DictationLiveView = Schemas["DictationLiveView"];
export type DictationScene = Schemas["DictationScene"];
/** The dictation key in Settings › Sound: the switch, where it stands, GNOME's words for the key, the tidy. */
export type DictationKeyView = Schemas["DictationKeyView"];
export type DictationKeyBody = Schemas["DictationKeyBody"];
export type DictationTyping = Schemas["DictationTyping"];
export type TidySource = Schemas["TidySource"];
/** A run started or ended (ADR 0060). */
export type RunPhase = Schemas["RunEvent"]["phase"];
/** `aec` is ghost.mic, after the echo canceller; `raw` the array under it. */
export type HearChannel = "aec" | "raw";

/** Ghost's explicitly linked T3 Code destination (ADR 0081). */
export type ThreadLinkState = Schemas["ThreadLinkState"];
export type ThreadLinkTarget = Schemas["ThreadLinkTarget"];
export type ThreadLinkView = Schemas["ThreadLinkView"];
export type ThreadLinkChoicesRequest = Schemas["ThreadLinkChoicesRequest"];
export type ThreadChoiceView = Schemas["ThreadChoiceView"];
export type ThreadLinkChoicesView = Schemas["ThreadLinkChoicesView"];
export type ThreadLinkSelectRequest = Schemas["ThreadLinkSelectRequest"];
export type ThreadLinkUnlinkView = Schemas["ThreadLinkUnlinkView"];

/** Payloads on the /events WebSocket (first message is a plain Status snapshot). */
export type GhostEvent =
  | Schemas["StatusEvent"]
  | Schemas["TurnEvent"]
  | Schemas["PendingEvent"]
  | Schemas["OutcomeEvent"]
  | Schemas["LogEvent"]
  | Schemas["ConversationEvent"]
  | Schemas["WaitingEvent"]
  /** A question for the operator asked or settled (ADR 0051). */
  | Schemas["QuestionEvent"]
  | Schemas["AppsEvent"]
  /** Ghost's own voice at the speaker, 0..1, ~20/s while it speaks, then one 0. */
  | Schemas["VoiceEvent"]
  /** What the live session is doing (ADR 0055): the operator's turn, tool calls, a handover, a cut, an error. Names only, never words. */
  | Schemas["ActivityEvent"]
  /** The operator's spoken turn closed with these words, or was taken back (ADR 0058). */
  | Schemas["HeardEvent"]
  /** Which words of Ghost's reply are heard now (ADR 0058). Desktop only. */
  | Schemas["SayingEvent"]
  /** The Hearing test's recorder, ~20/s while it is open: its view, the mic's level 0..1, whether the VAD hears speech; then one `closed`. */
  | Schemas["HearEvent"]
  /** A run with nobody there started or has ended, with its row as it is now (ADR 0060). Desktop only. */
  | Schemas["RunEvent"]
  /** One tool call an agent made came back, as counts and sizes, never contents (ADR 0060). Desktop only. */
  | Schemas["ReachEvent"]
  /** "Ghost, open the app" in a session (ADR 0059): the desktop brings its window to the operator. */
  | Schemas["ShowAppEvent"]
  /** One turn of the live session, timed, at its end: Developer's timing overlay. Numbers only. Desktop only. */
  | Schemas["TimingEvent"]
  /** Developer's microphone meter, ~15/s while it is open, then one with `open` false. Levels and kinds only. Desktop only. */
  | Schemas["MeterEvent"]
  /** A dictation, ~15/s while it listens and once at each change: its scene, level and the words so far. The operator's own desktop only; never kept. */
  | Schemas["DictationEvent"];

export type Unsubscribe = () => void;

export interface EventStream {
  /** Receive the initial Status, then every event. `onClose` fires on disconnect. */
  subscribe(onEvent: (e: GhostEvent | Status) => void, onClose?: () => void): Unsubscribe;
}

export interface Transport {
  fetch: typeof fetch;
  baseUrl: string;
  events: EventStream;
}

export const AUTONOMY_LEVELS = ["deny", "confirm", "announce", "quiet"] as const;
export type Autonomy = (typeof AUTONOMY_LEVELS)[number];

/** Narrow an incoming message: the first WebSocket message is a Status, the rest are events. */
export function isEvent(m: GhostEvent | Status): m is GhostEvent {
  return typeof (m as GhostEvent).type === "string";
}

export class GhostClient {
  readonly api: Client<paths>;
  readonly events: EventStream;

  constructor(transport: Transport) {
    this.api = createClient<paths>({ baseUrl: transport.baseUrl, fetch: transport.fetch });
    this.events = transport.events;
  }

  // --- session -----------------------------------------------------------------
  status() {
    return unwrap(this.api.GET("/status"));
  }
  /** Open a session: with Ghost, or with the agent `conversation` names (a Call from its page). */
  wake(text?: string, conversation?: string) {
    const body = text || conversation ? { text: text || null, conversation: conversation || null } : undefined;
    return unwrap(this.api.POST("/wake", { body }));
  }
  sleep() {
    return unwrap(this.api.POST("/sleep"));
  }
  /**
   * The first run's moment (ADR 0059 as amended 2026-11-14): armed, the next desk session with
   * Ghost opens with Ghost's own first line, once.
   */
  firstMeeting() {
    return unwrap(this.api.GET("/first-meeting"));
  }
  setFirstMeeting(armed: boolean) {
    return unwrap(this.api.PUT("/first-meeting", { body: { armed } }));
  }
  /** Whether Ghost's microphone is open (ADR 0057). */
  listening() {
    return unwrap(this.api.GET("/listening"));
  }
  /** Close (`false`) or open Ghost's microphone; `minutes` with false: for that long, else until turned back on. */
  setListening(listening: boolean, minutes?: number) {
    return unwrap(this.api.PUT("/listening", { body: { listening, minutes: listening ? null : (minutes ?? null) } }));
  }
  /** Type to the live agent; with no session running, open one (with `conversation`, or Ghost) with these words as its first turn. */
  say(text: string, conversation?: string) {
    return unwrap(this.api.POST("/session/say", { body: conversation ? { text, conversation } : { text } }));
  }
  turns() {
    return unwrap(this.api.GET("/session/turns")) as Promise<Turn[]>;
  }

  // --- writes --------------------------------------------------------------------
  pending() {
    return unwrap(this.api.GET("/proposals/pending"));
  }
  confirm() {
    return unwrap(this.api.POST("/proposals/pending/confirm"));
  }
  cancel() {
    return unwrap(this.api.POST("/proposals/pending/cancel"));
  }
  /** Confirm a change on the waiting list by id, with or without a session (ADR 0030). */
  confirmProposal(id: string) {
    return unwrap(this.api.POST("/proposals/{proposal_id}/confirm", { params: { path: { proposal_id: id } } }));
  }
  cancelProposal(id: string) {
    return unwrap(this.api.POST("/proposals/{proposal_id}/cancel", { params: { path: { proposal_id: id } } }));
  }
  /**
   * Decide a waiting change and make it stick (ADR 0070): `allow` is "Yes, and don't ask again"
   * (the change runs, and its tool runs without asking from now on), `block` is "No, and never".
   * The rule is the change's own tool, chosen by the daemon; the click is the operator's own.
   */
  decideAlways(id: string, choice: AlwaysChoice) {
    return unwrap(this.api.POST("/proposals/{proposal_id}/always", { params: { path: { proposal_id: id } }, body: { choice } }));
  }
  /** The rules set from a decision, newest first (Settings › Permissions). */
  permissionChoices() {
    return unwrap(this.api.GET("/permissions/choices"));
  }
  /** Take a rule set from a decision back out of policy.toml. */
  removePermissionChoice(id: number) {
    return unwrap(this.api.DELETE("/permissions/choices/{choice_id}", { params: { path: { choice_id: id } } }));
  }

  // --- the waiting list (ADR 0029) ------------------------------------------------
  /** What needs the operator: items from watches and Ghost's own, with their state. */
  waiting() {
    return unwrap(this.api.GET("/waiting"));
  }
  /** The operator heard it: it stops alerting until it changes. */
  acknowledge(key: string) {
    return unwrap(this.api.POST("/waiting/ack", { body: { key } }));
  }
  snooze(key: string, minutes: number) {
    return unwrap(this.api.POST("/waiting/snooze", { body: { key, minutes } }));
  }
  /** The questions for the operator (ADR 0051): open ones, then the last day's. */
  questions() {
    return unwrap(this.api.GET("/questions"));
  }
  /** The operator's answer, in their words or as one of the choices. */
  answerQuestion(key: string, text: string) {
    return unwrap(this.api.POST("/questions/answer", { body: { key, text } }));
  }
  declineQuestion(key: string) {
    return unwrap(this.api.POST("/questions/decline", { body: { key } }));
  }
  /** What sessions did between their turns, kept beside the transcript (ADR 0058). */
  activity(sessions: readonly string[]) {
    return unwrap(this.api.GET("/activity", { params: { query: { sessions: sessions.join(",") } } }));
  }
  /** What one call of the live session returned, bounded and redacted (ADR 0058); 404 once not kept. */
  call(id: string) {
    return unwrap(this.api.GET("/calls/{id}", { params: { path: { id } } }));
  }
  /** Proposals, newest first; `since`/`until` (RFC 3339) narrow them to a stretch of time (ADR 0060). */
  audit(query: paths["/audit"]["get"]["parameters"]["query"] = {}) {
    return unwrap(this.api.GET("/audit", { params: { query } }));
  }
  /** How much Ghost read and did between two times, by app, agent and session or run (ADR 0060). */
  reach(since: Date | string, until?: Date | string, sessions?: readonly string[]) {
    const iso = (t: Date | string) => (typeof t === "string" ? t : t.toISOString());
    return unwrap(
      this.api.GET("/reach", {
        params: {
          query: {
            since: iso(since),
            until: until === undefined ? undefined : iso(until),
            sessions: sessions && sessions.length ? sessions.join(",") : undefined,
          },
        },
      }),
    );
  }

  // --- configuration ---------------------------------------------------------------
  /** Every source of tools the gate knows: Ghost's own (the agents, the rules) and each
   *  connected app, with its operations at the level the permissions give them by name. */
  sources() {
    return unwrap(this.api.GET("/sources"));
  }

  // --- apps (ADR 0034) ---------------------------------------------------------------
  /** Every app in apps.json, connected or not, with each tool and what Ghost's permissions say. */
  apps() {
    return unwrap(this.api.GET("/apps"));
  }
  app(name: string) {
    return unwrap(this.api.GET("/apps/{name}", { params: { path: { name } } }));
  }
  /** Apps to connect, from Ghost's copy of the registry; first-party ones first when nothing is searched. */
  catalog(search = "", offset = 0, limit = 40) {
    return unwrap(this.api.GET("/catalog", { params: { query: { search, offset, limit } } }));
  }
  catalogEntry(name: string) {
    return unwrap(this.api.GET("/catalog/{name}", { params: { path: { name } } }));
  }
  /** Connect from the catalog, from a URL, or from another client's pasted config. Secrets go in,
   *  never come out. An app that signs in comes back with `sign_in_url` for the browser. */
  connectApp(body: AppConnect) {
    return unwrap(this.api.POST("/apps", { body }));
  }
  signIn(name: string) {
    return unwrap(this.api.POST("/apps/{name}/sign-in", { params: { path: { name } } }));
  }
  /** The person's own client for signing in to an app (ADR 0076), or null to take it back; then
   *  it signs in again. The secret goes into the vault and never comes back out. */
  setSignInClient(name: string, body: Schemas["SignInClientUpdate"]) {
    return unwrap(this.api.PUT("/apps/{name}/sign-in-client", { params: { path: { name } }, body }));
  }
  disconnectApp(name: string) {
    return unwrap(this.api.DELETE("/apps/{name}", { params: { path: { name } } }));
  }
  /** An app's own limits and pinned tools in apps.json (ADR 0046); null is Ghost's default.
   *  The app connects again with them. */
  setAppLimits(name: string, body: Schemas["AppLimitsUpdate"]) {
    return unwrap(this.api.PUT("/apps/{name}/limits", { params: { path: { name } }, body }));
  }
  permissions() {
    return unwrap(this.api.GET("/permissions"));
  }
  /** The mode, whole lists, or one rule moved (`set: {rule, level}`; level null clears it). */
  updatePermissions(update: PermissionsUpdate) {
    return unwrap(this.api.PUT("/permissions", { body: update }));
  }
  policy() {
    return unwrap(this.api.GET("/policy"));
  }
  updatePolicy(update: PolicyUpdate) {
    return unwrap(this.api.PUT("/policy", { body: update }));
  }
  settings() {
    return unwrap(this.api.GET("/settings"));
  }
  updateSettings(update: SettingsUpdate) {
    return unwrap(this.api.PUT("/settings", { body: update }));
  }
  // --- passwords (ADR 0036): a value goes in and never comes back out ----------------------
  /** Every password Ghost knows of: set or not, what uses it, when it was last used. Never a value. */
  passwords() {
    return unwrap(this.api.GET("/passwords"));
  }
  /** Save or replace one, into Ghost's vault. */
  setPassword(name: string, value: string) {
    return unwrap(this.api.PUT("/passwords/{name}", { params: { path: { name } }, body: { value } }));
  }
  deletePassword(name: string) {
    return unwrap(this.api.DELETE("/passwords/{name}", { params: { path: { name } } }));
  }
  /** Once: heka-vault and the plaintext env files into the vault, then the files removed. */
  importPasswords() {
    return unwrap(this.api.POST("/passwords/import"));
  }
  /** Ask the keyring to unlock (it shows its own prompt), then open the vault. */
  unlockPasswords() {
    return unwrap(this.api.POST("/passwords/unlock"));
  }
  devices() {
    return unwrap(this.api.GET("/devices"));
  }
  setupEchoCancel(uninstall = false) {
    return unwrap(this.api.POST("/setup/echo-cancel", { params: { query: { uninstall } } }));
  }
  /** Restart the echo canceller if it is in use and reopen the microphone (ADR 0064). */
  repairMicrophone() {
    return unwrap(this.api.POST("/microphone/repair"));
  }
  models() {
    return unwrap(this.api.GET("/setup/models"));
  }
  /** The speech models the bundle does not carry, and their download (ADR 0066). */
  speechModels() {
    return unwrap(this.api.GET("/speech-models"));
  }
  /** Download what is missing; a download already running is left to run. */
  fetchSpeechModels() {
    return unwrap(this.api.POST("/speech-models/fetch"));
  }

  // --- the model connection (ADR 0037) -------------------------------------------------------
  /** The connection now, every provider offered, and whether its Password is set (never the key).
   *  It is saved like any setting, through `updateSettings`. */
  modelConnection() {
    return unwrap(this.api.GET("/model"));
  }
  /** The provider's models, for the saved connection or a draft of it. */
  modelList(draft: ModelDraft = { values: {} }) {
    return unwrap(this.api.POST("/model/models", { body: draft }));
  }
  /** The provider check (ADR 0056) through a draft connection, or the saved one: each
   *  model's first byte and first word, and whether streaming, tool calls, the prompt cache
   *  and the thinking setting work. Kept by the daemon. */
  checkModel(draft: ModelDraft = { values: {} }) {
    return unwrap(this.api.POST("/model/check", { body: draft }));
  }
  /** The latest kept check of the saved connection, if any. */
  modelCheckLatest() {
    return unwrap(this.api.GET("/model/check"));
  }
  // --- the realtime voice (ADR 0063) ---------------------------------------------------------
  /** The voice mode (local by default), the realtime provider, what turning it on changes,
   *  whether its password is set (never the key), today's spend and the latest check. Its
   *  settings are saved like any other, through `updateSettings`. */
  realtimeVoice() {
    return unwrap(this.api.GET("/voice/realtime"));
  }
  /** Check the realtime connection with the saved settings: reachable, first audio, consult. */
  checkRealtimeVoice() {
    return unwrap(this.api.POST("/voice/realtime/check"));
  }
  /** Sign in to OpenRouter: open `url`; the key comes back to Ghost, never to the app. */
  modelSignIn() {
    return unwrap(this.api.POST("/model/sign-in"));
  }

  // --- agents (ADR 0014, ADR 0035) ---------------------------------------------------------
  /** Every agent, Ghost first; retired ones have `retired_at` set. Pass `retired` to get only
   *  the retired or only the working ones. */
  conversations(retired?: boolean) {
    const query: { retired?: boolean } = {};
    if (retired !== undefined) query.retired = retired;
    return unwrap(this.api.GET("/conversations", { params: { query } }));
  }
  conversation(slug: string) {
    return unwrap(this.api.GET("/conversations/{slug}", { params: { path: { slug } } }));
  }
  /** Hire an agent. Without a voice of its own it speaks in Ghost's. */
  createConversation(body: ConversationCreate) {
    return unwrap(this.api.POST("/conversations", { body }));
  }
  updateConversation(slug: string, body: ConversationUpdate) {
    return unwrap(this.api.PATCH("/conversations/{slug}", { params: { path: { slug } }, body }));
  }
  addNote(slug: string, text: string) {
    return unwrap(
      this.api.POST("/conversations/{slug}/notes", { params: { path: { slug } }, body: { text } }),
    );
  }
  deleteConversation(slug: string) {
    return unwrap(this.api.DELETE("/conversations/{slug}", { params: { path: { slug } } }));
  }
  resetConversation(slug: string) {
    return unwrap(this.api.POST("/conversations/{slug}/reset", { params: { path: { slug } } }));
  }
  switchConversation(slug: string) {
    return unwrap(this.api.POST("/conversations/{slug}/switch", { params: { path: { slug } } }));
  }
  /** Retire an agent: off the roster and voice routing, everything kept.
   *  409 for Ghost or for the agent the session is with. */
  retireConversation(slug: string) {
    return unwrap(this.api.POST("/conversations/{slug}/retire", { params: { path: { slug } } }));
  }
  rehireConversation(slug: string) {
    return unwrap(this.api.POST("/conversations/{slug}/rehire", { params: { path: { slug } } }));
  }
  compactConversation(slug: string) {
    return unwrap(this.api.POST("/conversations/{slug}/compact", { params: { path: { slug } } }));
  }
  conversationTurns(slug: string, limit = 200) {
    return unwrap(
      this.api.GET("/conversations/{slug}/turns", { params: { path: { slug }, query: { limit } } }),
    );
  }
  conversationCompactions(slug: string) {
    return unwrap(
      this.api.GET("/conversations/{slug}/compactions", { params: { path: { slug } } }),
    );
  }
  voices() {
    return unwrap(this.api.GET("/voices"));
  }
  sampleVoice(voice: string, speed = 1.0, text?: string) {
    return unwrap(
      this.api.POST("/voices/{voice}/sample", {
        params: { path: { voice } },
        body: { speed, text: text ?? null },
      }),
    );
  }

  // --- Ghost's folder (ADR 0035) ------------------------------------------------------------
  /** Ghost's AGENTS.md: the rules in every agent's prompt, and the file to open. */
  rules() {
    return unwrap(this.api.GET("/rules"));
  }
  /** Append a rule to AGENTS.md, verbatim, through the gate; the gate's outcome. 409 when the
   *  permissions block it. */
  addRule(text: string) {
    return unwrap(this.api.POST("/rules", { body: { text } }));
  }
  /** The files Ghost made in its out/ folder (ADR 0033). */
  outputs() {
    return unwrap(this.api.GET("/outputs"));
  }
  /** The watches and webhooks, each with its last look and counts, the webhook listener's
   *  addresses, and what is wrong in watches.json, hooks.json or left from an older layout. */
  watches() {
    return unwrap(this.api.GET("/watches"));
  }
  /** Pause a watch an agent made (ADR 0052); the operator's own are edited in watches.json. */
  pauseWatch(name: string) {
    return unwrap(this.api.POST("/watches/{name}/pause", { params: { path: { name } } }));
  }
  resumeWatch(name: string) {
    return unwrap(this.api.POST("/watches/{name}/resume", { params: { path: { name } } }));
  }
  /** Remove a watch an agent made. */
  removeWatch(name: string) {
    return unwrap(this.api.DELETE("/watches/{name}", { params: { path: { name } } }));
  }

  // --- schedules (ADR 0047) ------------------------------------------------------------------
  /** What each agent does on its own, and when: every schedule with its next run and how the
   *  last one ended, the time zone a time is read in, and what is wrong with any of them. */
  schedules() {
    return unwrap(this.api.GET("/schedules"));
  }
  /** Add a schedule; it is the operator's. When is exactly one of `at`, `every` and `cron`.
   *  422 with a sentence when it doesn't hold. */
  addSchedule(body: Schemas["ScheduleRequest"]) {
    return unwrap(this.api.POST("/schedules", { body }));
  }
  /** Change a schedule: what is left out stays as it is. */
  editSchedule(id: string, body: Schemas["ScheduleRequest"]) {
    return unwrap(this.api.PATCH("/schedules/{schedule_id}", { params: { path: { schedule_id: id } }, body }));
  }
  removeSchedule(id: string) {
    return unwrap(this.api.DELETE("/schedules/{schedule_id}", { params: { path: { schedule_id: id } } }));
  }
  /** Pause a schedule: it keeps its time and does not run. */
  pauseSchedule(id: string) {
    return unwrap(this.api.POST("/schedules/{schedule_id}/pause", { params: { path: { schedule_id: id } } }));
  }
  /** Resume a schedule, counting from now. */
  resumeSchedule(id: string) {
    return unwrap(this.api.POST("/schedules/{schedule_id}/resume", { params: { path: { schedule_id: id } } }));
  }
  /** Run a schedule now, paused or not; the run that was started (or the one already going). */
  runSchedule(id: string) {
    return unwrap(this.api.POST("/schedules/{schedule_id}/run", { params: { path: { schedule_id: id } } }));
  }
  /** A schedule's runs, newest first, with what each answered. */
  scheduleRuns(id: string, limit = 20) {
    return unwrap(this.api.GET("/schedules/{schedule_id}/runs", { params: { path: { schedule_id: id }, query: { limit } } }));
  }
  /** The latest runs of every agent, newest first: scheduled, for a watch, or asked for. */
  runs(limit = 20, range?: { since?: Date | string; until?: Date | string }) {
    const iso = (t?: Date | string) => (t === undefined ? undefined : typeof t === "string" ? t : t.toISOString());
    return unwrap(
      this.api.GET("/runs", { params: { query: { limit, since: iso(range?.since), until: iso(range?.until) } } }),
    );
  }
  /** Stop a run that is waiting or going. */
  cancelRun(id: string) {
    return unwrap(this.api.POST("/runs/{run_id}/cancel", { params: { path: { run_id: id } } }));
  }

  // --- outside tools (ADR 0048) ----------------------------------------------------------
  /** The tools connected to Ghost, when each was last used, and where Ghost listens for them. */
  clients() {
    return unwrap(this.api.GET("/clients"));
  }
  /** Connect a tool. Its token and what to paste into it come back this once. `command`: for a
   *  tool that can only start a command, which then runs `ghostd mcp serve`. */
  connectClient(name: string, command = false) {
    return unwrap(this.api.POST("/clients", { body: { name, command } }));
  }
  /** Remove a tool: its token stops working at once. */
  removeClient(name: string) {
    return unwrap(this.api.DELETE("/clients/{name}", { params: { path: { name } } }));
  }

  // --- the AI tools already on this computer (ADR 0068) ---------------------------------------
  /** What Claude Code, Cursor and Codex have set up, read from their own files: their apps,
   *  whether they use Ghost, and a model connection already here. Names and kinds only. */
  otherTools() {
    return unwrap(this.api.GET("/other-tools"));
  }
  /** Connect apps another tool uses, by their keys: each secret into the vault. */
  importOtherApps(tool: string, apps: string[]) {
    return unwrap(this.api.POST("/other-tools/{tool}/import", { params: { path: { tool } }, body: { apps, all: false } }));
  }
  /** Let another tool use Ghost: a client, and Ghost added to that tool after a backup. */
  linkOtherTool(tool: string) {
    return unwrap(this.api.POST("/other-tools/{tool}/link", { params: { path: { tool } } }));
  }
  /** Take Ghost back out of another tool's settings. The client stays until it is removed. */
  unlinkOtherTool(tool: string) {
    return unwrap(this.api.DELETE("/other-tools/{tool}/link", { params: { path: { tool } } }));
  }

  // --- the operator's own subscriptions (ADR 0078) -------------------------------------------
  /** Claude Code, OpenAI Codex and Google Antigravity, as each program says it is. */
  subscriptions() {
    return unwrap(this.api.GET("/subscriptions"));
  }
  /** One subscription's install or sign-in, running or the last one; null when none. */
  subscriptionJob(id: string) {
    return unwrap(this.api.GET("/subscriptions/{id}/job", { params: { path: { id } } }));
  }
  /** Run the vendor's own install command, exactly as shown in `install_command`. */
  installSubscription(id: string) {
    return unwrap(this.api.POST("/subscriptions/{id}/install", { params: { path: { id } } }));
  }
  /** Start the program's own sign-in: it opens the browser itself. */
  signInSubscription(id: string) {
    return unwrap(this.api.POST("/subscriptions/{id}/sign-in", { params: { path: { id } } }));
  }
  /** Give the waiting sign-in the code its page showed. Never returned or kept. */
  subscriptionCode(id: string, code: string) {
    return unwrap(this.api.POST("/subscriptions/{id}/sign-in/code", { params: { path: { id } }, body: { code } }));
  }
  /** Stop the install or the sign-in. */
  cancelSubscription(id: string) {
    return unwrap(this.api.POST("/subscriptions/{id}/cancel", { params: { path: { id } } }));
  }
  /** Make it Ghost's model (Claude Code); 409 for the ones Ghost can't run yet. */
  useSubscription(id: string) {
    return unwrap(this.api.PUT("/subscriptions/{id}/use", { params: { path: { id } } }));
  }

  // --- skills (ADR 0023, ADR 0035) -----------------------------------------------------------
  /** Every SKILL.md folder Ghost reads for itself: its own and the operator's, with the apps
   *  each needs, which of those aren't connected, and any problem that keeps it from being offered. */
  skills() {
    return unwrap(this.api.GET("/skills"));
  }
  /** The SKILL.md text without its front matter, and the files beside it. */
  skill(name: string) {
    return unwrap(this.api.GET("/skills/{name}", { params: { path: { name } } }));
  }
  /** Copy a folder on this machine into Ghost's skills. 409 with a message when it is not
   *  a skill or already installed; `replace` overwrites one already installed. */
  addSkill({ path, name, replace }: { path: string; name?: string | null; replace?: boolean }) {
    return unwrap(this.api.POST("/skills", { body: { path, name: name ?? null, replace: replace ?? false } }));
  }
  /** Delete one of Ghost's own skills. 409 for one read in place from elsewhere. */
  removeSkill(name: string) {
    return unwrap(this.api.DELETE("/skills/{name}", { params: { path: { name } } }));
  }
  /** Skills on skills.sh for a search of two letters or more, cached an hour by the daemon.
   *  `problem` says when skills.sh failed or changed shape. */
  searchSkills(search: string) {
    return unwrap(this.api.GET("/skill-catalog", { params: { query: { search } } }));
  }
  /** Fetch a skill from GitHub, pinned to a commit, and stage it for the operator to read:
   *  owner/repo/skill, owner/repo with `skill`, or a github.com address. 409 with a sentence. */
  previewSkill(source: string, skill?: string | null) {
    return unwrap(this.api.POST("/skill-catalog/preview", { body: { source, skill: skill ?? null } }));
  }
  /** Install a staged preview into Ghost's skills, through the gate. */
  installSkill({ token, name, replace }: { token: string; name?: string | null; replace?: boolean }) {
    return unwrap(this.api.POST("/skill-catalog/install", { body: { token, name: name ?? null, replace: replace ?? false } }));
  }
  /** Whether each skill Ghost installed from GitHub has changed at its source. Asks GitHub. */
  skillUpdates() {
    return unwrap(this.api.GET("/skill-catalog/updates"));
  }
  /** Stage the newer version of an installed skill; install it with `replace` to update. */
  previewSkillUpdate(name: string) {
    return unwrap(this.api.POST("/skill-catalog/updates/{name}", { params: { path: { name } } }));
  }

  // --- the Hearing test (ADR 0042) ----------------------------------------------------------
  /** The recorder now: closed, or open on a session, and what it is doing. */
  hear() {
    return unwrap(this.api.GET("/hear"));
  }
  /** Take the mic from the passive loop: Ghost stops listening for its name until it closes.
   *  `session` carries one on (or switches to it, between takes); none carries on today's
   *  newest session, or starts one; `fresh` starts a new one. */
  hearOpen(session?: string | null, fresh = false) {
    return unwrap(
      this.api.POST("/hear/open", { body: session ? { session } : fresh ? { new: true } : {} }),
    );
  }
  /** Give the mic back to Ghost. */
  hearClose() {
    return unwrap(this.api.POST("/hear/close"));
  }
  hearStart(take: string, ending: TakeEnding) {
    return unwrap(this.api.POST("/hear/take/start", { body: { take, ending } }));
  }
  /** End a held take: waits for the half second after it, then answers its check. */
  hearStop() {
    return unwrap(this.api.POST("/hear/take/stop"));
  }
  hearCancel() {
    return unwrap(this.api.POST("/hear/take/cancel"));
  }
  /** The last take's check, while the recorder is open (404 when there is none). */
  hearCheck() {
    return unwrap(this.api.GET("/hear/check"));
  }
  /** Skip a take in the open session; answers the session. */
  hearSkip(take: string) {
    return unwrap(this.api.POST("/hear/take/skip", { body: { take } }));
  }
  hearPlan() {
    return unwrap(this.api.GET("/hear/plan"));
  }
  /** Save the operator's take list; 422 with why when it doesn't hold together. */
  saveHearPlan(plan: HearPlan) {
    return unwrap(this.api.PUT("/hear/plan", { body: plan }));
  }
  /** Back to the take list Ghost ships. */
  resetHearPlan() {
    return unwrap(this.api.DELETE("/hear/plan"));
  }
  hearSessions() {
    return unwrap(this.api.GET("/hear/sessions"));
  }
  hearSession(name: string) {
    return unwrap(this.api.GET("/hear/sessions/{name}", { params: { path: { name } } }));
  }
  /** Delete a session and its audio; 409 while it is open in the recorder. */
  deleteHearSession(name: string) {
    return unwrap(this.api.DELETE("/hear/sessions/{name}", { params: { path: { name } } }));
  }
  /** Play a take through Ghost's own speaker; refused while a take is going. */
  hearPlay(session: string, take: string, channel: HearChannel = "aec") {
    return unwrap(this.api.POST("/hear/play", { body: { session, take, channel } }));
  }
  hearStopPlaying() {
    return unwrap(this.api.POST("/hear/play/stop"));
  }

  // ------------------------------------------------------------------ kept wake takes (ADR 0065)
  /** Every kept wake take (no audio), the choice, the count and the bytes. */
  wakeTakes() {
    return unwrap(this.api.GET("/wake/takes"));
  }
  setWakeTakesChoice(choice: WakeTakesChoice) {
    return unwrap(this.api.PUT("/wake/takes/choice", { body: choice }));
  }
  labelWakeTake(id: string, label: WakeTakeLabel | null) {
    return unwrap(this.api.PUT("/wake/takes/{id}/label", { params: { path: { id } }, body: { label } }));
  }
  deleteWakeTake(id: string) {
    return unwrap(this.api.DELETE("/wake/takes/{id}", { params: { path: { id } } }));
  }
  deleteWakeTakes() {
    return unwrap(this.api.DELETE("/wake/takes"));
  }
  /** Through Ghost's own speaker; `array`: the array's own stream. */
  playWakeTake(id: string, array = false) {
    return unwrap(this.api.POST("/wake/takes/{id}/play", { params: { path: { id } }, body: { array } }));
  }
  stopWakeTake() {
    return unwrap(this.api.POST("/wake/takes/play/stop"));
  }
  // ------------------------------------------------------------------ error reports (ADR 0067)
  /** The switch, this install's id, and the last reports sent exactly as sent. */
  reports() {
    return unwrap(this.api.GET("/reports"));
  }
  /** Off sends nothing, keeps nothing waiting, and deletes the install's id. */
  setReportsChoice(send: boolean) {
    return unwrap(this.api.PUT("/reports/choice", { body: { send } }));
  }
  /** Send a test report now, as `ghostd reports test` does: what was sent exactly, or why nothing was. */
  sendTestReport() {
    return unwrap(this.api.POST("/reports/test"));
  }
  // ------------------------------------------------------------------ Settings › Developer (ADR 0073, ADR 0074)
  /** The experimental switches: each one's real name, value now and where it comes from. */
  developerSwitches() {
    return unwrap(this.api.GET("/developer/switches"));
  }
  /** Write switches to settings.env; "" or null takes one out. Only the closed list. */
  setDeveloperSwitches(values: Record<string, string | null>) {
    return unwrap(this.api.PUT("/developer/switches", { body: { values } }));
  }
  /** Debug mode: on or off, and when it ends. */
  debugAudio() {
    return unwrap(this.api.GET("/debug-audio"));
  }
  /** On for an hour, or off now. Held in the daemon's memory only. */
  setDebugAudio(on: boolean) {
    return unwrap(this.api.PUT("/debug-audio", { body: { on } }));
  }
  /** Open the microphone meter for a few seconds (ask again while it is open), or close it now. */
  setMeter(open: boolean) {
    return unwrap(this.api.PUT("/developer/meter", { body: { open } }));
  }
  /** What Ghost's memory is made of now: the process, the heap by who holds it, the models as loaded (#196). */
  memory() {
    return unwrap(this.api.GET("/memory"));
  }
  /** The memory samples kept every 15 minutes, oldest first, over the last `hours` (1 to 168). */
  memoryHistory(hours = 24) {
    return unwrap(this.api.GET("/memory/history", { params: { query: { hours } } }));
  }
  /** Run `ghostd check` as the terminal would: its lines, problems first. */
  runChecks() {
    return unwrap(this.api.POST("/developer/checks"));
  }
  /** What a diagnostic report would hold, part by part, and its size. Nothing is written. */
  diagnosePreview(body: DiagnoseRequest) {
    return unwrap(this.api.POST("/diagnose/preview", { body }));
  }
  /** Save a diagnostic report as a file. Nothing is uploaded. */
  diagnose(body: DiagnoseRequest) {
    return unwrap(this.api.POST("/diagnose", { body }));
  }
  // ------------------------------------------------------------------ dictation (ADR 0077)
  /** The dictation key: the switch, where it stands with GNOME, the key, typing, the tidy. */
  dictationKey() {
    return unwrap(this.api.GET("/dictation/key"));
  }
  /** Turn the key on or off, or the tidy. Turning it on waits for GNOME's dialogs. */
  setDictationKey(body: DictationKeyBody) {
    return unwrap(this.api.PUT("/dictation/key", { body }));
  }
  /** "Tidy with": off, the subscription (Claude Code's `haiku`, `sonnet` or `opus`; empty is Ghost's own model) or OpenRouter (a model id; empty is its default). */
  setDictationTidy(source: TidySource, model?: string) {
    return this.setDictationKey(model == null ? { tidy_source: source } : { tidy_source: source, tidy_model: model });
  }
  /** Open GNOME's own picker for the key. */
  changeDictationKey() {
    return unwrap(this.api.POST("/dictation/key/change"));
  }
  /** Ask GNOME to let Escape stop a dictation (its dialog); answers once it is settled. */
  allowDictationEscape() {
    return unwrap(this.api.POST("/dictation/key/escape"));
  }
  /** Ask GNOME to let Ghost type into apps (keyboard-only access, without enabling the key); answers once it is settled. */
  allowDictationTyping() {
    return unwrap(this.api.POST("/dictation/key/typing"));
  }
  /** Stop the dictation going on and read it: answers once the text is typed or on the clipboard. The words are never in the answer. */
  stopDictation() {
    return unwrap(this.api.POST("/dictation/stop"));
  }
  // ------------------------------------------------------------------ linked T3 thread (ADR 0081, M5)
  /** The stored T3 Code destination and its live verification state (never reads messages or clears a broken link). */
  threadLink() {
    return unwrap(this.api.GET("/thread-link"));
  }
  /** Non-subagent T3 threads for an explicit project ID or absolute workspace path. Never guesses cwd. */
  threadLinkChoices(body: ThreadLinkChoicesRequest) {
    return unwrap(this.api.POST("/thread-link/choices", { body }));
  }
  /** Verify and save an operator-chosen T3 Code thread destination. */
  setThreadLink(body: ThreadLinkSelectRequest) {
    return unwrap(this.api.PUT("/thread-link", { body }));
  }
  /** Explicitly clear the stored T3 Code thread link. */
  clearThreadLink() {
    return unwrap(this.api.DELETE("/thread-link"));
  }
  // ------------------------------------------------------------------ removing Ghost (#147)
  /** What Ghost left on this computer, by kind, with sizes. The removal is the app's (`remove_ghost`). */
  uninstallView() {
    return unwrap(this.api.GET("/uninstall"));
  }
  hearRuns() {
    return unwrap(this.api.GET("/hear/runs"));
  }
  /** Score a session; the recorder must be open (a run holds the mic). Progress is on the `hear` event. */
  startHearRun(session: string, channel: HearChannel = "aec") {
    return unwrap(this.api.POST("/hear/runs", { body: { session, channel } }));
  }
  /** A run's report, against `baseline` (another run's id) when given. */
  hearRun(id: string, baseline?: string | null) {
    return unwrap(this.api.GET("/hear/runs/{id}", { params: { path: { id }, query: baseline ? { baseline } : {} } }));
  }
  noteHearRun(id: string, note: string) {
    return unwrap(this.api.PUT("/hear/runs/{id}/note", { params: { path: { id } }, body: { note } }));
  }
  deleteHearRun(id: string) {
    return unwrap(this.api.DELETE("/hear/runs/{id}", { params: { path: { id } } }));
  }
}

export class ApiError extends Error {
  constructor(
    public readonly status: number,
    public readonly detail: unknown,
  ) {
    super(typeof detail === "string" ? detail : `HTTP ${status}`);
  }
}

async function unwrap<T>(
  p: Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<T> {
  const { data, error, response } = await p;
  if (error !== undefined || !response.ok) {
    const detail = (error as { detail?: unknown } | undefined)?.detail ?? error;
    throw new ApiError(response.status, detail);
  }
  return data as T;
}

/** Plain HTTP + WebSocket transport. `baseUrl` like `http://localhost:5173/api`. */
export function httpTransport(baseUrl: string, fetchImpl: typeof fetch = fetch): Transport {
  const wsUrl = baseUrl.replace(/^http/, "ws").replace(/\/$/, "") + "/events";
  return {
    baseUrl,
    fetch: fetchImpl,
    events: {
      subscribe(onEvent, onClose) {
        let ws: WebSocket | null = new WebSocket(wsUrl);
        ws.onmessage = (m) => onEvent(JSON.parse(String(m.data)));
        ws.onclose = () => onClose?.();
        return () => {
          ws?.close();
          ws = null;
        };
      },
    },
  };
}
