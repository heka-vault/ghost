/**
 * Owner: settings. The words of Settings › Sound › Dictation (ADR 0077 as amended 2026-11-25),
 * pure so they are tested without a browser: the key in GNOME's words made short, what the tidy
 * does with the words, and a line for each state that needs one. Ghost, key, type; never the
 * protocol's or the desktop's plumbing names.
 */
import type { DictationKeyView } from "@ghost/client-ts";

export const HOLD_OR_TAP = "Hold the key while you speak, or tap it to start and tap again to stop.";
export const BINDING = "GNOME will ask to let Ghost use the key, then to type for you.";
export const TYPES_WHERE = "Ghost types what you say where your cursor is.";
export const TYPING_ASKING = "Allow Ghost to type in GNOME’s dialog. Ghost asks for keyboard access only, never screen images.";

/**
 * GNOME's words for the key, short: “Press F9” is “F9”. Anything that isn't that one plain
 * shape is shown as GNOME gave it.
 */
export function keyName(words: string | null | undefined): string | null {
  const w = words?.trim();
  if (!w) return null;
  const m = /^press\s+(\S(?:.*\S)?)$/i.exec(w);
  return m && !/\s(or|and)\s/i.test(m[1]) ? m[1] : w;
}

/**
 * "Tidy with" (ADR 0078 as amended): Off, the operator's own Claude Code with one of its models,
 * or OpenRouter with one of a few quick models or another they name. OpenRouter's ids were
 * checked against `https://openrouter.ai/api/v1/models` on 2026-11-25.
 */
export const OPENROUTER_MODELS: readonly { id: string; label: string }[] = [
  { id: "anthropic/claude-haiku-5.5", label: "Claude Haiku 5.5" },
  { id: "google/gemini-3.5-flash-lite", label: "Gemini 3.5 Flash Lite" },
  { id: "meta-llama/llama-3.1-8b-instruct:nitro", label: "Llama 3.1 8B, fastest host" },
];
/** Claude Code's own names for its models, which its `--model` takes. */
export const CLAUDE_CODE_MODELS: readonly { id: string; label: string }[] = [
  { id: "haiku", label: "Haiku" },
  { id: "sonnet", label: "Sonnet" },
  { id: "opus", label: "Opus" },
];
/** The select's value for a model of OpenRouter's that isn't one of the listed. */
export const ANOTHER_OPENROUTER = "openrouter:*";

export type TidyChoiceView = Pick<DictationKeyView, "tidy_source" | "tidy_model" | "tidy_with" | "openrouter" | "subscription">;
export type TidyOption = { value: string; label: string; disabled?: boolean };
export type TidyGroup = { label: string | null; options: TidyOption[] };

/** The select's value for what the daemon says now. */
export function tidyValue(v: Pick<DictationKeyView, "tidy_source" | "tidy_model">): string {
  const model = v.tidy_model ?? "";
  if (v.tidy_source === "off") return "off";
  if (v.tidy_source === "subscription") return `subscription:${model}`;
  return OPENROUTER_MODELS.some((m) => m.id === model) ? `openrouter:${model}` : ANOTHER_OPENROUTER;
}

/**
 * The select's options, grouped: Off; Claude Code's three when it can tidy (it is Ghost's model
 * or on this computer) or is chosen now; OpenRouter's, disabled until its key is set. A
 * subscription's tidy chosen before there was a choice, with Ghost's model of another kind, is
 * shown as that.
 */
export function tidyOptions(v: TidyChoiceView): TidyGroup[] {
  const groups: TidyGroup[] = [{ label: null, options: [{ value: "off", label: "Off" }] }];
  const sub: TidyOption[] = [];
  if (v.subscription || v.tidy_source === "subscription") {
    for (const m of CLAUDE_CODE_MODELS) sub.push({ value: `subscription:${m.id}`, label: `Claude Code · ${m.label}` });
  }
  if (v.tidy_source === "subscription" && !v.tidy_model) sub.push({ value: "subscription:", label: v.tidy_with ? `Ghost’s model (${v.tidy_with})` : "Ghost’s model" });
  if (sub.length) groups.push({ label: "Your Claude Code, about 2 s", options: sub });
  const locked = !v.openrouter;
  groups.push({
    label: locked ? "OpenRouter, once its key is added" : "OpenRouter, under a second",
    options: [
      ...OPENROUTER_MODELS.map((m) => ({ value: `openrouter:${m.id}`, label: `OpenRouter · ${m.label}`, disabled: locked })),
      { value: ANOTHER_OPENROUTER, label: "Another OpenRouter model…", disabled: locked },
    ],
  });
  return groups;
}

/** What choosing `value` sends: the source and its model (`another` is the typed OpenRouter id). */
export function tidyBody(value: string, another = ""): { tidy_source: "off" | "subscription" | "openrouter"; tidy_model?: string } {
  if (value === "off") return { tidy_source: "off" };
  if (value === ANOTHER_OPENROUTER) return { tidy_source: "openrouter", tidy_model: another.trim() };
  const [source, ...rest] = value.split(":");
  const model = rest.join(":");
  return source === "subscription" ? { tidy_source: "subscription", tidy_model: model } : { tidy_source: "openrouter", tidy_model: model };
}

/** Under the select: where the words go and about how long, plainly. */
export function tidyWhere(v: Pick<DictationKeyView, "tidy_source" | "tidy_with" | "openrouter"> & { tidy_level?: number }): string {
  if (v.tidy_source === "off") return "Ghost types what it heard, as it heard it.";
  if (v.tidy_level === 0) return "Pure dictation: no model is asked.";
  if (v.tidy_source === "openrouter")
    return v.openrouter ? "Your words go to OpenRouter, under a second." : "Add your OpenRouter key below to tidy there. Until then Ghost types what it heard.";
  // Claude Code starts as you begin speaking (2026-12-01), so most of its start is behind you.
  if (v.tidy_with === "Claude Code") return "Your words go to Anthropic through your Claude Code: about 2 s after you stop, longer for a long dictation.";
  if (v.tidy_with) return `Your words go to ${v.tidy_with} to be tidied: a few seconds at most.`;
  return "No model is set up, so Ghost types what it heard.";
}

/** Where the key's words go (ADR 0077 as amended 2026-12-01), in the operator's words. */
export const DICTATE_INTO = [
  { value: "cursor", label: "The app I’m in", text: "Ghost types in the focused app and leaves your clipboard alone. Your desktop may show a sharing indicator for keyboard access. Ghost receives no screen images." },
  { value: "ghost", label: "Ghost’s message box", text: "Edit your draft in Ghost and choose Copy when you want it. This avoids remote keyboard access and leaves your clipboard alone." },
] as const;

export type DictateInto = (typeof DICTATE_INTO)[number]["value"];

export function dictateInto(v: Pick<DictationKeyView, "into">): (typeof DICTATE_INTO)[number] {
  return DICTATE_INTO.find((d) => d.value === v.into) ?? DICTATE_INTO[0];
}

/** The dictionary's bounds, the daemon's (`ghost_api::dictation`). */
export const DICTIONARY_MAX = 200;
export const TERM_MAX = 50;
export const SOUNDS_LIKE_MAX = 5;

type Term = NonNullable<DictationKeyView["dictionary"]>[number];

/** The dictionary as the field shows it: a term a line, its sounds-likes after a colon. */
export function dictionaryText(terms: readonly Term[] | undefined): string {
  return (terms ?? []).map((t) => (t.sounds_like?.length ? `${t.term}: ${t.sounds_like.join(", ")}` : t.term)).join("\n");
}

/**
 * The field's lines as a dictionary: "Parakeet" or "Parakeet: pair of keet, parakeets". Empty
 * lines go; the daemon keeps it within its bounds (too long, a repeat and anything past the
 * limits are left out there), and `problem` says the first thing it would drop.
 */
export function parseDictionary(text: string): { terms: Term[]; problem: string | null } {
  const terms: Term[] = [];
  let problem: string | null = null;
  for (const line of text.split("\n")) {
    const [head, ...rest] = line.split(":");
    const term = head.trim();
    if (!term) continue;
    const sounds_like = rest
      .join(":")
      .split(",")
      .map((w) => w.trim())
      .filter(Boolean);
    if (term.length > TERM_MAX || sounds_like.some((w) => w.length > TERM_MAX)) problem ??= `“${term.slice(0, 20)}…” is too long: ${TERM_MAX} characters at most.`;
    else if (sounds_like.length > SOUNDS_LIKE_MAX) problem ??= `“${term}” has more than ${SOUNDS_LIKE_MAX} ways it may be heard.`;
    terms.push({ term, sounds_like });
  }
  if (terms.length > DICTIONARY_MAX) problem ??= `That’s more than ${DICTIONARY_MAX} words.`;
  return { terms, problem };
}

/**
 * The tidy level's words (2026-12-01): 0 is pure dictation, 100 rewrites freely. The bands
 * are the daemon's (`ghostd::dictation::review::band`), held together by a test.
 */
export const TIDY_BANDS = [
  { from: 0, name: "Pure dictation", text: "Every word as heard, fillers too. No model is asked." },
  { from: 1, name: "Fix mistakes", text: "Misheard words, punctuation and capitals only." },
  { from: 40, name: "Clean", text: "Fillers, false starts and misheard words go; your words and order stay." },
  { from: 70, name: "Polished", text: "Well-formed sentences that say what you meant, in your voice." },
  { from: 90, name: "Rewrite", text: "Rewritten freely to get your point across, every point kept." },
] as const;

export function tidyBand(level: number): (typeof TIDY_BANDS)[number] {
  let band: (typeof TIDY_BANDS)[number] = TIDY_BANDS[0];
  for (const b of TIDY_BANDS) if (level >= b.from) band = b;
  return band;
}

/** A model id as OpenRouter writes them; null when it may be saved. */
export function tidyModelProblem(m: string): string | null {
  const t = m.trim();
  if (!t) return null; // empty: the default
  if (t.length > 100 || !/^[A-Za-z0-9._:/~-]+$/.test(t)) return "That isn’t an OpenRouter model id, like anthropic/claude-haiku-5.5.";
  return null;
}

/** A line under the section; `command`, when there is one, is in `text` and shown as code. */
export type KeyNote = { tone: "info" | "warn" | "danger"; text: string; command?: string };

/**
 * The lines a state needs, in order: why the key can't work here (and what to do instead), and
 * whether Ghost may type. Empty when all is well.
 */
export function keyNotes(v: Pick<DictationKeyView, "on" | "state" | "typing" | "into">): KeyNote[] {
  const out: KeyNote[] = [];
  if (v.state === "unavailable")
    out.push({
      tone: "info",
      text: "This desktop doesn’t let apps use a key this way. Set up a shortcut for ghostd dictate toggle. Keep Ghost running in the tray to receive the draft.",
      command: "ghostd dictate toggle",
    });
  else if (v.state === "refused") out.push({ tone: "warn", text: "GNOME said no to the key. Turn the switch off and on to be asked again." });
  else if (v.state === "failed") out.push({ tone: "danger", text: "Ghost couldn’t ask GNOME for the key." });
  if (v.on && v.into !== "ghost" && (v.typing === "refused" || v.typing === "unavailable"))
    out.push({ tone: "info", text: "Ghost can’t type here. Open Ghost to edit or copy the draft." });
  return out;
}

export type TypingRow = {
  label: string;
  tone: "ok" | "warn" | "neutral";
  dot?: boolean;
  text: string;
  action: string | null;
};

/**
 * Typing access in other apps (ADR 0077, ADR 0081): independent of the dictation key, so
 * spoken field dictation ("Hey Ghost, dictate this for me") can type without enabling F9.
 * Shows actual readiness, GNOME's brief remote-input indicator, and the fallback to a draft.
 */
export function typingRow(v: Pick<DictationKeyView, "typing">): TypingRow {
  switch (v.typing) {
    case "allowed":
      return {
        label: "Ready",
        tone: "ok",
        dot: true,
        text: "Ghost can type into the focused app when you finish dictating. GNOME briefly shows its remote-input indicator while Ghost types, with no screen images. If the field can’t be verified, Ghost keeps a draft.",
        action: null,
      };
    case "refused":
      return {
        label: "Refused",
        tone: "warn",
        text: "GNOME refused typing access, so spoken dictation falls back to a draft. Try again to allow keyboard-only access; GNOME briefly shows its remote-input indicator while Ghost types, with no screen images.",
        action: "Try again",
      };
    case "unavailable":
      return {
        label: "Unavailable",
        tone: "neutral",
        text: "This desktop doesn’t support remote keyboard typing, so spoken dictation falls back to a draft. Edit or copy it from Ghost’s tray.",
        action: null,
      };
    default:
      return {
        label: "Not allowed yet",
        tone: "neutral",
        text: "Spoken dictation falls back to a draft until you allow typing. GNOME asks once for keyboard-only access and briefly shows its remote-input indicator while Ghost types, with no screen images.",
        action: "Allow typing",
      };
  }
}

/** The switch is busy: a request in flight, or GNOME still asking. */
export function keyBusy(v: Pick<DictationKeyView, "state"> | null, pending: boolean): boolean {
  return pending || v?.state === "binding";
}

/**
 * Escape's row (2026-12-09): what Escape does, and whether Allow is offered. Shown with the key;
 * Allow asks GNOME (its dialog) for a key turned on before Escape could stop a dictation, or
 * after a no. Null when the desktop can't give it.
 */
export function escapeRow(v: Pick<DictationKeyView, "escape">): { text: string; allow: boolean } | null {
  switch (v.escape) {
    case "allowed":
      return { text: "Press Escape while Ghost listens or tidies to stop. Nothing is typed or copied.", allow: false };
    case "refused":
      return { text: "GNOME said no to Escape. Allow it to stop a dictation with Escape.", allow: true };
    case "unknown":
      return { text: "Let Escape stop a dictation. GNOME asks you once.", allow: true };
    default:
      return null;
  }
}

/** The key and Change key are shown once GNOME has given Ghost a key. */
export function keyShown(v: Pick<DictationKeyView, "on" | "state" | "key">): boolean {
  return v.on && v.state === "ready" && !!v.key;
}
