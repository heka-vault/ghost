/** Ghost, the apps it can use, and settings. Unanswered questions count on Ghost. */
import { RailDebugMark } from "./DebugMark";
import { useGhost } from "@ghost/ui";
import { Blocks, CircleArrowUp, FlaskConical, Settings2 } from "lucide-react";
import { type ReactNode, Suspense, lazy, useRef, useState } from "react";

import { useDesign } from "../design/context";
import { GhostChip, Tooltip, cx, liveLabel, useLive, versionLine } from "../ui";
import { ListeningSwitch, useListeningShortcut } from "./ListeningSwitch";
import { notListening, notListeningSub, sessionWords, typedSession } from "./listening";
import { markStateOf, moodOf } from "./mood";
import { FloatingSwitch } from "./FloatingSwitch";
import { hrefFor, usePath } from "./router";
import { navMatch } from "./routes";
import { useToday } from "./today";
import { liveNeeds } from "./day/live";
import { availableLine, useUpdate } from "./update";
import { DESKTOP_VERSION, difference } from "./version";

/** Design-mode chrome, compiled only in development. */
const DevMenu = import.meta.env.DEV ? lazy(() => import("../design/chrome").then((m) => ({ default: m.DevMenu }))) : null;

interface Item {
  id: string;
  to: string;
  label: string;
  icon: ReactNode;
  /** Route ids that light this row. */
  match: string[];
}

const MAIN: Item[] = [
  { id: "apps", to: "/apps", label: "Apps", icon: <Blocks />, match: ["apps"] },
];


export function Rail() {
  const path = usePath();
  const current = navMatch(path);
  const design = useDesign();
  const { status } = useGhost();
  const { connection, phase } = useLive();
  const today = useToday();
  useListeningShortcut();
  const [hover, setHover] = useState(false);

  const off = connection === "online" && phase === "passive" ? notListening(status) : null;
  const live = liveLabel(connection, phase);
  const inSession = !!status?.session_id;
  // A typed session opened no microphone (2026-11-13): it says typing, never listening.
  const typed = typedSession(status);
  const state = off ? "Not listening" : connection !== "online" ? live.title : inSession ? (phase === "speaking" ? "Speaking" : phase === "thinking" ? "Working" : typed ? "Typing" : "Listening") : phase === "starting" ? "Starting" : "Ready";
  const sub = off
    ? notListeningSub(off)
    : connection === "offline"
      ? "The Ghost service is stopped"
      : connection === "reconnecting"
        ? "Trying again now"
        : inSession
          ? status?.session_origin === "phone"
            ? "On your phone"
            : (sessionWords(status, "Ghost") ?? "With Ghost")
          : phase === "starting"
            ? "Loading voice models"
            : "Listening for its name";
  // What waits for the operator in the conversation: the live session's change once, even before the list has it.
  const open = liveNeeds(today.needs, inSession ? (status?.pending ?? null) : null);
  const needs = open.decide.length + open.answer.length;
  const working = today.working.length + (inSession ? 1 : 0);
  const inSettings = path.startsWith("/settings");
  const showSwitch = connection !== "offline" && connection !== "connecting";
  // ADR 0066: a new version, said quietly; Settings › General has the button.
  const [update] = useUpdate(DESKTOP_VERSION);
  const updateLine = availableLine(update);
  const version = useRef<{ line: string; other: string | null } | null>(null);
  if (status?.version) version.current = { line: versionLine(status.version, status.build), other: difference(status)?.window ?? null };

  return (
    <aside className="rail" aria-label="Ghost">
      <Tooltip
        side="right"
        content={
          <span className="rail__tip">
            <strong>{state}</strong>
            {sub && <span>{sub}</span>}
            {version.current && <span className="rail__tip-meta">{version.current.line}</span>}
            {version.current?.other && <span className="rail__tip-meta">This window is {version.current.other}</span>}
          </span>
        }
        asChild
      >
        <a
          className={cx("rail__presence", `is-${live.dot}`, off && "is-off", current === "session" && "is-current")}
          href={hrefFor("/")}
          aria-current={current === "session" ? "page" : undefined}
          aria-label={`Conversation. Ghost: ${state}${sub ? `, ${sub}` : ""}${working > 1 ? `. ${working} at work` : ""}${needs ? `. ${needs} need${needs === 1 ? "s" : ""} you` : ""}`}
          onPointerEnter={(e) => e.pointerType === "mouse" && setHover(true)}
          onPointerLeave={() => setHover(false)}
        >
          <span className="rail__wisp">
            <GhostChip size={44} ring="arc" state={markStateOf(phase, !!off, !!status?.pending)} mood={moodOf(phase, !!off, typed)} hovered={hover} />
            {needs > 0 && (
              <span className="rail__count t-num" aria-hidden>
                {needs}
              </span>
            )}
          </span>
          <span className="rail__state">{state}</span>
        </a>
      </Tooltip>
      <RailDebugMark status={status} />

      <nav className="rail__nav" aria-label="Main">
        <ul role="list">
          {MAIN.map((it) => {
            const on = !!current && it.match.includes(current);
            return (
              <li key={it.id}>
                <a className={cx("rail__item", on && "is-current")} href={hrefFor(it.to)} aria-current={on ? "page" : undefined}>
                  <span className="rail__icon">{it.icon}</span>
                  <span className="rail__label">{it.label}</span>
                </a>
              </li>
            );
          })}
        </ul>
      </nav>

      <div className="rail__foot">
        <ul role="list">
          {updateLine && (
            <li>
              <Tooltip side="right" content={updateLine} asChild>
                <a className="rail__item rail__item--small rail__update" href={hrefFor("/settings/about/updates")} aria-label={updateLine}>
                  <span className="rail__icon">
                    <CircleArrowUp />
                  </span>
                  <span className="rail__label">Update</span>
                </a>
              </Tooltip>
            </li>
          )}
          <li>
            <a className={cx("rail__item rail__item--small", inSettings && "is-current")} href={hrefFor("/settings/general")} aria-current={inSettings ? "page" : undefined}>
              <span className="rail__icon">
                <Settings2 />
              </span>
              <span className="rail__label">Settings</span>
            </a>
          </li>
        </ul>
        <div className="rail__controls">
          <FloatingSwitch />
          {showSwitch && <ListeningSwitch rail />}
        </div>
        {design && DevMenu && (
          <Suspense fallback={<span className="rail__dev" aria-hidden><FlaskConical /></span>}>
            <DevMenu />
          </Suspense>
        )}
      </div>
    </aside>
  );
}
