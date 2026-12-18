import { createContext } from "react";

import { ARCS, GHOST_PATH, GHOST_PATH_SMALL, MARK_STATES, type MarkState, WISP, lineHue } from "@ghost/ui";

import { cx } from "./cx";
import { Mascot, type VoiceLevel } from "./Mascot";

export { GHOST_PATH, GHOST_PATH_SMALL, lineHue };

export function GhostGlyph({ size = 16, className, title }: { size?: number; className?: string; title?: string }) {
  return <Mascot size={size} frame={WISP.rest} title={title} className={cx("g-ghost-glyph", className)} />;
}

export type { MarkState };

export interface GhostChipProps {
  size?: number;
  state?: MarkState;
  ring?: "arc" | "none";
  mood?: string | null;
  hovered?: boolean;
  trigger?: number;
  idle?: boolean;
  level?: VoiceLevel;
  className?: string;
  title?: string;
}

export function GhostChip({ size = 40, state = "idle", ring = "none", mood, hovered, trigger, idle, level, className, title }: GhostChipProps) {
  const tint = MARK_STATES[state].tint;
  const off = state === "off";
  const wisp = Math.round(size * (ring === "arc" ? 0.66 : 0.84));
  const live = mood !== undefined || hovered || (trigger ?? 0) > 0 || idle;
  const [a0, a1] = ARCS[state];
  const R = 39;
  const pt = (deg: number) => [50 + R * Math.cos((deg * Math.PI) / 180), 50 + R * Math.sin((deg * Math.PI) / 180)].map((v) => v.toFixed(2)).join(" ");
  const hair = 100 / size;
  return (
    <span
      className={cx("g-chip", off && "is-off", className)}
      style={{ width: size, height: size, ["--chip-tint" as string]: off ? "#7d8796" : tint }}
      role={title ? "img" : undefined}
      aria-label={title}
      aria-hidden={title ? undefined : true}
    >
      {ring === "arc" && (
        <svg className="g-chip__ring" viewBox="0 0 100 100" aria-hidden>
          <circle cx="50" cy="50" r={R} fill="none" stroke="#eafcff" strokeOpacity={0.3} strokeWidth={hair} />
          {state === "speaking" ? (
            <circle cx="50" cy="50" r={R} fill="none" stroke={tint} strokeWidth={hair * 2} />
          ) : (
            !off && <path d={`M${pt(a0)}A${R} ${R} 0 0 1 ${pt(a1)}`} fill="none" stroke={tint} strokeWidth={hair * 2} strokeLinecap="round" />
          )}
        </svg>
      )}
      <span className="g-chip__wisp">
        {live ? (
          <Mascot size={wisp} lit={off ? "#9aa3b2" : tint} mood={mood} hovered={hovered} trigger={trigger} idle={idle} level={level} />
        ) : (
          <Mascot size={wisp} lit={off ? "#9aa3b2" : tint} frame={WISP.rest} />
        )}
      </span>
      {off && (
        <svg className="g-chip__strike" viewBox="0 0 100 100" aria-hidden>
          <line x1="22" y1="78" x2="78" y2="22" stroke="#f87171" strokeWidth={hair * 3} strokeLinecap="round" />
        </svg>
      )}
    </span>
  );
}

export function GhostMark({ size = 28, state = "idle", className }: { size?: number; state?: MarkState; className?: string }) {
  return <GhostChip size={size} state={state} className={className} />;
}

export const GlyphSizeContext = createContext<"sm" | "md" | "lg" | null>(null);
