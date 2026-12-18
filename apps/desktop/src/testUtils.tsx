/**
 * Lightweight React 19 + happy-dom test harness for Ghost desktop component tests.
 * Provides a mock GhostClient with an injectable `/events` stream, ToastProvider, and DOM helpers.
 */
import type {
  DevicesView,
  DictationKeyView,
  DictationLiveView,
  GhostClient,
  GhostEvent,
  HistoryEntry,
  HistoryView,
  PasswordsView,
  PerAppStyles,
  ReportsView,
  SnippetsView,
  SpeechModelsView,
  Status,
  UninstallView,
} from "@ghost/client-ts";
import { GhostProvider } from "@ghost/ui";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { vi } from "vitest";

import { ToastProvider } from "./ui";

// Tell React 19 that we are in an act() environment.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

export function ensureDomShims(): void {
  if (typeof window !== "undefined" && typeof window.matchMedia !== "function") {
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      value: () => ({
        matches: true,
        media: "",
        onchange: null,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => false,
      }),
    });
  }
  if (typeof HTMLDialogElement !== "undefined") {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function showModal() {
        this.setAttribute("open", "");
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function close() {
        this.removeAttribute("open");
      };
    }
  }
}

export function defaultStatus(): Status {
  return {
    version: "2026.12.7",
    phase: "passive",
    models_ready: true,
    not_listening: null,
    debug_audio: null,
    uptime_secs: 42,
    build: { kind: "dev", commit: "44c3f7d0", dirty: false },
  };
}

export function defaultKeyView(overrides: Partial<DictationKeyView> = {}): DictationKeyView {
  return {
    on: true,
    key: "F9",
    state: "ready",
    typing: "allowed",
    escape: "allowed",
    into: "cursor",
    clipboard_mode: "on_fallback",
    history_retention: "days7",
    tidy: true,
    tidy_level: 45,
    tidy_source: "subscription",
    tidy_with: "Claude Code",
    subscription: true,
    openrouter: false,
    dictionary: [],
    snippets: [],
    styles: defaultStyles(),
    ...overrides,
  };
}

export function defaultStyles(overrides: Partial<PerAppStyles> = {}): PerAppStyles {
  return {
    enabled: true,
    code_level: 15,
    chat_level: 45,
    writing_level: 75,
    overrides: [],
    ...overrides,
  };
}

export function defaultModels(overrides: Partial<SpeechModelsView> = {}): SpeechModelsView {
  return {
    ready: true,
    folder: "/home/user/.local/share/ghost/models",
    free_bytes: 10_000_000_000,
    missing: [],
    missing_bytes: 0,
    fetch: {
      state: "idle",
      file: null,
      done_bytes: 0,
      total_bytes: 0,
      error: null,
    },
    ...overrides,
  };
}

export function defaultDevices(overrides: Partial<DevicesView> = {}): DevicesView {
  return {
    current_input: null,
    current_output: null,
    inputs: [
      { id: 1, name: "alsa_input.usb-mic", description: "USB Condenser Mic", direction: "input", is_default: true },
      { id: 2, name: "bluez_input.headset", description: "Bluetooth Headset", direction: "input", is_default: false },
    ],
    outputs: [],
    ...overrides,
  };
}

export function defaultPasswords(overrides: Partial<PasswordsView> = {}): PasswordsView {
  return {
    passwords: [],
    vault: { state: "open", path: "/home/user/.local/share/ghost/vault", reason: null },
    ...overrides,
  };
}

export function defaultReports(overrides: Partial<ReportsView> = {}): ReportsView {
  return {
    available: true,
    install_id: "inst-1",
    kept: [],
    pending: 0,
    send: true,
    ...overrides,
  };
}

export function defaultUninstall(): UninstallView {
  return {
    install: "deb",
    finish: "sudo apt remove heka-ghost-desktop",
    categories: [],
  };
}

export function makeLiveView(overrides: Partial<DictationLiveView> = {}): DictationLiveView {
  return {
    scene: "listening",
    key: true,
    level: 0.4,
    text: null,
    into: "cursor",
    seconds: 1.2,
    limit_secs: 600,
    sentence: null,
    app_id: null,
    style_bucket: null,
    ...overrides,
  };
}

export function makeHistoryEntry(overrides: Partial<HistoryEntry> = {}): HistoryEntry {
  return {
    id: "entry-1",
    created_at: new Date().toISOString(),
    app_id: "code",
    style_bucket: "code",
    delivered_via: "input_method",
    raw_text: "um fix the build script",
    text: "Fix the build script.",
    tidy_level: 15,
    tidy_source: "subscription",
    snippets_applied: [],
    ...overrides,
  };
}

export interface MockClientHarness {
  client: GhostClient;
  emit: (event: GhostEvent | Status) => void;
  mocks: {
    toggleDictation: ReturnType<typeof vi.fn>;
    dictationKey: ReturnType<typeof vi.fn>;
    setDictationKey: ReturnType<typeof vi.fn>;
    changeDictationKey: ReturnType<typeof vi.fn>;
    allowDictationTyping: ReturnType<typeof vi.fn>;
    allowDictationEscape: ReturnType<typeof vi.fn>;
    dictationHistory: ReturnType<typeof vi.fn>;
    deleteDictationHistoryEntry: ReturnType<typeof vi.fn>;
    clearDictationHistory: ReturnType<typeof vi.fn>;
    retidyDictationHistory: ReturnType<typeof vi.fn>;
    dictationSnippets: ReturnType<typeof vi.fn>;
    setDictationSnippets: ReturnType<typeof vi.fn>;
    dictationStyles: ReturnType<typeof vi.fn>;
    setDictationStyles: ReturnType<typeof vi.fn>;
    speechModels: ReturnType<typeof vi.fn>;
    fetchSpeechModels: ReturnType<typeof vi.fn>;
    audioDevices: ReturnType<typeof vi.fn>;
    setAudioInput: ReturnType<typeof vi.fn>;
    passwords: ReturnType<typeof vi.fn>;
    setPassword: ReturnType<typeof vi.fn>;
    deletePassword: ReturnType<typeof vi.fn>;
    unlockPasswords: ReturnType<typeof vi.fn>;
    reports: ReturnType<typeof vi.fn>;
    setReports: ReturnType<typeof vi.fn>;
    uninstallView: ReturnType<typeof vi.fn>;
  };
}

export function createMockClient(opts?: {
  status?: Status;
  keyView?: DictationKeyView;
  models?: SpeechModelsView;
  history?: HistoryView;
  snippets?: SnippetsView;
  styles?: PerAppStyles;
  devices?: DevicesView;
  passwords?: PasswordsView;
  reports?: ReportsView;
}): MockClientHarness {
  let keyState = opts?.keyView ?? defaultKeyView();
  let stylesState = opts?.styles ?? defaultStyles();
  let snippetsState = opts?.snippets?.snippets ?? [];
  let devicesState = opts?.devices ?? defaultDevices();
  let modelsState = opts?.models ?? defaultModels();
  let historyState = opts?.history ?? { entries: [], retention: "days7" as const };
  let passwordsState = opts?.passwords ?? defaultPasswords();
  let reportsState = opts?.reports ?? defaultReports();

  const listeners = new Set<(e: GhostEvent | Status) => void>();
  const initialStatus = opts?.status ?? defaultStatus();

  const mocks = {
    toggleDictation: vi.fn(async () => ({ state: "recording" })),
    dictationKey: vi.fn(async () => keyState),
    setDictationKey: vi.fn(async (body: Record<string, unknown>) => {
      keyState = { ...keyState, ...body } as DictationKeyView;
      if (body.history_retention) {
        historyState = { ...historyState, retention: body.history_retention as HistoryView["retention"] };
      }
      return keyState;
    }),
    changeDictationKey: vi.fn(async () => {
      keyState = { ...keyState, key: "F10", on: true, state: "ready" };
      return keyState;
    }),
    allowDictationTyping: vi.fn(async () => {
      keyState = { ...keyState, typing: "allowed" };
      return keyState;
    }),
    allowDictationEscape: vi.fn(async () => {
      keyState = { ...keyState, escape: "allowed" };
      return keyState;
    }),
    dictationHistory: vi.fn(async (params?: { q?: string }) => {
      const q = params?.q?.toLowerCase();
      const entries = q
        ? historyState.entries.filter(
            (e) => e.text.toLowerCase().includes(q) || (e.app_id ?? "").toLowerCase().includes(q),
          )
        : historyState.entries;
      return { entries, retention: historyState.retention };
    }),
    deleteDictationHistoryEntry: vi.fn(async (id: string) => {
      historyState = { ...historyState, entries: historyState.entries.filter((e) => e.id !== id) };
      return { ok: true };
    }),
    clearDictationHistory: vi.fn(async () => {
      historyState = { ...historyState, entries: [] };
      return { ok: true };
    }),
    retidyDictationHistory: vi.fn(async (id: string, level: number) => {
      const existing = historyState.entries.find((e) => e.id === id) ?? makeHistoryEntry({ id });
      const updated = { ...existing, tidy_level: level, text: `[L${level}] ${existing.text}` };
      historyState = {
        ...historyState,
        entries: historyState.entries.map((e) => (e.id === id ? updated : e)),
      };
      return updated;
    }),
    dictationSnippets: vi.fn(async () => ({ snippets: snippetsState })),
    setDictationSnippets: vi.fn(async (next: SnippetsView["snippets"]) => {
      snippetsState = next ?? [];
      return { snippets: snippetsState };
    }),
    dictationStyles: vi.fn(async () => stylesState),
    setDictationStyles: vi.fn(async (next: PerAppStyles) => {
      stylesState = next;
      return stylesState;
    }),
    speechModels: vi.fn(async () => modelsState),
    fetchSpeechModels: vi.fn(async () => {
      modelsState = {
        ...modelsState,
        fetch: { state: "fetching", file: "encoder.int8.onnx", done_bytes: 50_000_000, total_bytes: 100_000_000, error: null },
      };
      return modelsState;
    }),
    audioDevices: vi.fn(async () => devicesState),
    setAudioInput: vi.fn(async (device: string | null) => {
      devicesState = { ...devicesState, current_input: device };
      return devicesState;
    }),
    passwords: vi.fn(async () => passwordsState),
    setPassword: vi.fn(async (name: string) => {
      passwordsState = {
        ...passwordsState,
        passwords: [
          ...passwordsState.passwords.filter((p) => p.name !== name),
          { name, in_env: false, in_vault: true, set: true, last_used: null, updated_at: null, used_by: [] },
        ],
      };
      return { name, set: true, restart_required: false };
    }),
    deletePassword: vi.fn(async (name: string) => {
      passwordsState = {
        ...passwordsState,
        passwords: passwordsState.passwords.filter((p) => p.name !== name),
      };
      return { name, set: false, restart_required: false };
    }),
    unlockPasswords: vi.fn(async () => ({ unlocked: true, vault: passwordsState.vault })),
    reports: vi.fn(async () => reportsState),
    setReports: vi.fn(async (send: boolean) => {
      reportsState = { ...reportsState, send };
      return reportsState;
    }),
    uninstallView: vi.fn(async () => defaultUninstall()),
  };

  const client = {
    ...mocks,
    events: {
      subscribe(onEvent: (e: GhostEvent | Status) => void) {
        listeners.add(onEvent);
        onEvent(initialStatus);
        return () => {
          listeners.delete(onEvent);
        };
      },
    },
  } as unknown as GhostClient;

  return {
    client,
    mocks,
    emit(event) {
      for (const fn of listeners) fn(event);
    },
  };
}

export async function mountWithGhost(
  ui: ReactNode,
  client: GhostClient,
): Promise<{ container: HTMLDivElement; unmount: () => Promise<void> }> {
  ensureDomShims();
  const container = document.createElement("div");
  document.body.appendChild(container);
  let root: Root | null = null;
  await act(async () => {
    root = createRoot(container);
    root.render(
      <GhostProvider client={client}>
        <ToastProvider>{ui}</ToastProvider>
      </GhostProvider>,
    );
  });
  return {
    container,
    async unmount() {
      await act(async () => {
        root?.unmount();
      });
      container.remove();
    },
  };
}

export async function setInputValue(
  el: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement,
  value: string,
): Promise<void> {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : el instanceof HTMLSelectElement
        ? HTMLSelectElement.prototype
        : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  await act(async () => {
    setter?.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

export async function clickEl(el: Element): Promise<void> {
  await act(async () => {
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  });
}
