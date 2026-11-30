/**
 * Owner: settings. The settings pages this screen draws (#/settings/<page>), one screen so
 * that moving between them keeps one draft and one save bar. Five pages for everyone since
 * 2026-11-14 (ADR 0073), and Developer once About's version was clicked seven times:
 *   general    Finish setup while it is unfinished, Set up Ghost, floating, start at login,
 *              how Ghost reaches you (General.tsx), connections (your phone, Apps), error
 *              reports, Remove Ghost from this computer
 *   model      where Ghost sends a session to think
 *   sound      Ghost's voice, wake and your yes; microphone and speakers; voice models
 *   about      the version (seven clicks for Developer), updates, the site and Privacy,
 *              the diagnostic report, licences (AboutPage.tsx)
 *   developer  debug mode, tests, experimental switches, the advanced pages (Developer.tsx)
 * and under them, each at its own address and in no nav:
 *   phone      (General's) the one phone Ghost pairs with; /settings/phone/pair opens Pair
 *   passwords  (Developer's, /settings/developer/passwords) Ghost's vault (ADR 0036)
 *   tools      (Developer's, /settings/developer/tools) the outside tools (ADR 0048)
 *   live       (Developer's, /settings/developer/live) the live microphone meter (ADR 0073 as amended)
 * Permissions, Skills, the Audit log and the notification routes are their owners' screens;
 * the shell's settings nav (app/SettingsFrame.tsx) marks a page here with unsaved changes, a
 * field to fix or a restart owed, a sub-page's on its parent.
 *
 * Edits collect into one draft across the pages; a save bar in the Page dock appears once
 * something changed (Klaviyo), and says afterwards what applied now and what waits for a
 * restart. Ghost's voice is in the same draft, though it is saved to Ghost's agent. Edits
 * survive leaving Settings (sessionStorage). Discard is one click and reversible from its toast.
 * A password is not in the draft: it saves on its own row, and one Ghost reads joins the
 * restart pill.
 *
 * Focus never falls to <body>: closing a secret returns to its Replace… button, Save or Discard
 * return to the field you were in (or to the restart pill's Copy button), and echo Install or
 * Remove hand over to whatever replaced them once the device list has reloaded.
 *
 * The ?section= landing and keyboard focus clear the whole sticky stack above the content (any
 * shell banner plus the compact page bar), measured live into --set-sticky-offset, so nothing
 * lands under a Starting or Reconnecting banner.
 *
 * States by URL (mock): any scenario, plus `?section=<id>` to land on a section (on its own
 * page), and in mock mode only `?settings=dirty|invalid|error|restart|loading|loaderror|nodevices|echoidle|pairing` to
 * hold a state for review (`pairing` opens the Pair a phone dialog on Phone; the phone's own
 * states are `?phone=off|unpaired|paired|pairs|expires`, see Phone.tsx).
 */
import type { DevicesView, ModelConnectionView, ModelsView, SettingsResult, SettingsView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { AudioWaveform, ChevronLeft, MoreHorizontal, ShieldCheck, Trash2 } from "lucide-react";
import {
  type FocusEvent,
  type FormEvent,
  lazy,
  type ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { Link, hrefFor, navigate } from "../../app/router";
import { ListeningButton } from "../../app/ListeningSwitch";
import { FloatingRoomSettings } from "../../app/FloatingSettings";
import { listeningSentence, notListening } from "../../app/listening";
import { AboutPage } from "./AboutPage";
import { DeveloperPage } from "./Developer";
import { DeveloperLivePage } from "./DeveloperLive";
import { ErrorReportsSection } from "./ErrorReports";
import { ConnectionsSection, FinishSetupRow, GhostdCommandRow, ReachSection, StartAtLogin } from "./General";
import { RemoveGhostSection } from "./RemoveGhost";
import { SpeechModelsRow } from "../onboarding/speech";
import { DEVELOPER_PAGE, DEVELOPER_SCREEN_PAGES, type RouteProps, SETTINGS_PAGES, SETTINGS_SCREEN_PAGES, SETTINGS_SUBPAGES, settingsPath } from "../../app/routes";
import { type SettingsMark, type SettingsMarks, setSettingsMarks } from "../../app/settingsMarks";
import { useDesign } from "../../design/context";
import {
  Badge,
  Button,
  Card,
  Checkbox,
  Disclosure,
  Field,
  IconButton,
  Input,
  ListRow,
  Menu,
  Notice,
  Page,
  Progress,
  Section,
  SegmentedControl,
  Select,
  Skeleton,
  Slider,
  Table,
  errorText,
  useConfirm,
  useFieldControl,
  useLive,
  useToast,
} from "../../ui";
import {
  type Draft,
  GHOST_VOICE,
  JEV_NEEDS_KEY,
  JEV_OPTIONS,
  KEY_SECTION,
  type PageId,
  SECRET_ORDER,
  SECTION_PAGE,
  SECTION_TITLE,
  type SectionId,
  VALUE_KEYS,
  changedKeys,
  echoReady,
  fuzzyWords,
  isAppSecret,
  isSectionId,
  isSet,
  jevNow,
  joinList,
  listWords,
  lowerFirst,
  micDiffers,
  micInUse,
  micOptions,
  MIC_CASE_LABEL,
  installerNotNeeded,
  wakeMicOptions,
  modelReady,
  parseFuzzy,
  micDismissedFor,
  readDraft,
  DEFAULT_FUZZY,
  storeMicDismissed,
  tildePath,
  sectionDomId,
  splitList,
  storeDraft,
  truthy,
  validate,
  valueChanged,
} from "./model";
import { GhostVoice } from "./GhostVoice";
import { DictationSection } from "./Dictation";
import { RealtimeVoiceSection } from "./RealtimeVoice";
import { MODEL_FORM_ID, ModelPageSection } from "./ModelSection";
import { ModelPage } from "./ModelPage";
import { type BarState, CommandCopy, Row, SaveBar, SetupSection, type SetupStep, secretActionId } from "./parts";
import { PasswordsSection } from "./Passwords";
import { OutsideToolsSection } from "./OutsideTools";
import { PhoneSection } from "./Phone";
import { WakePhrasesField, wakeHelp } from "./WakePhrases";
import { WakeTakesRow } from "./WakeTakesRow";
import { WavePicker } from "./WavePicker";
import { deviceWords, ECHO_MIC_WORDS, plainDeviceText } from "./plain";
import { inputName as inputDeviceName } from "../onboarding/state";
import "./settings.css";

// Charter sections with no API yet. Compiled only in development; rendered only under the mock layer.
const Prototype = import.meta.env.DEV ? lazy(() => import("./prototype")) : null;

const FORCED = new Set(["dirty", "invalid", "error", "restart", "loading", "loaderror", "nodevices", "echoidle", "pairing"]);

const FUZZY = "GHOST_WAKE_FUZZY";
/** Every section on a page, for its mark in the settings nav. */
const sectionsOf = (page: string) => (Object.keys(SECTION_PAGE) as SectionId[]).filter((id) => SECTION_PAGE[id] === page);
const fieldId = (k: string) => `set-f-${k}`;

/** Focus an element without scrolling; for a control that can't take focus itself, its checked radio or first control. */
function focusInto(el: HTMLElement | null) {
  if (!el) return false;
  const focusable = el.matches("input, select, textarea, button, [tabindex]:not([tabindex='-1'])")
    ? el
    : (el.querySelector<HTMLElement>("[role=radio][aria-checked=true]") ?? el.querySelector<HTMLElement>("input, select, textarea, button"));
  focusable?.focus({ preventScroll: true });
  return !!focusable && document.activeElement === focusable;
}

const ECHO_IDS = { offer: "set-echo-offer", install: "set-echo-install", reinstall: "set-echo-reinstall", more: "set-echo-more", msg: "set-echo-msg" };

/**
 * How far from the top of the page panel (#main) content is hidden: the shell's banners plus
 * the compact page bar under them, from the shell's own `--page-sticky-top`.
 */
function stickyBottom(): number {
  const main = document.getElementById("main");
  const style = getComputedStyle(main ?? document.documentElement);
  const v = parseFloat(style.getPropertyValue("--page-sticky-top"));
  return Number.isFinite(v) ? v : parseFloat(style.getPropertyValue("--page-bar-height")) || 48;
}
/** Breathing room between the sticky stack and a section title that was scrolled to (24px). */
const LAND_GAP = 24;

export default function SettingsScreen({ params: route }: RouteProps) {
  // A sub-page of Developer is drawn here under its own id (passwords, tools, live).
  // So is General's Remove Ghost from this computer (/settings/general/remove).
  const sub =
    route.page === "developer" && route.section && DEVELOPER_SCREEN_PAGES.includes(route.section)
      ? route.section
      : route.page === "general" && route.section === "remove"
        ? "remove"
        : null;
  const page = (sub ?? route.page) as PageId;
  const { client, status, conversationsVersion } = useGhost();
  const { online, connection } = useLive();
  const design = useDesign();
  const toast = useToast();
  const { confirm, dialog } = useConfirm();

  const params = useMemo(() => new URLSearchParams(window.location.search), []);
  const forcedParam = (params.get("settings") ?? "").toLowerCase();
  const forced = design && FORCED.has(forcedParam) ? forcedParam : null;

  const [s, setS] = useState<SettingsView | null>(null);
  const [devices, setDevices] = useState<DevicesView | null>(null);
  const [devicesError, setDevicesError] = useState<string | null>(null);
  const [models, setModels] = useState<ModelsView | null>(null);
  // The model connection as Ghost resolves it (ADR 0037): provider, readiness, the providers offered.
  const [conn, setConn] = useState<ModelConnectionView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>({ values: {}, secrets: {} });
  const [restored, setRestored] = useState(false);
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [restartKeys, setRestartKeys] = useState<string[]>([]);
  const [lastApplied, setLastApplied] = useState<string[]>([]);
  // Keys that just went live, marked on their rows for a few seconds after a save.
  const [liveMarks, setLiveMarks] = useState<string[]>([]);
  const [restartDismissed, setRestartDismissed] = useState(false);
  const [echoBusy, setEchoBusy] = useState<"install" | "remove" | null>(null);
  const [echoMsg, setEchoMsg] = useState<{ tone: "ok" | "danger"; title: string; text: string; offer?: "ghost.mic" | "default" } | null>(null);
  // Ghost's voice: kept on Ghost's agent; the draft is null until Ghost has said which it is.
  const [ghost, setGhost] = useState<{ voice: string; speed: number } | null>(null);
  const [voiceDraft, setVoiceDraft] = useState<string | null>(null);
  const ghostVoiceRef = useRef<string | null>(null);
  const sRef = useRef<SettingsView | null>(null);
  sRef.current = s;
  const layoutRef = useRef<HTMLDivElement>(null);
  const copyRef = useRef<HTMLButtonElement>(null);
  const lastFocus = useRef<HTMLElement | null>(null);
  const pendingFocus = useRef<(() => void) | null>(null);
  // Forced error states keep failing until the operator presses Try again (StrictMode runs loads twice).
  const forcedRetried = useRef({ settings: false, devices: false });

  const [entryErrors, setEntryErrors] = useState<Record<string, string | null>>({});
  const voiceDirty = !!ghost && voiceDraft !== null && voiceDraft !== ghost.voice;
  const dirtyKeys = useMemo(() => [...changedKeys(draft, s), ...(voiceDirty ? [GHOST_VOICE] : [])], [draft, s, voiceDirty]);
  const dirty = dirtyKeys.length > 0;
  const errors = useMemo(() => validate(draft, s), [draft, s]);
  // A chips entry that couldn't be added (typed, not yet a chip) blocks Save like any other error.
  const invalidKeys = VALUE_KEYS.filter((k) => (errors[k] && dirtyKeys.includes(k)) || !!entryErrors[k]);

  /* ---------------------------------------------------------------- loading */
  /** Devices and models. `after` runs in the same tick as the state updates, so both land in one render. */
  const loadAux = useCallback(async (after?: () => void) => {
    const failDevices = forced === "nodevices" && !forcedRetried.current.devices;
    const [dv, mv] = await Promise.all([
      (failDevices ? Promise.reject(new Error("PortAudio couldn’t open the sound server (pipewire).")) : client.devices()).then(
        (d) => {
          setDevicesError(null);
          return d;
        },
        (e) => {
          setDevicesError(errorText(e));
          return null;
        },
      ),
      client.models().catch(() => null),
      client.modelConnection().then(setConn, () => null),
    ]);
    // echoidle: installed but not running yet, the state Reinstall repairs.
    if (dv) setDevices(forced === "echoidle" ? { ...dv, echo_cancel_active: false, echo_cancel_source_present: true } : dv);
    if (mv) setModels(mv);
    after?.();
  }, [client, forced]);

  const loadAll = useCallback(async () => {
    try {
      if (forced === "loaderror" && !forcedRetried.current.settings) {
        throw new Error("Ghost didn’t answer GET /settings in time.");
      }
      const sv = await client.settings();
      setLoadError(null);
      // A reload while editing keeps the operator's edits on top of what the daemon says.
      // The first load brings back edits left behind when the operator went to another page.
      const first = !sRef.current;
      const kept = first && !forced ? readDraft() : null;
      setDraft((d) => {
        const prev = sRef.current;
        const values: Record<string, string> = { ...sv.values };
        if (prev) for (const k of VALUE_KEYS) if (valueChanged(k, prev.values[k], d.values[k])) values[k] = d.values[k] ?? "";
        if (kept) for (const [k, val] of Object.entries(kept)) if (valueChanged(k, sv.values[k], val)) values[k] = val;
        return { values, secrets: d.secrets };
      });
      if (kept && Object.entries(kept).some(([k, val]) => valueChanged(k, sv.values[k], val))) setRestored(true);
      setS(sv);
    } catch (e) {
      setLoadError(errorText(e));
    }
    await loadAux();
  }, [client, loadAux, forced]);

  useEffect(() => {
    if (forced === "loading") return;
    void loadAll();
  }, [loadAll, forced]);
  // Model readiness changes the models card and often the device list.
  useEffect(() => {
    if (s) void loadAux();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status?.models_ready]);

  // Ghost's voice, again whenever an agent changes (its own page may have changed it). A draft
  // the operator hasn't touched follows the new voice.
  useEffect(() => {
    let live = true;
    client
      .conversation("ghost")
      .then((d) => {
        if (!live) return;
        const was = ghostVoiceRef.current;
        ghostVoiceRef.current = d.voice;
        setGhost({ voice: d.voice, speed: d.speed });
        setVoiceDraft((v) => (v === null || v === was ? d.voice : v));
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [client, conversationsVersion]);

  // Ghost came back after being away (a restart): whatever waited for it has applied.
  const prevConnection = useRef(connection);
  useEffect(() => {
    const was = prevConnection.current;
    prevConnection.current = connection;
    if (connection === "online" && was !== "online" && was !== "connecting") {
      setRestartKeys([]);
      void loadAll();
    }
  }, [connection, loadAll]);

  // Keep non-secret edits for this window, so leaving the page doesn't lose them. Never secrets.
  useEffect(() => {
    if (!s || forced) return;
    const changed: Record<string, string> = {};
    for (const k of VALUE_KEYS) if (valueChanged(k, s.values[k], draft.values[k])) changed[k] = draft.values[k] ?? "";
    storeDraft(Object.keys(changed).length ? changed : null);
  }, [draft.values, s, forced]);
  useEffect(() => {
    if (!dirty) setRestored(false);
  }, [dirty]);

  // Focus moves that must wait for the render that mounts their target. A layout effect, so a
  // move that replaces a removed element happens before the browser paints that render.
  useLayoutEffect(() => {
    const f = pendingFocus.current;
    if (!f) return;
    pendingFocus.current = null;
    f();
  });

  useEffect(() => {
    if (!liveMarks.length) return;
    const t = window.setTimeout(() => setLiveMarks([]), 8000);
    return () => window.clearTimeout(t);
  }, [liveMarks]);

  /* ------------------------------------------------------- design-only states */
  const forcedApplied = useRef(false);
  useEffect(() => {
    if (!forced || !s || forcedApplied.current) return;
    forcedApplied.current = true;
    const v = { ...s.values };
    if (forced === "dirty" || forced === "error") {
      setDraft({
        values: { ...v, GHOST_WAKE_PHRASES: joinList([...splitList(v.GHOST_WAKE_PHRASES), "ghost wake up"]), GHOST_LLM_MODEL: "claude-opus-5-5" },
        secrets: {},
      });
      if (forced === "error") setSaveError("Ghost couldn’t write ~/.config/ghost/settings.env: permission denied. Check who owns the file, then save again.");
    } else if (forced === "invalid") {
      setDraft({ values: { ...v, GHOST_LLM_PROVIDER: "custom", GHOST_LLM_BASE_URL: "api.example.com" }, secrets: {} });
    } else if (forced === "restart") {
      setRestartKeys(["GHOST_INPUT_DEVICE", "OPENROUTER_API_KEY"]);
      setLastApplied(["GHOST_WAKE_PHRASES"]);
      setLiveMarks(["GHOST_WAKE_PHRASES"]);
    }
  }, [forced, s]);

  /* ------------------------------------------------------------- navigation */
  /** Scroll a section of this page under the sticky stack, and put focus on its title. */
  const scrollToSection = useCallback((id: SectionId, opts: { smooth?: boolean; focus?: boolean } = {}) => {
    const el = document.getElementById(sectionDomId(id));
    const main = document.getElementById("main");
    if (!el || !main) return;
    const top = el.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - stickyBottom() - LAND_GAP;
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    main.scrollTo({ top: Math.max(0, top), behavior: opts.smooth !== false && !reduce ? "smooth" : "auto" });
    if (opts.focus !== false) {
      const h = document.getElementById(`${sectionDomId(id)}-title`);
      if (h) {
        h.tabIndex = -1;
        h.focus({ preventScroll: true });
      }
    }
  }, []);

  // A section on another page: go to the page, then land once it has rendered (after the
  // shell's own scroll to the top of a new route).
  const landNext = useRef<{ id: SectionId; focus: boolean; then?: () => void } | null>(null);
  const go = useCallback(
    (id: SectionId, opts: { smooth?: boolean; focus?: boolean; then?: () => void } = {}) => {
      const target = SECTION_PAGE[id];
      if (target !== page) {
        landNext.current = { id, focus: opts.focus !== false, then: opts.then };
        navigate(settingsPath(target));
        return;
      }
      scrollToSection(id, opts);
      opts.then?.();
    },
    [page, scrollToSection],
  );
  useEffect(() => {
    const l = landNext.current;
    if (!l || SECTION_PAGE[l.id] !== page || !s) return;
    landNext.current = null;
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        scrollToSection(l.id, { smooth: false, focus: l.focus });
        l.then?.();
      }),
    );
  }, [page, s, scrollToSection]);

  const focusKey = useCallback(
    (key: string) => {
      const section = KEY_SECTION[key] ?? (SECRET_ORDER.includes(key) || isAppSecret(key) ? "secrets" : null);
      const field = () => requestAnimationFrame(() => focusInto(document.getElementById(fieldId(key)) ?? document.getElementById(secretActionId(key))));
      if (section) go(section, { focus: false, then: field });
      else field();
    },
    [go],
  );

  /** Passwords, then the TypeSafe key: where "Add one under Passwords" leads. */
  const goToJevKey = useCallback(() => {
    go("secrets", {
      focus: false,
      then: () => requestAnimationFrame(() => focusInto(document.getElementById(secretActionId(isSet(sRef.current, "TYPESAFE_API_KEY") ? "OPENROUTER_API_KEY" : "TYPESAFE_API_KEY")))),
    });
  }, [go]);

  // ?section=voice lands on that section's page, then on the section once the page has its
  // data, and keeps landing while the column is still changing size (the device list, a late
  // Notice, the lazy prototypes), until the operator scrolls or presses a key themselves, or
  // two seconds pass. The watch survives re-runs of the effect (StrictMode, a reload) until
  // one of those ends it. An old link to the Apps or Skills section lands on that page.
  // `?settings=pairing` opens on Phone. Each happens once: the query stays, the operator moves on.
  // ?section=voice, or /settings/sound/audio (a waiting note's place)
  const target = params.get("section") ?? (sub ? null : route.section) ?? null;
  const sentOnce = useRef(false);
  useEffect(() => {
    if (sentOnce.current) return;
    sentOnce.current = true;
    const to = forced === "pairing" ? "phone" : isSectionId(target) ? SECTION_PAGE[target] : null;
    if (to && to !== page) navigate(settingsPath(to), { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const landed = useRef(false);
  const landingUntil = useRef(0);
  useEffect(() => {
    const main = document.getElementById("main");
    const layout = layoutRef.current;
    // Wait for the devices request to settle either way: the setup list and the audio card depend on it.
    if (!s || (!devices && !devicesError) || !isSectionId(target) || SECTION_PAGE[target] !== page || !main || !layout) return;
    const land = () => scrollToSection(target, { smooth: false, focus: false });
    if (!landed.current) {
      landed.current = true;
      landingUntil.current = Date.now() + 2000;
      requestAnimationFrame(land);
    }
    if (Date.now() >= landingUntil.current) return;
    const ro = new ResizeObserver(() => {
      if (Date.now() < landingUntil.current) land();
    });
    ro.observe(layout);
    const stop = () => {
      landingUntil.current = 0;
      ro.disconnect();
    };
    const events = ["wheel", "touchstart", "keydown", "pointerdown"];
    for (const ev of events) main.addEventListener(ev, stop, { passive: true });
    const timer = window.setTimeout(stop, Math.max(0, landingUntil.current - Date.now()));
    return () => {
      clearTimeout(timer);
      ro.disconnect();
      for (const ev of events) main.removeEventListener(ev, stop);
    };
  }, [s, devices, devicesError, target, page, scrollToSection]);

  /* ------------------------------------------------------------------ focus */
  // The last field the operator was in, so Save and Discard can put them back there.
  const onFocusIn = (e: FocusEvent<HTMLDivElement>) => {
    const t = e.target as HTMLElement;
    if (t.id) lastFocus.current = t;
  };
  /** Where focus should go back to after the bar's action: the field in use, else the last one. */
  const returnTarget = (): HTMLElement | null => {
    const a = document.activeElement as HTMLElement | null;
    if (a && layoutRef.current?.contains(a)) return a;
    return lastFocus.current ?? (dirtyKeys[0] ? document.getElementById(fieldId(dirtyKeys[0])) ?? document.getElementById(secretActionId(dirtyKeys[0])) : null);
  };
  /** Back to `el`; a secret's field that has closed hands over to its Replace… button. */
  const focusBack = (el: HTMLElement | null) => {
    if (!el) return;
    requestAnimationFrame(() => {
      if (el.isConnected && focusInto(el)) return;
      const m = /^set-secret-(.+)$/.exec(el.id);
      if (m) document.getElementById(secretActionId(m[1]))?.focus({ preventScroll: true });
      else if (el.id) focusInto(document.getElementById(el.id));
    });
  };

  /* ------------------------------------------------------------------ edits */
  const setValue = (k: string, v: string) => {
    setSaveError(null);
    setDraft((d) => ({ ...d, values: { ...d.values, [k]: v } }));
  };
  const setValues = (patch: Record<string, string>) => {
    setSaveError(null);
    setDraft((d) => ({ ...d, values: { ...d.values, ...patch } }));
  };
  const discard = () => {
    if (!s) return;
    const back = returnTarget();
    const before = draft.values;
    const valueKeys = dirtyKeys.filter((k) => !(k in draft.secrets) && k !== GHOST_VOICE);
    const typed = dirtyKeys.filter((k) => k in draft.secrets).length;
    const voiceBefore = voiceDirty ? voiceDraft : null;
    setDraft({ values: { ...s.values }, secrets: {} });
    if (ghost) setVoiceDraft(ghost.voice);
    setEntryErrors({});
    setSaveError(null);
    storeDraft(null);
    pendingFocus.current = () => focusBack(back);
    const n = dirtyKeys.length;
    toast({
      title: `Discarded ${n} change${n === 1 ? "" : "s"}`,
      description: typed ? `A typed password isn’t kept; the other${valueKeys.length === 1 ? "" : "s"} can come back.` : undefined,
      action:
        valueKeys.length || voiceBefore
          ? {
              label: "Undo",
              onClick: () => {
                setDraft((d) => ({ ...d, values: { ...d.values, ...Object.fromEntries(valueKeys.map((k) => [k, before[k] ?? ""])) } }));
                if (voiceBefore) setVoiceDraft(voiceBefore);
                if (valueKeys.length) pendingFocus.current = () => requestAnimationFrame(() => focusInto(document.getElementById(fieldId(valueKeys[0]))));
              },
            }
          : undefined,
    });
  };

  /* ------------------------------------------------------------------- save */
  const save = useCallback(async () => {
    if (!s || busy || !online) return;
    if (invalidKeys.length) return focusKey(invalidKeys[0]);
    const changedValues: Record<string, string | null> = {};
    for (const k of VALUE_KEYS) {
      const v = (draft.values[k] ?? "").trim();
      if (valueChanged(k, s.values[k], draft.values[k])) changedValues[k] = v === "" ? null : v;
    }
    const changedSecrets: Record<string, string | null> = {};
    for (const [k, v] of Object.entries(draft.secrets)) if (v) changedSecrets[k] = v;
    const settingsChanged = Object.keys(changedValues).length > 0 || Object.keys(changedSecrets).length > 0;
    if (!settingsChanged && !voiceDirty) return;
    const keys = [...Object.keys(changedValues), ...Object.keys(changedSecrets)];
    const fromBar = !!(document.activeElement as HTMLElement | null)?.closest(".g-savebar");
    const back = returnTarget();
    setBusy(true);
    setSaveError(null);
    try {
      // Ghost's voice first: it goes to Ghost's agent, and a failure there leaves everything unsaved.
      if (voiceDirty && voiceDraft) {
        const d = await client.updateConversation("ghost", { voice: voiceDraft });
        ghostVoiceRef.current = d.voice;
        setGhost({ voice: d.voice, speed: d.speed });
        setVoiceDraft(d.voice);
      }
      const r = settingsChanged
        ? await client.updateSettings({
            values: Object.keys(changedValues).length ? changedValues : null,
            secrets: Object.keys(changedSecrets).length ? changedSecrets : null,
          })
        : null;
      if (r) {
        void client.modelConnection().then(setConn, () => null);
        setS(r.settings);
        setDraft({ values: { ...r.settings.values }, secrets: {} });
        storeDraft(null);
      }
      // Ghost speaks in a new voice from its next line.
      const applied = [...(voiceDirty ? [GHOST_VOICE] : []), ...(r?.applied ?? [])];
      const waiting = keys.filter((k) => !applied.includes(k));
      setLastApplied(applied);
      setLiveMarks(applied);
      if (r?.restart_required) {
        setRestartKeys((prev) => Array.from(new Set([...prev, ...waiting])));
        setRestartDismissed(false);
      } else {
        toast({
          title: "Saved",
          description: applied.length ? `Live now: ${lowerFirst(listWords(applied))}.` : "Ghost uses the new settings now.",
          tone: "ok",
        });
      }
      // From the bar, the restart bar's Copy is the next thing to do; from a field, stay there.
      pendingFocus.current = r?.restart_required && fromBar ? () => requestAnimationFrame(() => copyRef.current?.focus({ preventScroll: true })) : () => focusBack(back);
    } catch (e) {
      setSaveError(errorText(e));
    } finally {
      setBusy(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s, busy, online, invalidKeys.join(), focusKey, draft, client, toast, voiceDirty, voiceDraft]);

  // Enter in any field saves, the same as Save.
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void save();
  };

  // Ctrl+S saves while there is something to save.
  useEffect(() => {
    if (!dirty) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dirty, save]);

  /* --------------------------------------------------------- leaving the page */
  // Non-secret edits survive leaving (sessionStorage); a typed secret can't, so leaving by a
  // link (the sidebar, a status chip) asks first, and closing the window warns. Until the router
  // offers a before-leave hook this catches link clicks; Back and typed hashes aren't covered.
  const typedSecrets = Object.entries(draft.secrets).filter(([, val]) => !!val).map(([k]) => k);
  const typedKey = typedSecrets.join();
  useEffect(() => {
    if (!typedKey) return;
    const names = typedKey.split(",");
    const onClick = (e: MouseEvent) => {
      if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = (e.target as Element | null)?.closest?.("a[href^='#/']");
      const to = a?.getAttribute("href")?.slice(1);
      // The other pages this screen draws keep the draft, a typed secret included.
      const stays = [...SETTINGS_SCREEN_PAGES, ...DEVELOPER_SCREEN_PAGES].some((p) => to === settingsPath(p)) || to === "/settings";
      if (!a || !to || stays || layoutRef.current?.contains(a)) return;
      e.preventDefault();
      e.stopPropagation();
      const what = names.length === 1 ? `the ${lowerFirst(listWords(names))}` : `${names.length} passwords`;
      void confirm({
        title: `Leave without saving ${what}?`,
        description: "Ghost never keeps a password you haven’t saved, so you’d paste it again. Your other changes stay here until you come back.",
        confirmLabel: "Leave without saving",
        cancelLabel: "Stay",
        tone: "danger",
      }).then((ok) => {
        if (ok) navigate(to);
      });
    };
    const onUnload = (e: BeforeUnloadEvent) => e.preventDefault();
    document.addEventListener("click", onClick, true);
    window.addEventListener("beforeunload", onUnload);
    return () => {
      document.removeEventListener("click", onClick, true);
      window.removeEventListener("beforeunload", onUnload);
    };
  }, [typedKey, confirm]);

  /* ------------------------------------------------------- microphone repair (ADR 0064) */
  const [repairBusy, setRepairBusy] = useState(false);
  const repairMic = async () => {
    setRepairBusy(true);
    try {
      const r = await client.repairMicrophone();
      toast({ title: "Microphone repaired", description: r.message, tone: "ok" });
    } catch (e) {
      toast({ title: "Couldn’t repair the microphone", description: errorText(e), tone: "danger" });
    } finally {
      setRepairBusy(false);
      void loadAux();
    }
  };

  /* ------------------------------------------------------- echo cancellation */
  const echo = async (uninstall: boolean) => {
    if (
      uninstall &&
      !(await confirm({
        title: "Remove echo cancellation?",
        description: "Without it, Ghost can hear its own voice through your speakers and answer itself. You can install it again any time.",
        confirmLabel: "Remove echo cancellation",
        tone: "danger",
      }))
    )
      return;
    setEchoBusy(uninstall ? "remove" : "install");
    setEchoMsg(null);
    let msg: NonNullable<typeof echoMsg>;
    try {
      // Ghost itself reopens the microphone once it is installed or removed (ADR 0066).
      const r = await client.setupEchoCancel(uninstall);
      msg = r.ok && !uninstall && installerNotNeeded(r.detail)
        ? { tone: "ok", title: "Echo cancellation isn’t needed here", text: "Your microphone cancels Ghost’s voice on its own chip, and Ghost plays through it, so Ghost listens to it directly. Nothing was installed." }
        : r.ok
        ? uninstall
          ? { tone: "ok", title: "Echo cancellation removed", text: "Ghost listens to the microphone directly now.", offer: "default" }
          : { tone: "ok", title: "Echo cancellation installed", text: "Ghost listens to your microphone without its own voice now, unless Microphone below names another device.", offer: "ghost.mic" }
        : { tone: "danger", title: uninstall ? "Couldn’t remove echo cancellation" : "Couldn’t install echo cancellation", text: r.detail ?? "Ghost didn’t say why. Run journalctl --user -u ghostd to see the log." };
    } catch (e) {
      msg = { tone: "danger", title: "Couldn’t reach Ghost", text: errorText(e) };
    }
    // The row stays "Removing…" / "Installing…" until the device list has reloaded; then the
    // row, the result and the focus move all land in one render, so the page never contradicts itself.
    const settle = () => {
      pendingFocus.current = focusAfterEcho;
      setEchoMsg(msg);
      setEchoBusy(null);
    };
    try {
      await loadAux(settle);
    } catch {
      settle();
    }
  };

  /**
   * After Install or Remove the button that started it is usually gone. If focus went with it,
   * hand it to the result's next step (Use ghost.mic), else the row's new button, else the
   * result's Dismiss. Focus the operator moved elsewhere in the meantime is left alone.
   */
  const focusAfterEcho = () => {
    // Still somewhere real: the same button after a failed attempt, or wherever the operator went.
    const a = document.activeElement as HTMLElement | null;
    if (a && a !== document.body && a.isConnected) return;
    for (const id of [ECHO_IDS.offer, ECHO_IDS.install, ECHO_IDS.reinstall, ECHO_IDS.more]) {
      const el = document.getElementById(id);
      if (el && !el.hasAttribute("disabled") && focusInto(el)) return;
    }
    document.querySelector<HTMLElement>(`#${ECHO_IDS.msg} .g-notice__dismiss`)?.focus({ preventScroll: true });
  };
  /** The result's next step changes the microphone; focus follows to the microphone it set. */
  const pickMic = (value: string) => {
    setValue("GHOST_INPUT_DEVICE", value);
    pendingFocus.current = () => requestAnimationFrame(() => focusInto(document.getElementById(fieldId("GHOST_INPUT_DEVICE"))));
  };

  /* ---------------------------------------------------------------- derived */
  const v = draft.values;
  const mock = !!design;
  // Until both basics are done, the page leads with them.
  const showSetup = !!s && !!devices && !!conn && !(modelReady(conn) && echoReady(devices));
  const restartSet = new Set(restartKeys);

  const secretNamesAll = [...SECRET_ORDER, ...(s?.secrets.map((x) => x.name) ?? [])];
  // A page's mark in the settings nav: a field to fix, then unsaved changes, then a restart owed.
  const pageMark = (pg: string, onlyKept = false): SettingsMark | undefined => {
    const ids = sectionsOf(pg);
    const keys = Object.entries(KEY_SECTION).filter(([, sec]) => ids.includes(sec)).map(([k]) => k);
    const secretKeys = ids.includes("secrets") ? secretNamesAll : [];
    const all = [...keys, ...secretKeys];
    // Leaving Settings keeps only what survives it: values, not a typed secret or a pending restart.
    if (onlyKept) return keys.some((k) => k !== GHOST_VOICE && dirtyKeys.includes(k)) ? "dirty" : undefined;
    if (all.some((k) => (errors[k] && dirtyKeys.includes(k)) || entryErrors[k])) return "error";
    if (all.some((k) => dirtyKeys.includes(k))) return "dirty";
    if (all.some((k) => restartSet.has(k))) return "restart";
    if (ids.includes("audio") && micDiffers(devices, s?.values.GHOST_INPUT_DEVICE)) return "restart";
    return undefined;
  };
  // A sub-page's mark is its parent's in the nav: Phone's on General, Passwords' and Outside
  // tools' on Developer; the most pressing one wins.
  const navMarks = (onlyKept: boolean): SettingsMarks => {
    const out: Record<string, SettingsMark | undefined> = {};
    const rank = (m: SettingsMark | undefined) => (m === "error" ? 3 : m === "dirty" ? 2 : m === "restart" ? 1 : 0);
    for (const pg of [...SETTINGS_SCREEN_PAGES, ...DEVELOPER_SCREEN_PAGES]) {
      const nav = pg === "phone" || pg === "remove" ? "general" : DEVELOPER_SCREEN_PAGES.includes(pg) ? "developer" : pg;
      const m = pageMark(pg, onlyKept);
      if (rank(m) > rank(out[nav])) out[nav] = m;
    }
    return out;
  };
  const marks: SettingsMarks = navMarks(false);
  const keptMarks: SettingsMarks = navMarks(true);
  const keptRef = useRef(keptMarks);
  keptRef.current = keptMarks;
  useEffect(() => setSettingsMarks(marks));
  useEffect(() => () => setSettingsMarks(keptRef.current), []);

  const steps: SetupStep[] = s
    ? [
        {
          id: "model",
          title: "Give Ghost a model",
          done: modelReady(conn),
          doneText: conn ? `Ready, through ${conn.providers.find((p) => p.id === conn.provider)?.title ?? conn.provider}.` : "",
          todoText: "Pick a provider and give it its password, or sign in to OpenRouter.",
          target: "model",
        },
        {
          id: "echo",
          title: "Install echo cancellation",
          done: echoReady(devices),
          doneText: "Ghost hears you, not itself.",
          todoText: "So Ghost doesn’t hear its own voice through your speakers.",
          target: "audio",
        },
      ]
    : [];
  const pageInfo = [...SETTINGS_PAGES, DEVELOPER_PAGE, ...SETTINGS_SUBPAGES].find((p) => p.id === page);

  // The microphone saved before this visit but not yet opened by Ghost owes a restart too; the
  // pill carries the command even when nothing was saved on this page.
  // Dismissing that pill is remembered per saved device for this window's life (sessionStorage),
  // so it doesn't come back on every visit; a different saved device brings it back.
  const micWaits = !!s && micDiffers(devices, s.values.GHOST_INPUT_DEVICE);
  const micDismissed = !!s && micDismissedFor(s.values.GHOST_INPUT_DEVICE);
  const barState: BarState | null = dirty
    ? { kind: "dirty", keys: dirtyKeys, online, busy, error: saveError, invalid: invalidKeys, restored }
    : restartKeys.length && !restartDismissed
      ? { kind: "restart", waiting: restartKeys, live: lastApplied }
      : micWaits && !restartDismissed && !micDismissed
        ? { kind: "restart", waiting: ["GHOST_INPUT_DEVICE"], live: [] }
        : null;
  const dismissRestart = () => {
    setRestartDismissed(true);
    if (micWaits && s) storeMicDismissed(s.values.GHOST_INPUT_DEVICE ?? "");
  };

  // A key saved but not yet live says so first, in its own help line, until Ghost restarts.
  const waits = (k: string, text: ReactNode) =>
    restartSet.has(k) && !dirtyKeys.includes(k) ? (
      <>
        <span className="set-waits">Waits for a restart.</span> {text}
      </>
    ) : liveMarks.includes(k) && !dirtyKeys.includes(k) ? (
      <>
        <span className="set-live">Live now.</span> {text}
      </>
    ) : (
      text
    );
  const help = (k: string, text: ReactNode) => (errors[k] && dirtyKeys.includes(k) ? undefined : entryErrors[k] ? undefined : waits(k, text));
  const err = (k: string) => entryErrors[k] ?? (dirtyKeys.includes(k) ? errors[k] : undefined);
  // Jev's "needs a key" sentence carries its own way there.
  const jevWords = (text: string | undefined): ReactNode =>
    text === JEV_NEEDS_KEY ? (
      <>
        Hearing your yes with a model needs a TypeSafe or OpenRouter password.{" "}
        <button type="button" className="set-link" onClick={goToJevKey}>
          Add one under Passwords
        </button>
        , or choose Automatic.
      </>
    ) : (
      text
    );

  /* ----------------------------------------------------------------- render */
  const phrases = splitList(v.GHOST_WAKE_PHRASES);
  const storedFuzzy = s?.values[FUZZY] ?? "";
  const fuzzy = parseFuzzy(v[FUZZY]);
  const exact = (v[FUZZY] ?? "").trim() !== "" && fuzzy === 0;
  const step = Math.round((1 - Math.max(0.5, exact ? DEFAULT_FUZZY : fuzzy)) / 0.05);
  // Moving back to the saved level writes the saved text back, so no phantom change is left.
  const setFuzzy = (n: number) => setValue(FUZZY, parseFuzzy(storedFuzzy) === n && parseFuzzy(storedFuzzy) > 0 ? storedFuzzy : n.toFixed(2));
  const jev = v.GHOST_JEV || "auto";
  const jevStatus = jevNow(jev, s, draft.secrets);
  const mics = micOptions(devices, v.GHOST_INPUT_DEVICE ?? "");
  const wakeMics = wakeMicOptions(devices, v.GHOST_WAKE_INPUT_DEVICE ?? "");
  const micPath = devices?.microphone ?? null;
  // ADR 0064: the canceller is the answer only where nothing else keeps Ghost's voice out.
  const cancellerWanted = micPath?.case !== "on-chip" && micPath?.case !== "headset";
  const suggested = (micPath?.suggest ?? []).filter((x) => (v[x.key] ?? "") !== x.value);
  // A password saved on its own row (Passwords.tsx): one Ghost reads joins the restart pill, and
  // the setup list and the model page read set-or-not again.
  const passwordRestart = (names: string[]) => {
    setRestartKeys((prev) => Array.from(new Set([...prev, ...names])));
    setRestartDismissed(false);
  };
  // A model chosen on the Model page was saved on its own: take the settings back without
  // leaving the page's draft behind them.
  const modelSaved = (r: SettingsResult) => {
    setS(r.settings);
    setDraft((d) => ({ ...d, values: { ...d.values, GHOST_LLM_MODEL: r.settings.values.GHOST_LLM_MODEL ?? "" } }));
    client.modelConnection().then(setConn, () => {});
  };
  const passwordChanged = () => {
    client
      .settings()
      .then((sv) => setS(sv))
      .catch(() => {});
    client.modelConnection().then(setConn, () => {});
  };

  const description: ReactNode =
    page === "general" ? (
      "How Ghost starts, where it appears and how it reaches you."
    ) : page === "remove" ? (
      "What Ghost keeps on this computer, by kind. Choose what goes; Ghost quits and removes it, and one command finishes."
    ) : page === "about" ? (
      "What Ghost is, its updates, and a report to hand to whoever is helping you."
    ) : page === "developer" ? (
      "For testing a build: debug mode, checks, experimental switches and the advanced pages."
    ) : page === "live" ? (
      "What Ghost’s microphone hears, as levels, what Ghost decides about it, and what its memory is made of. Never words, never audio."
    ) : page === "model" ? (
      "Where Ghost thinks: every session, its tool calls and its summaries go to this model."
    ) : page === "passwords" ? (
      "Every password Ghost holds for you, in its own vault, locked with your keyring."
    ) : page === "sound" ? (
      "What Ghost hears with, how it wakes, and how it sounds."
    ) : page === "tools" ? (
      "Other tools on this computer that can reach you through Ghost."
    ) : (
      <>
        Talk to Ghost from your phone, at home or away through your own tunnel, with nothing of anyone else’s in between.
      </>
    );

  return (
    <Page
      width={page === "live" ? "wide" : "narrow"}
      title={pageInfo?.label ?? "Settings"}
      crumb={
        page === "remove" ? (
          <Link to={settingsPath("general")}>
            <ChevronLeft size={14} aria-hidden />
            General
          </Link>
        ) : undefined
      }
      description={description}
      dock={
        barState ? (
          <SaveBar state={barState} copyRef={copyRef} onSave={() => void save()} onDiscard={discard} onDismiss={dismissRestart} onFix={focusKey} />
        ) : undefined
      }
      dockFirst
      className="set-page"
    >
      {dialog}
      <div className="set-layout" ref={layoutRef} onFocus={onFocusIn}>
        {!s && loadError && (
          <Notice
            tone="danger"
            title="Couldn’t load settings"
            action={
              <Button
                size="sm"
                onClick={() => {
                  forcedRetried.current.settings = true;
                  void loadAll();
                }}
              >
                Try again
              </Button>
            }
          >
            {loadError} Check that Ghost is running, then try again.
          </Notice>
        )}
        {!s && !loadError && <SettingsSkeleton />}

        {s && page === "general" && (
          <>
            {showSetup && <SetupSection steps={steps} onGo={(id) => go(id)} />}
            <Section id={sectionDomId("login")} title="Ghost on this computer" className="set-section">
              <Card list>
                <FinishSetupRow scenario={design?.scenario.name ?? null} />
                <StartAtLogin />
                <GhostdCommandRow />
              </Card>
            </Section>
            <Section id={sectionDomId("floating")} title="Where Ghost appears" description="When you call it: over your work, or in this window." className="set-section">
              <FloatingRoomSettings optionsOpen={target === "floating"} />
            </Section>
            <ReachSection />
            <ConnectionsSection />
            <ErrorReportsSection />
            {mock && Prototype && (
              <Suspense fallback={null}>
                <Prototype only="privacy" />
              </Suspense>
            )}
            <Section id="set-remove-row" className="set-section">
              <Card list>
                <ListRow
                  title="Remove Ghost from this computer…"
                  description="Choose what goes, by kind: what keeps running, the speech models, your data, your passwords."
                  href={hrefFor(settingsPath("remove"))}
                  chevron
                />
              </Card>
            </Section>
          </>
        )}

        {s && page === "remove" && <RemoveGhostSection confirmOpen={mock && new URLSearchParams(window.location.search).get("remove") === "confirm"} />}

        {s && page === "about" && <AboutPage forced={mock ? new URLSearchParams(window.location.search).get("about") : null} />}

        {s && page === "developer" && <DeveloperPage settingsPathText={s.settings_path} />}

        {s && page === "live" && <DeveloperLivePage />}

        {s && page === "passwords" && (
          <Section id={sectionDomId("secrets")} className="set-section">
            <PasswordsSection onRestart={passwordRestart} waiting={restartSet} onChanged={passwordChanged} />
          </Section>
        )}

        {s && page === "model" && (
          <ModelPage s={s} conn={conn} mock={mock} onUsed={passwordChanged} onSaved={modelSaved}>
          {/* The page's fields name this form (`form=`), since the key's row is a form of its
              own and forms can't nest: Enter in any of them saves, as on the other pages. */}
          <form id={MODEL_FORM_ID} onSubmit={submit} autoComplete="off" className="sr-only">
            <button type="submit" tabIndex={-1} aria-hidden />
          </form>
          <ModelPageSection
            s={s}
            conn={conn}
            values={v}
            online={online}
            mock={mock}
            setValues={setValues}
            help={help}
            err={err}
            fieldId={fieldId}
            waiting={restartSet}
            onPassword={(restart) => {
              if (restart.length) passwordRestart(restart);
              passwordChanged();
            }}
          />
          </ModelPage>
        )}

        {s && page === "sound" && (
          <form onSubmit={submit} autoComplete="off" className="set-form">
              <>
                {/* -------------------------------------------------- Voice and wake */}
                <Section
                  id={sectionDomId("voice")}
                  title={SECTION_TITLE.voice}
                  description="How Ghost sounds, what wakes it, and how it hears your yes."
                  className="set-section"
                >
                  <Card list>
                    {ghost && voiceDraft && <GhostVoice value={voiceDraft} speed={ghost.speed} onChange={setVoiceDraft} />}
                    <Row>
                      <WakePhrasesField
                        id={fieldId("GHOST_WAKE_PHRASES")}
                        phrases={phrases}
                        help={help("GHOST_WAKE_PHRASES", wakeHelp(phrases.length))}
                        error={err("GHOST_WAKE_PHRASES")}
                        onEntryError={(m) => setEntryErrors((x) => ({ ...x, GHOST_WAKE_PHRASES: m }))}
                        onChange={(items) => setValue("GHOST_WAKE_PHRASES", joinList(items))}
                      />
                    </Row>
                    <Row>
                      <Field
                        layout="inline"
                        id={fieldId(FUZZY)}
                        label="Wake sensitivity"
                        help={help(FUZZY, exact ? "Ghost wakes only on the exact words." : "Forgiving catches a mumble; strict wakes less by accident.")}
                      >
                        <WakeSensitivity
                          step={step}
                          exact={exact}
                          onStep={(n) => setFuzzy(stepToFuzzy(n))}
                          onExact={(on) => {
                            if (on) setValue(FUZZY, parseFuzzy(storedFuzzy) === 0 && storedFuzzy.trim() !== "" ? storedFuzzy : "0");
                            else setValue(FUZZY, storedFuzzy.trim() === "" || parseFuzzy(storedFuzzy) > 0 ? storedFuzzy : DEFAULT_FUZZY.toFixed(2));
                          }}
                        />
                      </Field>
                    </Row>
                    <Row>
                      <Field
                        layout="inline"
                        id={fieldId("GHOST_JEV")}
                        label="How Ghost hears your yes"
                        help={help("GHOST_JEV", jevWords(jevStatus.label))}
                        error={jevWords(err("GHOST_JEV") ?? undefined) || undefined}
                      >
                        <JevControl value={jev} onChange={(val) => setValue("GHOST_JEV", val === "auto" && !s.values.GHOST_JEV ? "" : val)} />
                      </Field>
                    </Row>
                    <WakeTakesRow />
                  </Card>
                  <p className="set-promise-line">
                    <ShieldCheck size={14} aria-hidden />
                    Until you say a wake phrase, nothing you say leaves this computer.
                  </p>
                </Section>

                {/* ------------------------------------------- Microphone and speakers */}
                <Section
                  id={sectionDomId("audio")}
                  title={SECTION_TITLE.audio}
                  description="What Ghost hears with and speaks through."
                  className="set-section"
                >
                  {echoMsg && (
                    <div id={ECHO_IDS.msg}>
                    <Notice
                      tone={echoMsg.tone}
                      title={echoMsg.title}
                      onDismiss={() => setEchoMsg(null)}
                      action={
                        echoMsg.offer === "ghost.mic" && v.GHOST_INPUT_DEVICE !== "ghost.mic" ? (
                          <Button size="sm" id={ECHO_IDS.offer} onClick={() => pickMic("ghost.mic")}>
                            Use it
                          </Button>
                        ) : echoMsg.offer === "default" && v.GHOST_INPUT_DEVICE === "ghost.mic" ? (
                          <Button size="sm" id={ECHO_IDS.offer} onClick={() => pickMic("")}>
                            Use system default
                          </Button>
                        ) : undefined
                      }
                    >
                      {echoMsg.offer === "default" && v.GHOST_INPUT_DEVICE === "ghost.mic" ? `Ghost is still set to ${ECHO_MIC_WORDS.replace(/^Your/, "your")}, which is gone now. Pick another microphone, save, and restart Ghost.` : echoMsg.text}
                    </Notice>
                    </div>
                  )}
                  {devicesError && !devices && (
                    <Notice
                      tone="danger"
                      title="Couldn’t list audio devices"
                      action={
                        <Button
                          size="sm"
                          onClick={() => {
                            forcedRetried.current.devices = true;
                            void loadAux();
                          }}
                        >
                          Try again
                        </Button>
                      }
                    >
                      {devicesError}
                    </Notice>
                  )}
                  {micPath?.problem && (
                    <Notice
                      tone="warn"
                      title="The microphone isn’t hearing well"
                      action={
                        <span className="row gap-3">
                          {/* The Hearing test is off the rail (2026-11-14): reached from here. */}
                          <Button size="sm" variant="ghost" href={hrefFor("/hear")}>
                            Test what Ghost hears
                          </Button>
                          <Button size="sm" loading={repairBusy} disabled={!online || !micPath.can_repair} onClick={() => void repairMic()}>
                            Repair
                          </Button>
                        </span>
                      }
                    >
                      {plainDeviceText(micPath.problem)}
                      {!micPath.can_repair ? " End the session (and turn listening on) to repair it." : ""}
                    </Notice>
                  )}
                  {micPath?.fell_back && (
                    <Notice tone="warn" title="Listening on another microphone">
                      {plainDeviceText(micPath.fell_back)}
                    </Notice>
                  )}
                  <Card list>
                    <ListeningRow />
                    {micPath && (
                      <ListRow
                        title="How Ghost hears you"
                        description={
                          <>
                            {plainDeviceText(micPath.summary)}
                            {micPath.advice ? ` ${plainDeviceText(micPath.advice)}` : ""}
                          </>
                        }
                        meta={<Badge size="sm" dot tone={micPath.case === "unprotected" ? "warn" : micPath.case === "unknown" ? undefined : "ok"}>{MIC_CASE_LABEL[micPath.case] ?? micPath.case}</Badge>}
                        trailing={
                          suggested.length ? (
                            <Button size="sm" variant="secondary" onClick={() => setValues(Object.fromEntries(suggested.map((x) => [x.key, x.value])))}>
                              Use the suggested {suggested.length === 1 ? "setting" : "settings"}
                            </Button>
                          ) : undefined
                        }
                      />
                    )}
                    <Row>
                      <Field
                        layout="inline"
                        id={fieldId("GHOST_INPUT_DEVICE")}
                        label="Microphone"
                        help={
                          devices ? (
                            <>
                              {(micWaits || (restartSet.has("GHOST_INPUT_DEVICE") && !dirtyKeys.includes("GHOST_INPUT_DEVICE"))) && (
                                <span className="set-waits">Waits for a restart. </span>
                              )}
                              In use now: {micInUse(devices)}.
                              {devices.echo_cancel_source_present && v.GHOST_INPUT_DEVICE !== "ghost.mic" ? ` Pick “${ECHO_MIC_WORDS}” so Ghost doesn’t hear itself.` : ""}
                            </>
                          ) : (
                            "Type the device’s name as the system lists it."
                          )
                        }
                      >
                        {devices ? (
                          <Select value={v.GHOST_INPUT_DEVICE ?? ""} onChange={(e) => setValue("GHOST_INPUT_DEVICE", e.target.value)} options={mics} />
                        ) : (
                          <Input value={v.GHOST_INPUT_DEVICE ?? ""} placeholder="ghost.mic" spellCheck={false} onChange={(e) => setValue("GHOST_INPUT_DEVICE", e.target.value)} />
                        )}
                      </Field>
                    </Row>
                    <Row>
                      <Field
                        layout="inline"
                        id={fieldId("GHOST_WAKE_INPUT_DEVICE")}
                        label="Wake microphone"
                        help={
                          <>
                            {restartSet.has("GHOST_WAKE_INPUT_DEVICE") && !dirtyKeys.includes("GHOST_WAKE_INPUT_DEVICE") && <span className="set-waits">Waits for a restart. </span>}
                            What listens for “Hey Ghost” while no session is open.{micPath ? ` In use now: ${deviceWords(inputDeviceName(micPath.wake_input))}.` : ""}
                          </>
                        }
                      >
                        {devices ? (
                          <Select value={v.GHOST_WAKE_INPUT_DEVICE ?? ""} onChange={(e) => setValue("GHOST_WAKE_INPUT_DEVICE", e.target.value)} options={wakeMics} />
                        ) : (
                          <Input value={v.GHOST_WAKE_INPUT_DEVICE ?? ""} placeholder="Same as the microphone" spellCheck={false} onChange={(e) => setValue("GHOST_WAKE_INPUT_DEVICE", e.target.value)} />
                        )}
                      </Field>
                    </Row>
                    <Row>
                      <Field
                        layout="inline"
                        id={fieldId("GHOST_INPUT_REPAIR")}
                        label="If it stops hearing well"
                        help="Ghost notices when loud speech keeps reading as nothing. It can leave a note with Repair, or repair it by itself while no session is open (at most once an hour)."
                      >
                        <Select
                          value={v.GHOST_INPUT_REPAIR ?? ""}
                          onChange={(e) => setValue("GHOST_INPUT_REPAIR", e.target.value)}
                          options={[
                            { value: "", label: "Leave a note with Repair" },
                            { value: "auto", label: "Repair it by itself" },
                          ]}
                        />
                      </Field>
                    </Row>
                    <ListRow
                      title="Test what Ghost hears"
                      description="Read a few lines aloud and see what Ghost made of each, how often it woke, and how well it heard: the Hearing test."
                      trailing={
                        <Button size="sm" variant="secondary" leadingIcon={<AudioWaveform />} href={hrefFor("/hear")}>
                          Open the Hearing test
                        </Button>
                      }
                    />
                    <ListRow
                      title="Speakers"
                      description="Ghost uses the system output. Change it in your sound settings."
                      meta={<span className="set-value">{deviceWords(devices?.output_device ?? null)}</span>}
                    />
                    <ListRow
                      title="Echo cancellation"
                      description={
                        echoBusy
                          ? echoBusy === "remove"
                            ? "Removing echo cancellation…"
                            : "Installing echo cancellation…"
                          : !devices
                          ? "Checked once the device list loads."
                          : devices.echo_cancel_active
                            ? "Running. Ghost hears you, not its own voice."
                            : devices.echo_cancel_source_present
                              ? (
                                <>
                                  Installed, not running yet. Restart Ghost to start it, or reinstall it.
                                  <CommandCopy className="set-row-command" />
                                </>
                              )
                              : !cancellerWanted
                                ? micPath?.case === "headset"
                                  ? "Not needed: on a headset, Ghost’s voice doesn’t reach the microphone."
                                  : "Not needed: your microphone cancels Ghost’s voice on its own chip."
                                : "Not installed. Without it, Ghost can hear itself through your speakers."
                      }
                      meta={
                        echoBusy ? undefined : devices ? (
                          devices.echo_cancel_active ? (
                            <Badge tone="ok" size="sm" dot>Running</Badge>
                          ) : (
                            <Badge size="sm">{devices.echo_cancel_source_present ? "Installed" : "Off"}</Badge>
                          )
                        ) : undefined
                      }
                      trailing={
                        devices?.echo_cancel_active || devices?.echo_cancel_source_present ? (
                          <span className="set-echo-actions">
                            {!devices.echo_cancel_active && (
                              <Button
                                id={ECHO_IDS.reinstall}
                                size="sm"
                                variant="secondary"
                                loading={echoBusy === "install"}
                                disabled={!online || (!!echoBusy && echoBusy !== "install")}
                                onClick={() => echo(false)}
                              >
                                Reinstall
                              </Button>
                            )}
                            {/* Remove is rare and destructive: behind More, red only inside the menu, confirmed in a dialog. */}
                            <Menu
                              align="end"
                              trigger={
                                <IconButton
                                  id={ECHO_IDS.more}
                                  size="sm"
                                  variant="ghost"
                                  label="More for echo cancellation"
                                  icon={<MoreHorizontal />}
                                  disabled={!online || !!echoBusy}
                                />
                              }
                              items={[{ label: "Remove echo cancellation…", icon: <Trash2 />, danger: true, onSelect: () => void echo(true) }]}
                            />
                          </span>
                        ) : cancellerWanted ? (
                          <Button
                            id={ECHO_IDS.install}
                            size="sm"
                            variant="secondary"
                            loading={echoBusy === "install"}
                            disabled={!online || !devices || (!!echoBusy && echoBusy !== "install")}
                            onClick={() => echo(false)}
                          >
                            Install
                          </Button>
                        ) : (
                          <Badge size="sm" tone="ok" dot>
                            Not needed
                          </Badge>
                        )
                      }
                    />
                    {devices && (
                    <div className="set-devices">
                        <Disclosure
                          summary={
                            <span className="set-devices__summary">
                              Detected devices <span className="set-count t-num">{devices?.devices.length ?? 0}</span>
                            </span>
                          }
                        >
                          <Table density="compact" className="set-device-table">
                            <thead>
                              <tr>
                                <th>Device</th>
                                <th className="is-num">In</th>
                                <th className="is-num">Out</th>
                                <th className="is-num">Rate</th>
                              </tr>
                            </thead>
                            <tbody>
                              {devices?.devices.map((d) => (
                                <tr key={d.index}>
                                  <td className="is-mono">
                                    {d.name}
                                    {(d.is_default_input || d.is_default_output) && (
                                      <span className="set-device-default">
                                        {d.is_default_input && d.is_default_output ? "default in and out" : d.is_default_input ? "default in" : "default out"}
                                      </span>
                                    )}
                                  </td>
                                  <td className="is-num is-muted">{d.max_input_channels || "–"}</td>
                                  <td className="is-num is-muted">{d.max_output_channels || "–"}</td>
                                  <td className="is-num is-muted is-nowrap">{(d.default_samplerate / 1000).toFixed(1)} kHz</td>
                                </tr>
                              ))}
                            </tbody>
                          </Table>
                        </Disclosure>
                    </div>
                    )}
                  </Card>
                </Section>
              </>
            {/* Lets Enter in any field submit; the visible Save lives in the dock. */}
            <button type="submit" className="sr-only" tabIndex={-1} aria-hidden />
          </form>
        )}

        {s && page === "sound" && (
          <>
            <RealtimeVoiceSection onSettings={setS} />
            <DictationSection />
            <WavePicker />
            {/* ------------------------------------------------------ Voice models */}
            <Section
              id={sectionDomId("models")}
              title={SECTION_TITLE.models}
              description={
                s.values.GHOST_VOICE_MODE === "realtime"
                  ? "Speech turns into text on this computer, beside the realtime voice, which hears your voice during a session."
                  : "Speech turns into text on this computer. Audio never leaves it."
              }
              className="set-section"
            >
              <Card list>
                {/* ADR 0066: the download, its progress and why it stopped. */}
                <SpeechModelsRow client={client} online={!!status} />
                <ListRow
                  title="Speaking voice"
                  description="Kokoro, on this computer."
                  meta={!models ? undefined : models.kokoro_present ? <Badge tone="ok" size="sm" dot>Here</Badge> : <Badge size="sm">Not here yet</Badge>}
                />
                <ListRow
                  title="Speech to text"
                  description="Parakeet, on this computer."
                  meta={!models ? undefined : models.ready ? <Badge tone="ok" size="sm" dot>Here</Badge> : <Badge size="sm">Not here yet</Badge>}
                />
                {models && (
                  <div className="set-devices">
                    <Disclosure summary="Details">
                      <p className="set-details-line">
                        Speech to text: <span className="set-value is-mono">{models.stt_model}</span>
                      </p>
                      <p className="set-details-line">
                        Kept in <span className="set-value is-mono">{tildePath(models.cache_dir)}</span>. Delete that folder to download them again.
                      </p>
                    </Disclosure>
                  </div>
                )}
              </Card>
            </Section>
            {mock && Prototype && (
              <Suspense fallback={null}>
                <Prototype only="sounds" />
              </Suspense>
            )}
          </>
        )}

        {s && page === "phone" && <PhoneSection settingsPath={s.settings_path} openOnLoad={forced === "pairing" || route.section === "pair"} />}
        {s && page === "tools" && <OutsideToolsSection />}
      </div>
    </Page>
  );
}

/** A slider step (0 = strict, 10 = forgiving) back to the threshold it stands for. */
const stepToFuzzy = (n: number) => Math.round((1 - n * 0.05) * 100) / 100;

/**
 * The wake slider and its "Exact words only" escape hatch. Only the slider belongs to the
 * Field (its label and help); the checkbox has its own id and label. The readout is the word
 * for the level (Strict, Balanced, Forgiving), inline like every other slider on the page, and
 * the same word is what the slider announces.
 */
/** Not listening (ADR 0057): the same switch as the sidebar's, in words. */
function ListeningRow() {
  const { status } = useGhost();
  const off = notListening(status);
  return <ListRow title={off ? "Not listening" : "Listening"} description={listeningSentence(off)} meta={<ListeningButton />} />;
}

function WakeSensitivity({ step, exact, onStep, onExact }: { step: number; exact: boolean; onStep: (n: number) => void; onExact: (on: boolean) => void }) {
  return (
    <div className="set-sense">
      <Slider value={step} min={0} max={10} step={1} disabled={exact} onChange={onStep} format={(n) => (exact ? "Exact" : fuzzyWords(stepToFuzzy(n)))} />
      <Checkbox id={`${fieldId(FUZZY)}-exact`} checked={exact} onChange={onExact} label="Exact words only" />
    </div>
  );
}

/**
 * The Jev choice. SegmentedControl doesn't take a Field's id, aria-describedby or
 * aria-invalid yet, so they are set on its radiogroup here: the label's `for`, the help and
 * the error then reach the control that owns them.
 */
function JevControl({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const a = useFieldControl({});
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const g = ref.current?.querySelector('[role="radiogroup"]');
    if (!g) return;
    const set = (k: string, val: string | undefined) => (val ? g.setAttribute(k, val) : g.removeAttribute(k));
    set("id", a.id);
    set("aria-describedby", a["aria-describedby"]);
    set("aria-invalid", a["aria-invalid"] ? "true" : undefined);
  });
  const known = JEV_OPTIONS.some((o) => o.value === value);
  const options = known ? [...JEV_OPTIONS] : [...JEV_OPTIONS, { value, label: value }];
  return (
    <div className="set-jev" ref={ref}>
      <SegmentedControl aria-label="How Ghost hears your yes" fullWidth value={value} onChange={onChange} options={options.map((o) => ({ value: o.value, label: o.label }))} />
    </div>
  );
}

function SettingsSkeleton() {
  return (
    <div className="set-skeleton" aria-busy="true" aria-label="Loading settings">
      {[3, 2, 2].map((rows, i) => (
        <div key={i} className="set-skeleton__section">
          <div className="set-skeleton__titles">
            <Skeleton width={96} height={14} />
            <Skeleton width={320} height={12} />
          </div>
          <Card list>
            {Array.from({ length: rows }, (_, j) => (
              <div key={j} className="set-row set-skeleton__row">
                <div className="set-skeleton__text">
                  <Skeleton width={140} height={12} />
                  <Skeleton width={220} height={10} />
                </div>
                <Skeleton width={88} height={28} radius="var(--radius-md)" />
              </div>
            ))}
          </Card>
        </div>
      ))}
    </div>
  );
}
