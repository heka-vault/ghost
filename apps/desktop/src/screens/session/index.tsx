/**
 * Owner: session. The session view, `#/`, which is also Ghost's page: Ghost is conversation
 * zero and every wake lands in it (ADR 0014), so its conversation lives here and not at
 * `#/agents/ghost`, which comes here (its persona, memory and history are this page's ⋯
 * menu). Ghost's earlier sessions, from its stored transcript, sit above the live one.
 *
 * Before the first turn the page has one focal point and no header to compete with it:
 * Ghost's presence, one line at display size saying what to do, and the composer right under
 * it, sitting at the optical center of the panel (AirOps, Gumloop, Unify). The presence only
 * shows state; waking is the composer's labeled voice control (Mic, “Wake Ghost”), because
 * that is where audio stops being local-only and it must never look like decoration. In a
 * session the same control reads “Hang up” (PhoneOff). The sidebar's status card already says
 * what Ghost is doing, so the page doesn't repeat it. Once there is a transcript it takes over
 * the page in a centered reading column under the line's header, and the composer moves to
 * the Page dock with the live presence at its leading edge; a change waiting for the
 * operator's okay sits directly above it, so its Confirm can never scroll away from its
 * summary. A typed turn goes through the same pipeline, tools and gate as speech. “Ghost
 * isn’t running” is the shell's (src/app/Offline.tsx).
 */
import { callsOf, useGhost, youSpeaking } from "@ghost/ui";
import type { AlwaysChoice, QuestionView } from "@ghost/client-ts";
import { ArrowDown, ArrowRight, AudioLines, Brain, Clock, Mic, MicOff, MoreHorizontal, PhoneOff, SlidersHorizontal, Square, TriangleAlert, X } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";

import { TimingOverlay } from "../../app/TimingOverlay";
import { notListening, notListeningSub, typedSession } from "../../app/listening";
import { useListening } from "../../app/ListeningSwitch";
import { Link, navigate } from "../../app/router";
import type { RouteProps } from "../../app/routes";
import { useDesign } from "../../design/context";
import { Button, IconButton, LineGlyph, Menu, Notice, Page, SpeakingWave, PendingChange, VoicePresence, alwaysDone, cx, errorText, lineName, quoted, relativeTime, scrollIntoPanel, useLive, useSetupPromptHere, useToast, type GhostPhase } from "../../ui";
import { Composer, type VoiceControl } from "./Composer";
import { writeParam } from "../conversations/url";
import { type OwnSettle, useDecisions, useGhostHistory, useLastSession, useLines, useObservedSwitches } from "./hooks";
import { useAnnounced, useHeld, useSaying, useSessionActivity, useSessionQuestions } from "./live";
import { Stage, stageState } from "./Stage";
import { activityItems, type ExtraItem, weave, withGaps } from "./timeline";
import { Transcript } from "./Transcript";
import { DeskDictation, boxBase, boxText, useDeskDictation } from "./DeskDictation";
import { WaitingMessages, WorkingNow, waitingShown } from "./Waiting";
import { useToday } from "../../app/today";
import { buildHistory, buildTranscript } from "./transcript";
import { Follow, scrollsUp } from "./follow";
import "./session.css";

/**
 * Overflow below this (the compact bar's height) stays put rather than scrolling. The
 * transcript reserves the same 48px under its newest item (session.css), so it either fits
 * fully above the dock or overflows by enough to scroll; `underFade` is the belt to that
 * brace: nothing may ever read half-erased under the dock.
 */
const MIN_SCROLL_PX = 48;

type Action = "send" | "wake" | "sleep" | "confirm" | "cancel";
const FAILED: Record<Action, string> = {
  send: "Couldn’t send that",
  wake: "Couldn’t wake Ghost",
  sleep: "Couldn’t put Ghost to sleep",
  confirm: "Couldn’t say yes",
  cancel: "Couldn’t say no",
};

export default function SessionScreen(_: RouteProps) {
  const { client, status, turns, heldTurns, pending, activity } = useGhost();
  const toast = useToast();
  // The shell's state: the same words as the sidebar card, and `online` gates every write.
  const { phase, online, loadingModels: loading, setupNeeded, setupLocked = false, setupHref } = useLive();
  const design = useDesign();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<Action | null>(null);
  const [error, setError] = useState<{ action: Action; text: ReactNode } | null>(() => designError(!!design));
  const composer = useRef<HTMLTextAreaElement>(null);
  const end = useRef<HTMLDivElement>(null);
  const dock = useRef<HTMLDivElement>(null);
  const own = useRef<OwnSettle>(null);
  // Whether the record follows its newest turn (`follow.ts`).
  const [follow] = useState(() => new Follow());

  const sessionId = status?.session_id ?? null;
  const inSession = !!sessionId;
  // The paired phone started this session (ADR 0016). The desk shows it and can still end it.
  const onPhone = inSession && status?.session_origin === "phone";
  const line = (inSession && status?.conversation) || "ghost";
  const lines = useLines();
  const names = useMemo(() => new Map(lines.map((l) => [l.slug, l.name])), [lines]);
  const nameOf = (slug: string) => lineName(slug, names.get(slug));
  const lineLabel = nameOf(line);
  const switches = useObservedSwitches(sessionId, inSession ? line : null, turns);
  const decisions = useDecisions(sessionId, pending, turns, own);
  // Home is Ghost's page (conversation zero, where every wake lands): Ghost's earlier sessions,
  // then the live one. #/agents/ghost comes here; Ghost's persona and memory are its ⋯ menu.
  const history = useGhostHistory(sessionId);
  const announced = useAnnounced(sessionId);
  const held = useHeld(sessionId, phase);
  const questions = useSessionQuestions(inSession ? (turns[0]?.at ?? null) : null);
  const apps = status?.apps ?? [];
  // What the sessions on screen did between turns, kept beside the transcript (ADR 0058): a
  // reload or an earlier session still shows its calls, handovers and cuts.
  const sessionIds = useMemo(() => [...new Set([...history.turns.map((t) => t.session_id), ...(sessionId ? [sessionId] : [])])], [history.turns, sessionId]);
  const allActivity = useSessionActivity(sessionIds, activity);
  const items = useMemo(() => {
    const extras: ExtraItem[] = [
      ...activityItems(allActivity, [...history.turns, ...turns], apps),
      ...announced.map((a): ExtraItem => ({ kind: "change", key: `ch-${a.id}`, at: a.at, summary: a.summary, ok: a.ok })),
      ...held.map((h): ExtraItem => ({ kind: "hold", key: `hold-${h.at}`, at: h.at, back: h.back })),
      ...questions.map((q): ExtraItem => ({ kind: "question", key: `q-${q.key}`, at: q.asked_at, question: q })),
    ];
    return withGaps(weave([...buildHistory(history.turns, lines), ...buildTranscript(turns, line, lines, switches, decisions)], extras));
    // apps is a fresh array per status; its contents are what matter.
  }, [history.turns, turns, line, lines, switches, decisions, allActivity, announced, held, questions, apps.join(",")]);
  const speed = lines.find((l) => l.slug === line)?.speed ?? 1;
  const saying = useSaying(turns, phase === "speaking", activity, speed);
  // The operator is mid-turn: the turn opened (ADR 0055), or pieces of it are held until it closes (#73).
  const youTalking = inSession && (youSpeaking(activity) || heldTurns > 0);
  const calls = useMemo(() => callsOf(activity, apps), [activity, apps.join(",")]);
  // The microphone is closed (ADR 0057): every state says so, with the way back in reach.
  const listening = useListening();
  const micOff = notListening(status);
  const micOffText = micOff ? notListeningSub(micOff) : null;
  const typed = typedSession(status);
  const listenAgain = () => void listening.set(true);
  const state = stageState({ online, phase, youTalking, ending: !!status?.ending, onPhone });
  const answer = async (q: QuestionView, choice: string) => {
    await client.answerQuestion(q.key, choice);
  };
  const seenLast = useLastSession(sessionId, inSession ? line : null, turns.length ? turns[turns.length - 1].at : null);
  // What this window saw end, or else the line used most recently (survives a reload).
  const lastSession = useMemo(() => {
    if (seenLast) return seenLast;
    const used = lines.filter((l) => l.lastActive).sort((a, b) => (b.lastActive! > a.lastActive! ? 1 : -1))[0];
    return used ? { slug: used.slug, at: used.lastActive! } : null;
  }, [seenLast, lines]);

  const hasTranscript = turns.length > 0 || history.turns.length > 0;
  // What waits for the operator arrives here as messages (ADR 0079), so the page has a thread
  // to show even before Ghost's first turn.
  const today = useToday();
  const waiting = waitingShown(today.needs, inSession ? pending : null, questions).length;
  const hasThread = hasTranscript || waiting > 0;
  const working = today.working.length > 0;
  const dictation = useDeskDictation(inSession);
  // A dictation into this window (ADR 0077 as amended 2026-12-01) fills the message box: what
  // was there, then the words as they are read, then the text as it was copied. A box still
  // holding the last dictation untouched starts over; the person's own edits are kept.
  const inBox = dictation?.inBox ? dictation : null;
  const boxStart = useRef<string | null>(null);
  const lastDictated = useRef<string | null>(null);
  const boxFinal = useRef(false);
  const boxLive = !!inBox && (inBox.scene === "starting" || inBox.scene === "listening" || inBox.scene === "writing");
  useEffect(() => {
    if (!inBox) {
      boxStart.current = null;
      return;
    }
    if (boxStart.current === null || inBox.scene === "starting") {
      boxStart.current = boxBase(text, lastDictated.current);
      boxFinal.current = false;
      if (boxStart.current !== text) setText(boxStart.current);
      composer.current?.focus({ preventScroll: true });
    }
    // The text as it was copied is the last word: nothing heard earlier replaces it.
    if (inBox.text != null && !boxFinal.current) {
      if (inBox.scene === "writing") boxFinal.current = true;
      const next = boxText(boxStart.current, inBox.text);
      lastDictated.current = next;
      setText(next);
    }
    // The box's own text is read, not followed: only the dictation's changes move it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inBox?.scene, inBox?.text]);
  const [stopping, setStopping] = useState(false);
  const stopDictating = async () => {
    setStopping(true);
    try {
      await client.stopDictation();
    } catch (e) {
      toast({ title: "Couldn’t stop the dictation", description: errorText(e), tone: "danger" });
    } finally {
      setStopping(false);
    }
  };
  const [copied, setCopied] = useState(false);
  const copyBox = () => {
    if (!text.trim()) return;
    void navigator.clipboard?.writeText(text).then(
      () => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
      },
      (e) => toast({ title: "Couldn’t copy", description: errorText(e), tone: "danger" }),
    );
  };
  // Before the first turn the start state is the focal point; when Ghost can't answer yet it
  // says so itself and the shell's setup banner steps aside (one signal per place).
  const needsSetup = online && !loading && setupNeeded && !inSession && !hasTranscript;
  useSetupPromptHere(needsSetup);
  const thinking = inSession && online && phase === "thinking";

  // ---------------------------------------------------------------- following the transcript
  // New turns keep the transcript at its end while the operator is there, and during a spoken
  // session by default. Only their own scroll up lets go (`follow.ts`): then a “New reply”
  // pill offers the way back. The browser clamping as
  // content above shrinks and a smooth scroll cut short never do.
  const sentNow = useRef(false);
  const [unseen, setUnseen] = useState(false);
  // Rows, not only turns: a call, a question or a change arriving is something new to see.
  const shownTurns = items.length;
  const seen = useRef({ turns: shownTurns, pending: pending?.id ?? null });

  useEffect(() => {
    const panel = document.getElementById("main");
    if (!panel) return;
    const mine = () => follow.intent(performance.now());
    const onWheel = (e: WheelEvent) => e.deltaY < 0 && mine();
    const onKey = (e: KeyboardEvent) => scrollsUp(e) && !(e.target as HTMLElement | null)?.closest("textarea, input") && mine();
    // A press on the panel itself (its scrollbar) or a touch: whatever scroll follows is theirs.
    const onPointer = (e: PointerEvent) => (e.target === panel || e.pointerType === "touch") && mine();
    const onScroll = () => {
      follow.scrolled({ top: panel.scrollTop, height: panel.scrollHeight, client: panel.clientHeight }, performance.now());
      if (follow.pinned) setUnseen(false);
    };
    panel.addEventListener("wheel", onWheel, { passive: true });
    panel.addEventListener("touchmove", mine, { passive: true });
    panel.addEventListener("pointerdown", onPointer);
    window.addEventListener("keydown", onKey);
    panel.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      panel.removeEventListener("wheel", onWheel);
      panel.removeEventListener("touchmove", mine);
      panel.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("keydown", onKey);
      panel.removeEventListener("scroll", onScroll);
    };
  }, [follow]);

  // A session is followed from its first turn.
  useEffect(() => {
    if (!sessionId) return;
    follow.newSession();
    setUnseen(false);
  }, [sessionId, follow]);

  // A reply growing word by word, a call row opening, the stage's band: the content changes
  // size with no new row. While followed, the end stays in view.
  useEffect(() => {
    const panel = document.getElementById("main");
    const content = end.current?.parentElement;
    if (!panel || !content || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      if (!follow.pinned) return;
      const gap = panel.scrollHeight - panel.scrollTop - panel.clientHeight;
      if (gap > 1 && panel.scrollHeight - panel.clientHeight >= MIN_SCROLL_PX) scrollIntoPanel(end.current, { block: "panel-end", smooth: false });
    });
    ro.observe(content);
    return () => ro.disconnect();
  }, [follow]);

  useEffect(() => {
    const was = seen.current;
    seen.current = { turns: shownTurns, pending: pending?.id ?? null };
    if (!hasThread) {
      follow.newSession();
      setUnseen(false);
      return;
    }
    const asked = !!pending && pending.id !== was.pending;
    const sent = sentNow.current;
    sentNow.current = false;
    if (follow.onNew({ sent, asked }) === "mark") {
      if (shownTurns > was.turns) setUnseen(true);
      return;
    }
    // Not scrollIntoView: in Chrome that moves the Tab starting point to the composer.
    // A few pixels of overflow isn't worth it (any scroll raises the compact bar over the
    // header), unless the newest item has reached the fade above the dock: Ghost's question
    // is the one line the operator must read before pressing Confirm.
    const panel = document.getElementById("main");
    if (panel && panel.scrollHeight - panel.clientHeight < MIN_SCROLL_PX && !underFade(end.current, dock.current)) return;
    scrollIntoPanel(end.current, { block: "panel-end" });
  }, [hasThread, shownTurns, thinking, pending, decisions.length, waiting]);

  const toLatest = () => {
    follow.newSession();
    setUnseen(false);
    scrollIntoPanel(end.current, { block: "panel-end" });
  };

  // ---------------------------------------------------------------- actions
  const run = async <T,>(action: Action, f: () => Promise<T>): Promise<{ ok: true; value: T } | { ok: false }> => {
    setBusy(action);
    setError(null);
    try {
      return { ok: true, value: await f() };
    } catch (e) {
      setError({ action, text: errorText(e) });
      return { ok: false };
    } finally {
      setBusy(null);
    }
  };

  const modelsReady = !!status?.models_ready && !loading;
  // The Hearing test has the mic (ADR 0042): no session opens until it closes.
  const recording = phase === "recording";
  const canWrite = online && busy === null;
  const canType = online && modelsReady && !recording;
  const canWake = canWrite && modelsReady && !recording && !micOff;

  const send = async () => {
    const t = text.trim();
    if (!t || !canType || busy) return;
    setText("");
    sentNow.current = true; // the operator's own words always bring the transcript to its end
    const r = await run("send", () => client.say(t));
    if (!r.ok) setText((now) => now || t); // give the words back if they didn't go
    composer.current?.focus();
  };

  // A control that goes away after it works hands keyboard focus to the composer, so Tab
  // never restarts from <body>. Only for keyboard use: a mouse click shouldn't light the field.
  // Checked after the re-render (the composer may have remounted between the start state and
  // the dock, and the ref follows whichever is mounted now).
  const keepFocus = () => {
    const keyboard = !!document.activeElement?.matches(":focus-visible");
    return () => {
      if (!keyboard) return;
      const lost = () => !document.activeElement || document.activeElement === document.body;
      if (lost()) composer.current?.focus();
      requestAnimationFrame(() => lost() && composer.current?.focus());
    };
  };

  // Confirm calls client.confirm() and nothing else (the click is confirmation evidence); the
  // card unmounts with it, so focus moves on afterwards.
  const settle = async (action: "confirm" | "cancel") => {
    const refocus = keepFocus();
    if (pending) own.current = { id: pending.id, action };
    const r = action === "confirm" ? await run("confirm", () => client.confirm()) : await run("cancel", () => client.cancel());
    if (r.ok) refocus();
    else own.current = null;
  };
  // ADR 0070: the same decision made to stick, from the same card. The click is the operator's own;
  // the daemon takes the rule from the waiting change and then confirms or cancels it as above.
  const settleAlways = async (choice: AlwaysChoice) => {
    if (!pending) return;
    const { id } = pending;
    const offer = pending.always;
    const refocus = keepFocus();
    own.current = { id, action: choice === "allow" ? "confirm" : "cancel" };
    const r = await run(choice === "allow" ? "confirm" : "cancel", () => client.decideAlways(id, choice));
    if (r.ok) {
      toast(alwaysDone(choice, offer));
      refocus();
    } else own.current = null;
  };

  // Wake and sleep: the voice control may remount with the composer (start state <-> dock);
  // focus comes back to the composer either way.
  const wake = async () => {
    const refocus = keepFocus();
    const r = await run("wake", () => client.wake());
    if (r.ok) refocus();
  };
  const sleep = async () => {
    const refocus = keepFocus();
    const r = await run("sleep", () => client.sleep());
    if (r.ok) refocus();
  };

  const presencePhase: GhostPhase = !online ? "offline" : loading ? "starting" : phase;
  // Reconnecting is the field's own fact to state. Models loading is not: the shell's banner and
  // the status card already say it, so the field keeps its normal placeholder and is simply off.
  const placeholder = !online ? "Reconnecting…" : inSession ? `Type to ${lineLabel}…` : "Type to Ghost…";

  const showDock = hasThread || !!pending;
  // The start state owns the page: no header, so nothing outranks its one line. A live
  // session keeps the header (the line, its state, Go to sleep) even before the first turn.
  const startOnly = !hasThread && !inSession && !pending;

  // The one voice control. Hang up (PhoneOff) sits in the composer in a session. Wake is where
  // audio stops being local-only, so in the start state it is a labeled button under the
  // composer (a mic inside a composer reads as dictation everywhere else); only in the dock,
  // where space is tight, is it the Session icon alone, with its label as the tooltip.
  const sleepOff = !online || (busy !== null && busy !== "sleep");
  const wakeOff = !canWake && busy !== "wake";
  const wakeWhy = !online ? "Ghost is reconnecting" : !modelsReady ? "Ghost is still loading its voice models" : recording ? "The Hearing test has the mic" : "Wake Ghost";
  const voice: VoiceControl | undefined = inSession
    ? onPhone
      ? { label: "End the phone session", icon: <PhoneOff />, onClick: sleep, loading: busy === "sleep", disabled: sleepOff }
      : { label: "Hang up", icon: <PhoneOff />, onClick: sleep, loading: busy === "sleep", disabled: sleepOff }
    : showDock
      ? micOff
        ? // Waking would open the mic the operator closed: the control is the way to open it again.
          { label: "Mic off: listen again", icon: <MicOff />, onClick: listenAgain, loading: listening.busy, disabled: !online || listening.busy, tone: "danger" }
        : { label: wakeWhy, icon: <AudioLines />, onClick: wake, loading: busy === "wake", disabled: wakeOff }
      : undefined;
  const wakeButton = micOff ? (
    <Button variant="secondary" leadingIcon={<Mic />} loading={listening.busy} disabled={!online || listening.busy} onClick={listenAgain}>
      Listen again
    </Button>
  ) : (
    <Button variant="ghost" leadingIcon={<Mic />} loading={busy === "wake"} disabled={wakeOff} onClick={wake}>
      Wake Ghost
    </Button>
  );

  const composerEl = (
    <Composer
      ref={composer}
      value={text}
      onChange={setText}
      onSubmit={send}
      disabled={!canType}
      readOnly={boxLive}
      onCopy={copyBox}
      copied={copied}
      sending={busy === "send"}
      placeholder={boxLive ? "Speak, and your words appear here…" : placeholder}
      presence={hasTranscript && !inSession ? presencePhase : undefined}
      label={inSession ? `Message ${lineLabel}` : "Message Ghost"}
      voice={inBox && boxLive ? { label: inBox.scene === "writing" ? "Writing it down" : "Stop dictating", icon: <Square />, onClick: () => void stopDictating(), loading: stopping || inBox.scene === "writing", disabled: !online || inBox.scene !== "listening" } : voice}
    />
  );

  // A failure is a Notice near the composer; while a change waits, it is one plain line under
  // the composer instead, so the page never stacks two tinted cards and Confirm never moves.
  const errorEl =
    error &&
    (pending ? (
      <p className="session-error-line" role="alert">
        <TriangleAlert aria-hidden />
        <span>
          <span className="session-error-line__title">{FAILED[error.action]}.</span> {error.text}
        </span>
        <IconButton size="sm" variant="ghost" label="Dismiss" icon={<X />} onClick={() => setError(null)} className="session-error-line__dismiss" />
      </p>
    ) : (
      <Notice tone="danger" title={FAILED[error.action]} onDismiss={() => setError(null)} className="session-error">
        {error.text}
      </Notice>
    ));

  const start = startCopy({ online, loading, needsSetup, locked: setupLocked, inSession, onPhone, recording, micOff: micOffText, typed });
  // The way back to the last agent used; Ghost's own sessions are this page.
  const showLast = startOnly && online && !loading && !needsSetup && lastSession && lastSession.slug !== "ghost";
  const newest = turns[turns.length - 1] ?? history.turns[history.turns.length - 1];

  // Ghost's own settings, from its page: they open in the agent editor and come back here.
  const openGhost = (tab: "persona" | "memory" | "history") => {
    writeParam("tab", tab, "ghost");
    navigate("/agents/ghost");
  };
  const ghostMenu = line === "ghost" && (
    <Menu
      align="end"
      trigger={<IconButton label="More for Ghost" icon={<MoreHorizontal />} variant="secondary" disabled={!online} />}
      items={[
        { heading: "Settings" },
        { label: "Voice and persona", icon: <SlidersHorizontal />, onSelect: () => openGhost("persona") },
        { label: "Memory", icon: <Brain />, onSelect: () => openGhost("memory") },
        { label: "History", icon: <Clock />, onSelect: () => openGhost("history") },
      ]}
    />
  );

  return (
    <Page
      width="wide"
      bare={startOnly}
      title={inSession ? lineLabel : "Ghost"}
      leading={<LineGlyph slug={line} name={lineLabel} size="lg" />}
      status={onPhone ? "On your phone" : undefined}
      actions={ghostMenu || undefined}
      dock={
        showDock ? (
          <div className="session-dock" ref={dock}>
            {/* Polite: “New reply” is said once when it appears, never on every turn. */}
            <div className="session-jump" aria-live="polite">
              {unseen && hasTranscript && (
                <button type="button" className="session-jump__btn" onClick={toLatest}>
                  {newest?.role === "assistant" ? "New reply" : "Latest"}
                  <ArrowDown aria-hidden />
                </button>
              )}
            </div>
            {pending && (
              <PendingChange
                summary={pending.summary}
                rationale={pending.rationale}
                operation={`${pending.source}.${pending.operation}`}
                target={pending.target}
                expiresAt={pending.expires_at}
                sayable={inSession && !typedSession(status)}
                busy={busy === "confirm" ? "confirm" : busy === "cancel" ? "cancel" : busy !== null}
                disabled={!online}
                onConfirm={() => settle("confirm")}
                onCancel={() => settle("cancel")}
                always={pending.always}
                onAlways={(c) => void settleAlways(c)}
              />
            )}
            {!pending && errorEl}
            {working && <WorkingNow />}
            {dictation && <DeskDictation dictation={dictation} />}
            {inSession && (
              <Stage
                state={state}
                slug={line}
                name={lineLabel}
                calls={calls}
                micOff={micOff && !onPhone ? { text: micOffText ?? "Mic off", onListen: listenAgain, busy: listening.busy } : null}
                typed={typed}
              />
            )}
            {inSession && <TimingOverlay />}
            {/* Out of a session with the mic closed (ADR 0057): the strip says so, with the way back. */}
            {!inSession && micOff && online && (
              <Stage state="listening" slug="ghost" name="Ghost" calls={[]} micOff={{ text: micOffText ?? "Mic off", onListen: listenAgain, busy: listening.busy }} />
            )}
            {composerEl}
            {pending && errorEl}
          </div>
        ) : undefined
      }
    >
      {hasThread ? (
        <>
          <div className="session-record">
            {hasTranscript && <Transcript items={items} nameOf={nameOf} thinkingAs={thinking ? line : null} saying={saying} lines={lines} canReplay={!inSession && online} onAnswer={answer} changes={announced} />}
            <WaitingMessages pending={inSession ? pending : null} questions={questions} />
          </div>
          <div ref={end} />
        </>
      ) : (
        <div className={cx("session-start page-fill", !startOnly && "session-start--live")}>
          <div className="session-start__stack">
            {/* Presence only: it shows Ghost's state and is never a button, so a stray click can't open the mic. */}
            {micOff && !onPhone && !needsSetup && online ? (
              <span className="session-start__mic-off" aria-hidden>
                <MicOff />
              </span>
            ) : presencePhase === "speaking" ? (
              <SpeakingWave size={96} />
            ) : (
              <VoicePresence size={96} phase={presencePhase} label="" />
            )}
            <h2 className="session-start__title t-display">{start.title}</h2>
            {start.text && <p className="session-start__text">{start.text}</p>}
            {needsSetup ? (
              <div className="session-start__actions">
                <Button variant="primary" href={setupHref}>
                  {setupLocked ? "Unlock…" : "Finish setup"}
                </Button>
                {/* Wake drops to secondary: Ghost can listen, but can't answer yet. */}
                {wakeButton}
              </div>
            ) : (
              !showDock && (
                <div className="session-start__composer">
                        {composerEl}
                </div>
              )
            )}
            {/* Below the composer, outside the centering: Wake, the way back, or an error never move the focal point. */}
            {!showDock && !needsSetup && (
              <div className="session-start__below">
                {errorEl}
                {working && <WorkingNow />}
                {dictation && <DeskDictation dictation={dictation} />}
                {startOnly && (
                  <div className="session-start__row">
                    {wakeButton}
                    {showLast && (
                      <Link to={`/agents/${lastSession.slug}`} className="session-start__last">
                        <span>
                          Last session · {nameOf(lastSession.slug)} · <time dateTime={lastSession.at}>{relativeTime(lastSession.at)}</time>
                        </span>
                        <ArrowRight aria-hidden className="session-start__last-icon" />
                      </Link>
                    )}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </Page>
  );
}

/** The start state before the first turn: one presence, one line, one hint. Never promises what can’t happen yet. */
export function startCopy({ online, loading, needsSetup, locked, inSession, onPhone, recording, micOff, typed }: { online: boolean; loading: boolean; needsSetup: boolean; locked: boolean; inSession: boolean; onPhone: boolean; recording: boolean; micOff?: string | null; typed?: boolean }): { title: string; text?: string } {
  if (!online) return { title: "Reconnecting", text: "This picks up again as soon as Ghost is back." };
  // The shell's banner and the status card already say the models are loading; this says
  // the next thing instead of repeating it.
  // The mic is closed (ADR 0057): nothing here may tell the operator to speak.
  if (loading) return micOff ? { title: "Almost ready", text: "Your mic is off. Type below once the models finish." } : { title: "Almost ready", text: `Say ${quoted("Hey Ghost")} once the models finish` };
  // A locked keyring (ADR 0036): the password is there, Ghost just can't read it yet.
  if (needsSetup && locked) return { title: "Unlock your keyring", text: "Ghost can’t read its passwords, the model’s included, until it’s unlocked." };
  if (needsSetup) return { title: "Finish setup to talk to Ghost", text: "Ghost needs a model before it can answer: choose your subscription and sign in." };
  // The header already says “Listening”; this says what to do with it.
  if (onPhone) return { title: "On your phone", text: "Ghost hears you through your phone. You can end the session here." };
  if (inSession && micOff) return { title: "Your mic is off", text: "Type below. Ghost can’t hear you until you turn listening on." };
  // A typed session (2026-11-13): the mic stays closed, and Ghost still hears its name.
  if (inSession && typed) return { title: "Typing with Ghost", text: `Your mic stays closed. Say ${quoted("Hey Ghost")} to talk instead.` };
  if (inSession) return { title: "Go ahead", text: "Ask what’s waiting on you." };
  if (micOff) return { title: "Ghost isn’t listening", text: `${micOff}. Type below, or turn listening on to talk.` };
  // The Hearing test holds the mic (ADR 0042); closing it gives the mic back.
  if (recording) return { title: "The Hearing test has the mic", text: "Ghost isn’t listening for its name until you close it." };
  // The field under it reads the same in every state; this line carries “or type”.
  return { title: `Say ${quoted("Hey Ghost")}`, text: "or type below" };
}

/**
 * True when the transcript's newest item has reached the fade above the dock (the dock's
 * parent is the sticky host whose top padding is the fade), so it would read half-erased.
 */
function underFade(end: HTMLElement | null, dock: HTMLElement | null): boolean {
  const host = dock?.parentElement;
  const last = end?.previousElementSibling?.lastElementChild;
  if (!host || !last) return false;
  return last.getBoundingClientRect().bottom > host.getBoundingClientRect().top;
}

/**
 * Mock only: `&error=1` opens the screen with a failed action showing, so the error state
 * can be designed and screenshotted. Never active against the real daemon.
 */
function designError(mock: boolean): { action: Action; text: ReactNode } | null {
  if (!mock || !new URLSearchParams(window.location.search).has("error")) return null;
  return {
    action: "send",
    text: (
      <>
        Ghost answered with an error (HTTP 500). Try again; if it keeps happening, <span className="t-mono session-nowrap">journalctl --user -u ghostd</span> shows why.
      </>
    ),
  };
}
