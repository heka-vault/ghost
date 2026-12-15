/**
 * Owner: settings. Pure model, selector parsing, presentation copy, and state transitions for
 * Ghost's single linked T3 Code thread (ADR 0081, M5).
 *
 * No React, no storage, no automatic selection, and no promises that voice command routing
 * is active by default.
 */
import type {
  ThreadChoiceView,
  ThreadLinkChoicesRequest,
  ThreadLinkChoicesView,
  ThreadLinkView,
} from "@ghost/client-ts";

import type { Tone } from "../../ui";

/** Mirrors `crates/ghost-api/src/thread_link.rs`. */
export const MAX_IDENTIFIER_BYTES = 256;
export const MAX_PROJECT_PATH_BYTES = 4096;

export const UNLINKED_VIEW: ThreadLinkView = {
  state: "unlinked",
  verified: false,
  link: null,
  title: null,
  problem: null,
};

const encoder = new TextEncoder();
const utf8Bytes = (s: string) => encoder.encode(s).length;
// eslint-disable-next-line no-control-regex
const CONTROL_CHAR = /[\u0000-\u001F\u007F-\u009F]/;

export type ParsedProjectSelector =
  | { ok: true; kind: "path" | "id"; value: string; request: ThreadLinkChoicesRequest }
  | { ok: false; error: string };

/**
 * Parse the operator's explicit workspace path or pasted T3 project ID into the exact request
 * body for `POST /thread-link/choices`. Ghost never guesses a project from cwd.
 */
export function parseProjectSelector(raw: string): ParsedProjectSelector {
  const value = raw.trim();
  if (!value) {
    return { ok: false, error: "Enter a full workspace folder path or paste a T3 project ID." };
  }
  if (value.startsWith("~")) {
    return {
      ok: false,
      error: "Enter the full path starting with /, not ~ (for example /home/you/projects/app).",
    };
  }
  if (value.startsWith("/")) {
    if (utf8Bytes(value) > MAX_PROJECT_PATH_BYTES) {
      return { ok: false, error: "That workspace path is too long." };
    }
    if (CONTROL_CHAR.test(value)) {
      return { ok: false, error: "That workspace path contains unsupported characters." };
    }
    return { ok: true, kind: "path", value, request: { project_path: value } };
  }
  if (value.startsWith(".") || value.includes("/") || value.includes("\\")) {
    return {
      ok: false,
      error: "Enter a full workspace path starting with /, or paste a T3 project ID.",
    };
  }
  if (value.startsWith("-")) {
    return { ok: false, error: "A T3 project ID cannot start with '-'." };
  }
  if (utf8Bytes(value) > MAX_IDENTIFIER_BYTES) {
    return { ok: false, error: "That project ID is too long." };
  }
  if (CONTROL_CHAR.test(value) || /\s/.test(value)) {
    return {
      ok: false,
      error: "A T3 project ID cannot contain spaces or line breaks. For a folder path, start with /.",
    };
  }
  return { ok: true, kind: "id", value, request: { project_id: value } };
}

/** Readable fallback when T3 provides no non-empty title. */
export function threadTitle(title: string | null | undefined): string {
  const t = (title ?? "").trim();
  return t || "Untitled thread";
}

/** Human-readable label for a T3 environment ID. */
export function environmentLabel(environmentId: string | null | undefined): string {
  if (!environmentId || environmentId === "local") return "Local T3 Code";
  return environmentId;
}

export interface LinkSummary {
  badgeLabel: string;
  badgeTone: Tone;
  badgeDot: boolean;
  headline: string;
  description: string;
  problem: string | null;
  problemTone: "warn" | "danger";
  canUnlink: boolean;
  canBrowseLinkedProject: boolean;
}

/** Plain-language summary of the current stored T3 destination and verification state. */
export function linkSummary(view: ThreadLinkView): LinkSummary {
  const env = environmentLabel(view.link?.environment_id);
  const canBrowseLinkedProject = !!view.link?.project_id;
  switch (view.state) {
    case "unlinked":
      return {
        badgeLabel: "Not linked",
        badgeTone: "neutral",
        badgeDot: false,
        headline: "No thread linked",
        description: "Enter a workspace folder path or T3 project ID below to list threads and link one explicitly.",
        problem: null,
        problemTone: "warn",
        canUnlink: false,
        canBrowseLinkedProject: false,
      };
    case "ready":
      return {
        badgeLabel: view.verified ? "Verified" : "Linked",
        badgeTone: view.verified ? "ok" : "neutral",
        badgeDot: view.verified,
        headline: threadTitle(view.title),
        description: `${env} · verified destination in T3 Code.`,
        problem: view.problem,
        problemTone: "warn",
        canUnlink: true,
        canBrowseLinkedProject,
      };
    case "read_only":
      return {
        badgeLabel: "Read-only",
        badgeTone: "warn",
        badgeDot: true,
        headline: threadTitle(view.title),
        description: `${env} · saved link kept until you switch or unlink.`,
        problem: view.problem ?? "The linked thread is read-only and cannot accept commands.",
        problemTone: "warn",
        canUnlink: true,
        canBrowseLinkedProject,
      };
    case "archived":
      return {
        badgeLabel: "Archived",
        badgeTone: "warn",
        badgeDot: true,
        headline: threadTitle(view.title),
        description: `${env} · saved link kept until you switch or unlink.`,
        problem: view.problem ?? "The linked thread is archived and cannot accept commands.",
        problemTone: "warn",
        canUnlink: true,
        canBrowseLinkedProject,
      };
    case "broken":
      return {
        badgeLabel: "Broken",
        badgeTone: "danger",
        badgeDot: true,
        headline: view.title?.trim() || (view.link ? "Saved thread could not be verified" : "Saved link is invalid"),
        description: view.link
          ? `${env} · saved link kept until you switch or unlink.`
          : "Saved link kept until you unlink or choose another thread.",
        problem: view.problem ?? "The saved thread link could not be verified.",
        problemTone: "danger",
        canUnlink: true,
        canBrowseLinkedProject,
      };
    case "unreachable":
      return {
        badgeLabel: "Unreachable",
        badgeTone: "warn",
        badgeDot: true,
        headline: view.title?.trim() || "Saved T3 thread (unverified)",
        description: `${env} · saved link kept while T3 Code is unavailable.`,
        problem: view.problem ?? "T3 Code could not be reached to verify the saved link.",
        problemTone: "warn",
        canUnlink: true,
        canBrowseLinkedProject,
      };
  }
}

const STATUS_WORDS: Record<string, string> = {
  idle: "Idle",
  running: "Running",
  waiting: "Waiting for input",
  completed: "Completed",
  error: "Error",
};

/** Readable status label for a candidate thread row. */
export function choiceStatusLabel(status: string): string {
  const key = status.trim().toLowerCase();
  if (!key) return "Unknown";
  return STATUS_WORDS[key] ?? key.charAt(0).toUpperCase() + key.slice(1);
}

export interface ChoiceAction {
  isLinked: boolean;
  selectable: boolean;
  label: "Linked" | "Read-only" | "Link" | "Switch";
}

/** Explicit action available for one candidate thread row. */
export function choiceAction(choice: ThreadChoiceView, current: ThreadLinkView | null): ChoiceAction {
  const isLinked = current
    ? current.state !== "unlinked" &&
      !!current.link &&
      current.link.environment_id === choice.environment_id &&
      current.link.project_id === choice.project_id &&
      current.link.thread_id === choice.thread_id
    : choice.linked;
  if (isLinked) return { isLinked: true, selectable: false, label: "Linked" };
  if (choice.read_only) return { isLinked: false, selectable: false, label: "Read-only" };
  const hasExisting = !!current && current.state !== "unlinked";
  return { isLinked: false, selectable: true, label: hasExisting ? "Switch" : "Link" };
}

/** Keep already-loaded choice rows aligned with the current verified link without re-querying T3. */
export function reconcileChoices(
  choices: ThreadLinkChoicesView | null,
  current: ThreadLinkView | null,
): ThreadLinkChoicesView | null {
  if (!choices) return null;
  const target = current && current.state !== "unlinked" ? current.link : null;
  return {
    ...choices,
    choices: choices.choices.map((c) => ({
      ...c,
      linked:
        !!target &&
        target.environment_id === c.environment_id &&
        target.project_id === c.project_id &&
        target.thread_id === c.thread_id,
    })),
  };
}

/**
 * Pure UI state for Settings › General › Linked T3 thread.
 *
 * Invariants:
 * - No thread is ever selected automatically when choices load.
 * - Any load, list, link, or unlink error preserves the current `view` intact.
 */
export interface ThreadLinkUiState {
  view: ThreadLinkView | null;
  loading: boolean;
  loadError: string | null;
  choices: ThreadLinkChoicesView | null;
  choicesLoading: boolean;
  choicesError: string | null;
  linkingThreadId: string | null;
  unlinking: boolean;
  actionError: string | null;
}

export const INITIAL_THREAD_LINK_STATE: ThreadLinkUiState = {
  view: null,
  loading: false,
  loadError: null,
  choices: null,
  choicesLoading: false,
  choicesError: null,
  linkingThreadId: null,
  unlinking: false,
  actionError: null,
};

export type ThreadLinkAction =
  | { type: "load_start" }
  | { type: "load_ok"; view: ThreadLinkView }
  | { type: "load_err"; error: string }
  | { type: "project_changed" }
  | { type: "choices_start" }
  | { type: "choices_ok"; choices: ThreadLinkChoicesView }
  | { type: "choices_err"; error: string }
  | { type: "link_start"; threadId: string }
  | { type: "link_ok"; view: ThreadLinkView }
  | { type: "link_err"; error: string }
  | { type: "unlink_start" }
  | { type: "unlink_ok" }
  | { type: "unlink_err"; error: string }
  | { type: "clear_action_error" };

export function threadLinkReducer(state: ThreadLinkUiState, action: ThreadLinkAction): ThreadLinkUiState {
  switch (action.type) {
    case "load_start":
      return { ...state, loading: true, loadError: null };
    case "load_ok":
      return {
        ...state,
        loading: false,
        loadError: null,
        view: action.view,
        choices: reconcileChoices(state.choices, action.view),
      };
    case "load_err":
      // Preserve existing verified selection if a refresh fails.
      return { ...state, loading: false, loadError: action.error };
    case "project_changed":
    case "choices_start":
      // Never offer a switch to a result from a different workspace.
      return { ...state, choices: null, choicesLoading: action.type === "choices_start", choicesError: null, actionError: null };
    case "choices_ok":
      // Never auto-select any choice; only reflect the already-linked thread if present.
      return {
        ...state,
        choicesLoading: false,
        choicesError: null,
        choices: reconcileChoices(action.choices, state.view),
      };
    case "choices_err":
      return { ...state, choices: null, choicesLoading: false, choicesError: action.error };
    case "link_start":
      return { ...state, linkingThreadId: action.threadId, actionError: null };
    case "link_ok":
      return {
        ...state,
        linkingThreadId: null,
        actionError: null,
        loadError: null,
        view: action.view,
        choices: reconcileChoices(state.choices, action.view),
      };
    case "link_err":
      // Keep the previously linked destination untouched on any link/switch error.
      return { ...state, linkingThreadId: null, actionError: action.error };
    case "unlink_start":
      return { ...state, unlinking: true, actionError: null };
    case "unlink_ok":
      return {
        ...state,
        unlinking: false,
        actionError: null,
        loadError: null,
        view: UNLINKED_VIEW,
        choices: reconcileChoices(state.choices, UNLINKED_VIEW),
      };
    case "unlink_err":
      // Keep the current destination untouched if unlinking fails.
      return { ...state, unlinking: false, actionError: action.error };
    case "clear_action_error":
      return { ...state, actionError: null };
  }
}
