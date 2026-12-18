/**
 * Typed client for the Ghost dictation control API (ADR 0013, ADR 0077).
 *
 * Everything typed here comes from `schema.d.ts`, generated from `packages/api/openapi.json`.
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
export type ListeningView = Schemas["ListeningView"];
export type ListeningRequest = Schemas["ListeningRequest"];
export type DeviceInfo = Schemas["DeviceInfo"];
export type DevicesView = Schemas["DevicesView"];
export type AudioInputBody = Schemas["AudioInputBody"];
export type SecretState = Schemas["SecretState"];
export type SettingsView = Schemas["SettingsView"];
export type SettingsUpdate = Schemas["SettingsUpdate"];
export type SettingsResult = Schemas["SettingsResult"];
export type PasswordsView = Schemas["PasswordsView"];
export type PasswordInfo = Schemas["PasswordInfo"];
export type PasswordResult = Schemas["PasswordResult"];
export type VaultState = Schemas["VaultState"];
export type VaultView = Schemas["VaultView"];
export type VaultUnlockView = Schemas["VaultUnlockView"];
export type SpeechModelsView = Schemas["SpeechModelsView"];
export type SpeechModelFile = Schemas["SpeechModelFile"];
export type SpeechModelsFetch = Schemas["SpeechModelsFetch"];
export type SpeechModelsFetchState = Schemas["SpeechModelsFetchState"];
export type ReportsView = Schemas["ReportsView"];
export type KeptReportView = Schemas["KeptReportView"];
export type ReportTestView = Schemas["ReportTestView"];
export type UninstallView = Schemas["UninstallView"];
export type LeftoverCategoryView = Schemas["LeftoverCategoryView"];
export type LeftoverItemView = Schemas["LeftoverItemView"];
export type DictationView = Schemas["DictationView"];
export type DictationState = Schemas["DictationState"];
export type DictationResult = Schemas["DictationResult"];
export type DictationOutcome = Schemas["DictationOutcome"];
export type DictationReason = Schemas["DictationReason"];
export type DictationLiveView = Schemas["DictationLiveView"];
export type DictationScene = Schemas["DictationScene"];
export type DictationInto = Schemas["DictationInto"];
export type DictationTerm = Schemas["DictationTerm"];
export type DictationKeyView = Schemas["DictationKeyView"];
export type DictationKeyBody = Schemas["DictationKeyBody"];
export type DictationKeyState = Schemas["DictationKeyState"];
export type DictationTyping = Schemas["DictationTyping"];
export type DictationEscape = Schemas["DictationEscape"];
export type TidySource = Schemas["TidySource"];
export type ClipboardMode = Schemas["ClipboardMode"];
export type HistoryRetention = Schemas["HistoryRetention"];
export type DeliveryKind = Schemas["DeliveryKind"];
export type StyleBucket = Schemas["StyleBucket"];
export type HistoryEntry = Schemas["HistoryEntry"];
export type HistoryView = Schemas["HistoryView"];
export type HistoryRetidyBody = Schemas["HistoryRetidyBody"];
export type DictationSnippet = Schemas["DictationSnippet"];
export type SnippetsView = Schemas["SnippetsView"];
export type AppStyleOverride = Schemas["AppStyleOverride"];
export type PerAppStyles = Schemas["PerAppStyles"];

/** Payloads streamed on the `/events` WebSocket. */
export type GhostEvent =
  | (Omit<Schemas["StatusEvent"], "type"> & { type: "status" })
  | (Omit<Schemas["LogEvent"], "type"> & { type: "log" })
  | (Omit<Schemas["DictationEvent"], "type"> & { type: "dictation" });

export type Unsubscribe = () => void;

export interface EventStream {
  /** Receive the initial Status event, then every event. `onClose` fires on disconnect. */
  subscribe(onEvent: (e: GhostEvent | Status) => void, onClose?: () => void): Unsubscribe;
}

export interface Transport {
  fetch: typeof fetch;
  baseUrl: string;
  events: EventStream;
}

/** Narrow an incoming `/events` message into a tagged `GhostEvent`. */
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

  // --- status & listening ------------------------------------------------------
  health() {
    return unwrap(this.api.GET("/health"));
  }
  status() {
    return unwrap(this.api.GET("/status"));
  }
  listening() {
    return unwrap(this.api.GET("/listening"));
  }
  setListening(listening: boolean, minutes?: number | null) {
    return unwrap(
      this.api.PUT("/listening", {
        body: { listening, ...(minutes != null ? { minutes } : {}) },
      }),
    );
  }

  // --- audio devices & settings ------------------------------------------------
  devices() {
    return unwrap(this.api.GET("/devices"));
  }
  audioDevices() {
    return unwrap(this.api.GET("/audio/devices"));
  }
  setAudioInput(device: string | null) {
    return unwrap(this.api.PUT("/audio/input", { body: { device } }));
  }
  settings() {
    return unwrap(this.api.GET("/settings"));
  }
  updateSettings(values: Record<string, string | null>) {
    return unwrap(this.api.PUT("/settings", { body: { values } }));
  }

  // --- dictation ---------------------------------------------------------------
  dictation() {
    return unwrap(this.api.GET("/dictation"));
  }
  startDictation() {
    return unwrap(this.api.POST("/dictation/start"));
  }
  stopDictation() {
    return unwrap(this.api.POST("/dictation/stop"));
  }
  toggleDictation() {
    return unwrap(this.api.POST("/dictation/toggle"));
  }
  cancelDictation() {
    return unwrap(this.api.POST("/dictation/cancel"));
  }
  dictationKey() {
    return unwrap(this.api.GET("/dictation/key"));
  }
  setDictationKey(body: DictationKeyBody) {
    return unwrap(this.api.PUT("/dictation/key", { body }));
  }
  changeDictationKey() {
    return unwrap(this.api.POST("/dictation/key/change"));
  }
  allowDictationEscape() {
    return unwrap(this.api.POST("/dictation/key/escape"));
  }
  allowDictationTyping() {
    return unwrap(this.api.POST("/dictation/key/typing"));
  }
  dictationHistory(params?: { q?: string; limit?: number }) {
    return unwrap(
      this.api.GET("/dictation/history", {
        params: params ? { query: params } : undefined,
      }),
    );
  }
  deleteDictationHistoryEntry(id: string) {
    return unwrap(
      this.api.DELETE("/dictation/history/{id}", { params: { path: { id } } }),
    );
  }
  clearDictationHistory() {
    return unwrap(this.api.DELETE("/dictation/history"));
  }
  retidyDictationHistory(id: string, level: number) {
    return unwrap(
      this.api.POST("/dictation/history/{id}/retidy", {
        params: { path: { id } },
        body: { level },
      }),
    );
  }
  dictationSnippets() {
    return unwrap(this.api.GET("/dictation/snippets"));
  }
  setDictationSnippets(snippets: DictationSnippet[]) {
    return unwrap(this.api.PUT("/dictation/snippets", { body: { snippets } }));
  }
  dictationStyles() {
    return unwrap(this.api.GET("/dictation/styles"));
  }
  setDictationStyles(styles: PerAppStyles) {
    return unwrap(this.api.PUT("/dictation/styles", { body: styles }));
  }

  // --- speech models -----------------------------------------------------------
  speechModels() {
    return unwrap(this.api.GET("/speech-models"));
  }
  fetchSpeechModels() {
    return unwrap(this.api.POST("/speech-models/fetch"));
  }

  // --- password vault (write-only) ---------------------------------------------
  passwords() {
    return unwrap(this.api.GET("/passwords"));
  }
  setPassword(name: string, value: string) {
    return unwrap(
      this.api.PUT("/passwords/{name}", { params: { path: { name } }, body: { value } }),
    );
  }
  deletePassword(name: string) {
    return unwrap(this.api.DELETE("/passwords/{name}", { params: { path: { name } } }));
  }
  unlockPasswords() {
    return unwrap(this.api.POST("/passwords/unlock"));
  }

  // --- error reports & uninstall -----------------------------------------------
  reports() {
    return unwrap(this.api.GET("/reports"));
  }
  setReports(send: boolean) {
    return unwrap(this.api.PUT("/reports/choice", { body: { send } }));
  }
  testReport() {
    return unwrap(this.api.POST("/reports/test"));
  }
  uninstallView() {
    return unwrap(this.api.GET("/uninstall"));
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
