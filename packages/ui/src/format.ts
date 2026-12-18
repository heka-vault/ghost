/** Formatting helpers shared by Ghost's desktop app and floating bubble. */
import type { Build, Status } from "@ghost/client-ts";

export type GhostPhase = "offline" | "starting" | "ready" | "recording" | "off";
export type Tone = "neutral" | "muted" | "ok" | "accent" | "warn" | "bad";

export function phaseOf(status: Status | null, connected: boolean): GhostPhase {
  if (!connected || !status) return "offline";
  if (status.not_listening) return "off";
  if (status.phase === "recording") return "recording";
  if (status.phase === "starting" || !status.models_ready) return "starting";
  return "ready";
}

export function phaseText(phase: GhostPhase): string {
  switch (phase) {
    case "offline":
      return "Offline";
    case "starting":
      return "Loading models";
    case "recording":
      return "Dictating";
    case "off":
      return "Listening paused";
    case "ready":
      return "Ready";
  }
}

export function relativeTime(iso: string | null | undefined, now = Date.now()): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  const secs = Math.max(0, Math.round((now - ms) / 1000));
  if (secs < 60) return "just now";
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.round(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.round(hours / 24)}d ago`;
}

export function formatTime(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleString();
}

export function errorText(err: unknown): string {
  if (err instanceof Error) return err.message;
  if (typeof err === "string") return err;
  return "Something went wrong";
}

export function buildText(build: Build | null | undefined): string {
  if (!build) return "";
  const parts: string[] = [build.kind];
  if (build.commit) parts.push(build.commit.slice(0, 7));
  if (build.dirty) parts.push("dirty");
  return parts.join(" · ");
}

export function versionLine(status: Status | null): string {
  if (!status) return "";
  const b = buildText(status.build);
  return b ? `${status.version} (${b})` : status.version;
}
