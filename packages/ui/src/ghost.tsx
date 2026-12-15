import {
  type GhostClient,
  type GhostEvent,
  isEvent,
  type PendingProposal,
  type Status,
  type Turn,
} from "@ghost/client-ts";
import { createContext, type ReactNode, useContext, useEffect, useMemo, useState } from "react";

import { type Activity, addActivity } from "./activity";
import { createDevLive, type DevLive } from "./devLive";
import { createDictationLive, type DictationLive } from "./dictationLive";
import { createHearLive, type HearLive } from "./hearLive";
import { createSaidWords, type SaidWords } from "./said";
import { createReachLive, type ReachLive } from "./reachLive";
import { type Captions, captionHeard, captionPhase, captionTurn, noCaptions } from "./turns";
import { createVoiceLevel, type VoiceLevel } from "./voiceLevel";

export interface GhostState {
  client: GhostClient;
  status: Status | null;
  connected: boolean;
  /**
   * The live session's turns as they are shown: the operator's spoken pieces wait until the
   * turn closes, then appear together (see `Captions` in turns.ts).
   */
  turns: Turn[];
  /** How many spoken pieces of the operator's open turn are held back from `turns` (0 when none). */
  heldTurns: number;
  pending: PendingProposal | null;
  /** What the live session did, by name and never in words (ADR 0055); empty outside one. */
  activity: Activity[];
  /** The last playback interruption, retained across a batched cut and passive status. */
  speechCut?: Pick<Activity, "session_id" | "at"> | null;
  logs: { level: string; message: string; at: string }[];
  lastEvent: GhostEvent | null;
  /** Bumps whenever a conversation is created, edited, deleted or switched (ADR 0014). */
  conversationsVersion: number;
  /** Bumps whenever the waiting list changes (ADR 0029); re-read GET /waiting. */
  waitingVersion: number;
  /** Bumps whenever an app is connected, disconnected or changes state, or the permissions change (ADR 0034); re-read GET /apps. */
  appsVersion: number;
  /** Ghost's voice loudness while it speaks, outside React state (see voiceLevel.ts). Stable for the provider's life. */
  voice: VoiceLevel;
  /** The Hearing test's recorder and the mic's level while it is open, outside React state (see hearLive.ts). Stable for the provider's life. */
  hear: HearLive;
  /** Which words of Ghost's reply are heard now (ADR 0058), outside React state. Stable for the provider's life. */
  said: SaidWords;
  /** Bumps whenever a run with nobody there starts or ends (ADR 0060); re-read GET /runs. */
  runsVersion: number;
  /** Each call an agent makes, as counts and sizes (ADR 0060), outside React state. Stable for the provider's life. */
  reach: ReachLive;
  /** Developer's timing overlay and microphone meter (ADR 0073 as amended), outside React state. Stable for the provider's life. */
  dev: DevLive;
  /** A dictation going on (ADR 0077 as amended 2026-11-25): its scene, level and words, in memory only, outside React state. Stable for the provider's life. */
  dictation: DictationLive;
}

const Ctx = createContext<GhostState | null>(null);

/** Keeps a live mirror of the daemon over the event stream; reconnects on close. */
export function GhostProvider({ client, children, liveTurnsOnly = false }: {
  client: GhostClient;
  children: ReactNode;
  /** A speech overlay must never use a transcript snapshot as a fresh spoken reply. */
  liveTurnsOnly?: boolean;
}) {
  const [status, setStatus] = useState<Status | null>(null);
  const [connected, setConnected] = useState(false);
  const [captions, setCaptions] = useState<Captions<Turn>>(noCaptions);
  const [pending, setPending] = useState<PendingProposal | null>(null);
  const [activity, setActivity] = useState<Activity[]>([]);
  const [speechCut, setSpeechCut] = useState<GhostState["speechCut"]>(null);
  const [logs, setLogs] = useState<GhostState["logs"]>([]);
  const [lastEvent, setLastEvent] = useState<GhostEvent | null>(null);
  const [conversationsVersion, setConversationsVersion] = useState(0);
  const [waitingVersion, setWaitingVersion] = useState(0);
  const [appsVersion, setAppsVersion] = useState(0);
  const [voice] = useState(createVoiceLevel);
  const [hear] = useState(createHearLive);
  const [said] = useState(createSaidWords);
  const [runsVersion, setRunsVersion] = useState(0);
  const [reach] = useState(createReachLive);
  const [dev] = useState(createDevLive);
  const [dictation] = useState(createDictationLive);

  useEffect(() => {
    let stop: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let cancelled = false;

    const connect = () => {
      let statusSuperseded = false;
      stop = client.events.subscribe(
        (m) => {
          setConnected(true);
          if (!isEvent(m)) {
            statusSuperseded = true;
            setStatus(m);
            setPending(m.pending ?? null);
            if (liveTurnsOnly) return;
            // A snapshot can't say which pieces are of a turn still open: shown as they are.
            client
              .turns()
              .then((t) => setCaptions({ shown: t, held: [] }))
              .catch(() => {});
            return;
          }
          // Twenty a second while Ghost speaks: into the store, never into React state.
          if (m.type === "voice") {
            voice.set(m.level);
            return;
          }
          // The recorder's level, twenty a second while it is open: into its store as well.
          if (m.type === "hear") {
            hear.set(m.hear, m.level, m.speaking);
            return;
          }
          // About one a second while Ghost speaks: the words being heard (ADR 0058).
          if (m.type === "saying") {
            said.set(m.saying);
            return;
          }
          // Every call an agent makes, as counts and sizes (ADR 0060): into its store.
          if (m.type === "reach") {
            reach.push(m.reach);
            return;
          }
          // Developer's live views: a turn's timings, the meter fifteen a second (ADR 0073).
          if (m.type === "timing") {
            dev.pushTiming(m.timing);
            return;
          }
          if (m.type === "meter") {
            dev.pushMeter(m.meter);
            return;
          }
          // A dictation, fifteen a second while it listens: into its store, never into
          // `lastEvent` or any other state, since it carries the words being dictated.
          if (m.type === "dictation") {
            dictation.push(m.dictation);
            return;
          }
          setLastEvent(m);
          switch (m.type) {
            case "status":
              statusSuperseded = true;
              setStatus(m.status);
              setPending(m.status.pending ?? null);
              setCaptions((c) => captionPhase(c, m.status.phase));
              if (m.status.phase === "passive" || m.status.phase === "starting") {
                setActivity([]);
                said.set(null);
              }
              // The voice's last 0 can be lost with a dropped stream; the phase is the backstop.
              if (m.status.phase !== "speaking" && voice.get().level > 0) voice.set(0);
              break;
            case "turn":
              setCaptions((c) => captionTurn(c, m.turn));
              break;
            case "heard":
              // The operator's turn closed with the words the model was given (ADR 0058).
              setCaptions((c) => captionHeard(c, m.heard));
              break;
            case "pending":
              setPending(m.pending ?? null);
              break;
            case "activity":
              if (liveTurnsOnly && m.activity.kind === "cut") {
                setSpeechCut({ session_id: m.activity.session_id, at: m.activity.at });
              }
              setActivity((list) => addActivity(list, m.activity));
              break;
            case "log":
              setLogs((l) => [...l.slice(-499), { level: m.level, message: m.message, at: m.at }]);
              break;
            case "outcome":
              break;
            case "conversation":
              setConversationsVersion((v) => v + 1);
              break;
            case "waiting":
            case "question":
              // A question asked or settled changes what the waiting list shows (ADR 0051).
              setWaitingVersion((v) => v + 1);
              break;
            case "apps":
              setAppsVersion((v) => v + 1);
              break;
            case "run":
              setRunsVersion((v) => v + 1);
              break;
          }
        },
        () => {
          statusSuperseded = true;
          setConnected(false);
          if (liveTurnsOnly) {
            setCaptions(noCaptions());
            setSpeechCut(null);
            setActivity([]);
            said.set(null);
          }
          voice.set(0);
          hear.reset();
          dictation.reset();
          // Tear this subscription down before the next one, or its listeners keep
          // firing alongside the new ones and every event shows up twice.
          const s = stop;
          stop = null;
          s?.();
          if (!cancelled) timer = setTimeout(connect, 1500);
        },
      );
      // The daemon sends its snapshot when the bridge's socket opens, not when this page
      // (re)loads; ask once so a reloaded page is online before the next event.
      client
        .status()
        .then((m) => {
          if (cancelled || (liveTurnsOnly && statusSuperseded)) return;
          setConnected(true);
          setStatus(m);
          setPending(m.pending ?? null);
        })
        .catch(() => {});
    };
    connect();
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
      stop?.();
    };
  }, [client, voice, hear, said, reach, dev, dictation, liveTurnsOnly]);

  const value = useMemo(
    () => ({ client, status, connected, turns: captions.shown, heldTurns: captions.held.length, pending, activity, speechCut, logs, lastEvent, conversationsVersion, waitingVersion, appsVersion, voice, hear, said, runsVersion, reach, dev, dictation }),
    [client, status, connected, captions, pending, activity, speechCut, logs, lastEvent, conversationsVersion, waitingVersion, appsVersion, voice, hear, said, runsVersion, reach, dev, dictation],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useGhost(): GhostState {
  const v = useContext(Ctx);
  if (!v) throw new Error("useGhost must be used inside <GhostProvider>");
  return v;
}
