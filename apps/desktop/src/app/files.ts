/**
 * Paths and files for the screens that show Ghost's folder (ADR 0035) and what Ghost made
 * (ADR 0033): paths written from ~, sizes in words, and revealing a folder or opening a file
 * through Tauri's opener (a browser build cannot, and says so).
 */

/** Ghost's folder, as the design system writes it. */
export const CONFIG_DIR = "~/.config/ghost";

/** A path as the design system writes it: the operator's home collapsed to ~. */
export function tildePath(path: string | null | undefined): string {
  if (!path) return "";
  return path.replace(/^(?:\/home\/[^/]+|\/Users\/[^/]+|\/root)(?=\/|$)/, "~");
}

/** The folder a file is in: "~/.config/ghost" for "~/.config/ghost/AGENTS.md". */
export const folderOf = (path: string) => path.replace(/\/[^/]+$/, "") || path;

export function formatBytes(n: number): string {
  return n < 1024 ? `${n} bytes` : n < 1024 * 1024 ? `${Math.round(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * Reveal a folder (or a file, selected) in the operator's file manager. Inside Tauri the
 * opener plugin does it; in a browser (`make desktop-web`) there is no way, so the caller
 * shows the path instead.
 */
export async function revealFolder(path: string): Promise<{ ok: true } | { ok: false; path: string }> {
  const shown = tildePath(path);
  if (!("__TAURI_INTERNALS__" in window)) return { ok: false, path: shown };
  try {
    const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
    await revealItemInDir(path);
    return { ok: true };
  } catch {
    return { ok: false, path: shown };
  }
}

/** Open a file Ghost made with the operator's default app (ADR 0033); a browser can't. */
export async function openFile(path: string): Promise<{ ok: true } | { ok: false; path: string }> {
  const shown = tildePath(path);
  if (!("__TAURI_INTERNALS__" in window)) return { ok: false, path: shown };
  try {
    const { openPath } = await import("@tauri-apps/plugin-opener");
    await openPath(path);
    return { ok: true };
  } catch {
    return { ok: false, path: shown };
  }
}
