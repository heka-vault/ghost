/**
 * Copy text to the desktop clipboard: uses the Tauri shell's `clipboard_copy` command
 * (which writes via XWayland on Wayland so the selection survives cleanly) and falls
 * back to `navigator.clipboard.writeText` in plain browser or test environments.
 */
import { inTauri } from "../transport";

export async function copyText(text: string): Promise<void> {
  if (!text.trim()) throw new Error("Nothing to copy.");
  if (inTauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("clipboard_copy", { text });
    return;
  }
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  throw new Error("Clipboard is unavailable.");
}
