/**
 * Minimal 3-Tab Flow Companion Window:
 *   - Compact header with Ghost Mascot, daemon status badge, shortcut pill, and Dictate/Stop button.
 *   - 3 tabs synced with window.location.hash: `#/history` (default), `#/words`, `#/settings`
 *     (`#/dictation` maps to `#/settings` for backwards compatibility).
 *   - Auto-launches 3-Step Interactive Onboarding on first run when not yet completed and
 *     (Parakeet models are not ready OR dictation key is not yet enabled).
 */
import "./companion.css";

import type { DictationKeyView, SpeechModelsView } from "@ghost/client-ts";
import { errorText, phaseOf, phaseText, useGhost } from "@ghost/ui";
import { BookOpen, Clock, Mic, Settings, Square } from "lucide-react";
import { useCallback, useEffect, useState } from "react";

import { dictationTitle, isEnded, useDictation } from "../app/dictation";
import { Badge, Button, Kbd, Mascot, Notice, Tabs } from "../ui";
import { HistoryTab } from "./HistoryTab";
import { isOnboardingDone, Onboarding } from "./Onboarding";
import { SettingsTab } from "./SettingsTab";
import { WordsSnippetsTab } from "./WordsSnippetsTab";

export type CompanionTab = "history" | "words" | "settings";

export function parseTabFromHash(hash: string): CompanionTab {
  const clean = hash.replace(/^#\/?/, "").split("?")[0].toLowerCase();
  if (clean === "words") return "words";
  if (clean === "settings" || clean === "dictation") return "settings";
  return "history";
}

function hashForTab(tab: CompanionTab): string {
  return `#/${tab}`;
}

export function Companion() {
  const { client, status, connected } = useGhost();
  const dict = useDictation();

  const [tab, setTab] = useState<CompanionTab>(() =>
    typeof window !== "undefined" ? parseTabFromHash(window.location.hash) : "history",
  );
  const [keyView, setKeyView] = useState<DictationKeyView | null>(null);
  const [models, setModels] = useState<SpeechModelsView | null>(null);
  const [bootChecked, setBootChecked] = useState(() => isOnboardingDone());
  const [showOnboarding, setShowOnboarding] = useState(false);
  const [toggleBusy, setToggleBusy] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);

  // Sync tab with window.location.hash (supports tray navigation `#/history`, `#/settings`, `#/dictation`).
  useEffect(() => {
    if (typeof window === "undefined") return;
    if (!window.location.hash) {
      window.history.replaceState(null, "", hashForTab(tab));
    }
    const onHash = () => setTab(parseTabFromHash(window.location.hash));
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  const selectTab = useCallback((next: CompanionTab) => {
    setTab(next);
    if (typeof window !== "undefined" && window.location.hash !== hashForTab(next)) {
      window.location.hash = hashForTab(next);
    }
  }, []);

  // Fetch initial key + model state to power header shortcut pill and first-run onboarding check.
  useEffect(() => {
    let alive = true;
    const run = async () => {
      try {
        const [k, m] = await Promise.all([client.dictationKey(), client.speechModels()]);
        if (!alive) return;
        setKeyView(k);
        setModels(m);
        if (!isOnboardingDone() && (!m.ready || !k.on)) {
          setShowOnboarding(true);
        }
        setBootChecked(true);
      } catch {
        if (alive) setBootChecked(true);
      }
    };
    void run();
    return () => {
      alive = false;
    };
  }, [client, connected]);

  const handleToggleDictation = async () => {
    setToggleBusy(true);
    setBannerError(null);
    try {
      await client.toggleDictation();
    } catch (e) {
      setBannerError(errorText(e));
    } finally {
      setToggleBusy(false);
    }
  };

  if (showOnboarding) {
    return (
      <Onboarding
        initialKeyView={keyView}
        initialModels={models}
        onComplete={() => {
          setShowOnboarding(false);
          setBootChecked(true);
          void client
            .dictationKey()
            .then(setKeyView)
            .catch(() => undefined);
        }}
      />
    );
  }

  const phase = phaseOf(status, connected);
  const activeDictation = Boolean(dict.view && !isEnded(dict.view.scene));
  const phaseTone =
    phase === "ready"
      ? "ok"
      : phase === "recording"
        ? "accent"
        : phase === "offline"
          ? "bad"
          : "muted";
  const mascotMood =
    activeDictation || phase === "recording"
      ? "listening"
      : phase === "starting"
        ? "starting"
        : phase === "offline"
          ? "offline"
          : null;

  return (
    <div className="companion">
      <div className="companion__chrome">
        <header className="companion__head">
          <div className="companion__brand">
            <Mascot size={28} mood={mascotMood} />
            <h1 className="companion__title">Ghost</h1>
            <Badge tone={phaseTone} dot>
              {phaseText(phase)}
            </Badge>
            {keyView?.on && keyView.key && <Kbd>{keyView.key}</Kbd>}
          </div>

          <div className="companion__controls">
            <Button
              size="sm"
              variant={activeDictation ? "danger" : "primary"}
              leadingIcon={activeDictation ? <Square size={13} aria-hidden /> : <Mic size={14} aria-hidden />}
              loading={toggleBusy}
              disabled={!connected && !bootChecked}
              onClick={() => void handleToggleDictation()}
            >
              {activeDictation ? "Stop" : "Dictate"}
            </Button>
          </div>
        </header>

        <div className="companion__tabs-wrap">
          <Tabs<CompanionTab>
            aria-label="Ghost sections"
            value={tab}
            onChange={selectTab}
            items={[
              { value: "history", label: "History", icon: <Clock size={14} aria-hidden /> },
              { value: "words", label: "Words & Snippets", icon: <BookOpen size={14} aria-hidden /> },
              { value: "settings", label: "Settings", icon: <Settings size={14} aria-hidden /> },
            ]}
          />
        </div>
      </div>

      <main className="companion__body">
        {bannerError && (
          <Notice tone="danger" onDismiss={() => setBannerError(null)}>
            {bannerError}
          </Notice>
        )}

        {dict.view && (
          <div className="companion__live-strip" role="status">
            <strong>{dictationTitle(dict.view)}</strong>
            {dict.view.text && <span className="companion__live-text">{dict.view.text}</span>}
          </div>
        )}

        {tab === "history" && <HistoryTab />}
        {tab === "words" && <WordsSnippetsTab />}
        {tab === "settings" && (
          <SettingsTab
            onRunSetup={() => setShowOnboarding(true)}
            onKeyViewChange={setKeyView}
          />
        )}
      </main>
    </div>
  );
}
