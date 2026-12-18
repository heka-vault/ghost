/**
 * Deterministic client-side preview of voice snippet expansion, matching `ghostd`'s
 * `crates/ghostd/src/dictation/snippets.rs`: longest-trigger-first, case-insensitive,
 * whole-phrase word-boundary matching in a single left-to-right pass (no recursion).
 */
import type { DictationSnippet } from "@ghost/client-ts";

const WORD_CHAR = /[\p{L}\p{N}_]/u;

function isWordChar(ch: string | undefined): boolean {
  return ch !== undefined && WORD_CHAR.test(ch);
}

function matchTriggerAt(
  chars: string[],
  start: number,
  prevChar: string | undefined,
  triggerChars: string[],
): number | null {
  if (triggerChars.length === 0) return null;
  const first = triggerChars[0];
  if (isWordChar(first) && isWordChar(prevChar)) return null;
  if (start + triggerChars.length > chars.length) return null;

  for (let i = 0; i < triggerChars.length; i++) {
    if (chars[start + i].toLowerCase() !== triggerChars[i].toLowerCase()) {
      return null;
    }
  }

  const last = triggerChars[triggerChars.length - 1];
  const nextChar = chars[start + triggerChars.length];
  if (isWordChar(last) && isWordChar(nextChar)) return null;

  return start + triggerChars.length;
}

export function previewSnippets(
  text: string,
  snippets: DictationSnippet[],
): { text: string; applied: string[] } {
  const active = snippets
    .map((snippet, index) => ({
      index,
      snippet,
      trig: snippet.trigger.trim(),
      trigChars: Array.from(snippet.trigger.trim()),
    }))
    .filter(
      (item) =>
        (item.snippet.enabled ?? true) &&
        item.trigChars.length > 0 &&
        item.snippet.expansion.length > 0,
    );

  if (active.length === 0 || text.length === 0) {
    return { text, applied: [] };
  }

  active.sort(
    (a, b) => b.trigChars.length - a.trigChars.length || a.index - b.index,
  );

  const chars = Array.from(text);
  const out: string[] = [];
  const applied: string[] = [];
  const seen = new Set<string>();

  let idx = 0;
  let prevChar: string | undefined = undefined;

  while (idx < chars.length) {
    let matched: { end: number; snippet: DictationSnippet } | null = null;
    for (const entry of active) {
      const end = matchTriggerAt(chars, idx, prevChar, entry.trigChars);
      if (end !== null) {
        matched = { end, snippet: entry.snippet };
        break;
      }
    }
    if (matched) {
      out.push(matched.snippet.expansion);
      const key = matched.snippet.trigger.toLowerCase();
      if (!seen.has(key)) {
        seen.add(key);
        applied.push(matched.snippet.trigger);
      }
      prevChar = chars[matched.end - 1];
      idx = matched.end;
    } else {
      const ch = chars[idx];
      out.push(ch);
      prevChar = ch;
      idx += 1;
    }
  }

  return { text: out.join(""), applied };
}
