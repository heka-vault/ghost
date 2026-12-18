import {
  type GhostClient,
  type GhostEvent,
  isEvent,
  type Status,
} from "@ghost/client-ts";
import { createContext, type ReactNode, useContext, useEffect, useMemo, useState } from "react";

import { createDictationLive, type DictationLive } from "./dictationLive";

export interface GhostState {
  client: GhostClient;
  status: Status | null;
  connected: boolean;
  logs: { level: string; message: string; at: string }[];
  lastEvent: GhostEvent | null;
  /** Live dictation scene, mic level, and in-progress words (memory only, outside React state). */
  dictation: DictationLive;
}

const Ctx = createContext<GhostState | null>(null);

/** Keeps a live mirror of the dictation daemon over `/events`; reconnects on close. */
export function GhostProvider({ client, children }: {
  client: GhostClient;
  children: ReactNode;
}) {
  const [status, setStatus] = useState<Status | null>(null);
  const [connected, setConnected] = useState(false);
  const [logs, setLogs] = useState<GhostState["logs"]>([]);
  const [lastEvent, setLastEvent] = useState<GhostEvent | null>(null);
  const [dictation] = useState(createDictationLive);

  useEffect(() => {
    let stop: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let cancelled = false;

    const connect = () => {
      stop = client.events.subscribe(
        (m) => {
          setConnected(true);
          if (!isEvent(m)) {
            setStatus(m);
            return;
          }
          if (m.type === "dictation") {
            dictation.push(m.dictation);
            return;
          }
          setLastEvent(m);
          if (m.type === "status") {
            setStatus(m.status);
          } else if (m.type === "log") {
            setLogs((prev) => [...prev.slice(-199), { level: m.level, message: m.message, at: m.at }]);
          }
        },
        () => {
          setConnected(false);
          dictation.reset();
          if (!cancelled) {
            timer = setTimeout(connect, 1_500);
          }
        },
      );
    };

    connect();
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
      stop?.();
    };
  }, [client, dictation]);

  const value = useMemo<GhostState>(
    () => ({ client, status, connected, logs, lastEvent, dictation }),
    [client, status, connected, logs, lastEvent, dictation],
  );

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useGhost(): GhostState {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error("useGhost must be used inside GhostProvider");
  return ctx;
}
