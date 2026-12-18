/**
 * Interactive 3-Step Sandbox Onboarding for Ghost Dictation:
 *   1. Local Speech Engine (Parakeet) — auto-starts background download, non-blocking.
 *   2. Shortcut, Typing & Native GNOME Commit — clear 1-line explanations before portal prompts.
 *   3. Live Interactive Sandbox — embedded textarea with two guided live-checked micro-prompts.
 */
import type { DictationKeyView, SpeechModelsView } from "@ghost/client-ts";
import { errorText, useGhost } from "@ghost/ui";
import { CheckCircle2, Circle, Download, Keyboard, Mic, Sparkles } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { dictationTitle, useDictation } from "../app/dictation";
import { useFloating } from "../app/floating";
import { Badge, Button, Card, Kbd, Mascot, Notice, Progress, Textarea } from "../ui";

export const ONBOARDING_DONE_KEY = "ghost.onboarding.done";

export function isOnboardingDone(): boolean {
  try {
    return typeof localStorage !== "undefined" && localStorage.getItem(ONBOARDING_DONE_KEY) === "1";
  } catch {
    return false;
  }
}

export function markOnboardingDone(): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(ONBOARDING_DONE_KEY, "1");
    }
  } catch {
    // Ignore storage quota / privacy mode errors.
  }
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  return `${Math.round(mb)} MB`;
}

function permissionBadge(state: string): { label: string; tone: "ok" | "warn" | "bad" | "muted" } {
  switch (state) {
    case "allowed":
    case "ready":
      return { label: "Enabled", tone: "ok" };
    case "binding":
      return { label: "Waiting…", tone: "warn" };
    case "refused":
      return { label: "Refused", tone: "bad" };
    case "unavailable":
    case "failed":
      return { label: "Unavailable", tone: "warn" };
    default:
      return { label: "Not set", tone: "muted" };
  }
}

export interface OnboardingProps {
  initialStep?: 1 | 2 | 3;
  initialKeyView?: DictationKeyView | null;
  initialModels?: SpeechModelsView | null;
  onComplete: () => void;
}

export function Onboarding({
  initialStep = 1,
  initialKeyView = null,
  initialModels = null,
  onComplete,
}: OnboardingProps) {
  const { client, connected, status } = useGhost();
  const dict = useDictation();
  const floating = useFloating();

  const [step, setStep] = useState<1 | 2 | 3>(initialStep);
  const [models, setModels] = useState<SpeechModelsView | null>(initialModels);
  const [keyView, setKeyView] = useState<DictationKeyView | null>(initialKeyView);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [sandboxText, setSandboxText] = useState("");
  const [dictatedCheck, setDictatedCheck] = useState(false);
  const [escapeCheck, setEscapeCheck] = useState(false);

  const autoFetched = useRef(false);

  const refresh = useCallback(async () => {
    try {
      const [m, k] = await Promise.all([client.speechModels(), client.dictationKey()]);
      setModels(m);
      setKeyView(k);
    } catch {
      // Daemon starting or offline.
    }
  }, [client]);

  useEffect(() => {
    if (!connected && !initialModels && !initialKeyView) return;
    if (connected) void refresh();
  }, [connected, status?.models_ready, refresh, initialModels, initialKeyView]);

  // Step 1: auto-start background Parakeet model download if missing and idle.
  useEffect(() => {
    if (autoFetched.current || !models) return;
    if (!models.ready && models.fetch.state !== "fetching" && models.fetch.state !== "done") {
      autoFetched.current = true;
      void client
        .fetchSpeechModels()
        .then((next) => setModels(next))
        .catch((e) => setError(errorText(e)));
    }
  }, [models, client]);

  // Poll model download progress while fetching.
  useEffect(() => {
    if (!models || models.ready || models.fetch.state !== "fetching") return;
    const t = window.setInterval(() => {
      void client
        .speechModels()
        .then((next) => setModels(next))
        .catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(t);
  }, [models?.ready, models?.fetch.state, client]);

  // Step 3: auto-check guided micro-prompts from live dictation events or sandbox text.
  useEffect(() => {
    if (sandboxText.trim().length > 0) {
      setDictatedCheck(true);
    }
  }, [sandboxText]);

  useEffect(() => {
    const scene = dict.view?.scene;
    if (!scene) return;
    if (scene === "typed" || scene === "clipboard" || scene === "draft") {
      setDictatedCheck(true);
    }
    if (scene === "stopped") {
      setEscapeCheck(true);
    }
  }, [dict.view?.scene]);

  const runAction = async (name: string, fn: () => Promise<void>) => {
    setBusyAction(name);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRetryModels = () =>
    runAction("models", async () => {
      setModels(await client.fetchSpeechModels());
    });

  const handleEnableKey = () =>
    runAction("key", async () => {
      setKeyView(await client.setDictationKey({ on: true }));
    });

  const handleChangeKey = () =>
    runAction("change-key", async () => {
      setKeyView(await client.changeDictationKey());
    });

  const handleAllowTyping = () =>
    runAction("typing", async () => {
      setKeyView(await client.allowDictationTyping());
    });

  const handleAllowEscape = () =>
    runAction("escape", async () => {
      setKeyView(await client.allowDictationEscape());
    });

  const handleFinish = () => {
    markOnboardingDone();
    onComplete();
  };

  const fetchPct =
    models && models.fetch.total_bytes > 0
      ? Math.min(100, Math.round((models.fetch.done_bytes / models.fetch.total_bytes) * 100))
      : undefined;

  const keyBadge = permissionBadge(keyView?.state ?? "off");
  const typingBadge = permissionBadge(keyView?.typing ?? "unknown");
  const escapeBadge = permissionBadge(keyView?.escape ?? "unknown");
  const gnomeHelperActive = Boolean(floating.status?.helper);

  return (
    <div className="onboarding">
      <div className="onboarding__shell">
        <header className="onboarding__head">
          <div className="onboarding__brand">
            <Mascot size={36} mood={dict.view ? "listening" : null} />
            <div>
              <h1 className="onboarding__title">Set up Ghost</h1>
              <p className="onboarding__subtitle">Fast, local dictation into any Linux app.</p>
            </div>
          </div>

          <nav className="onboarding__steps" aria-label="Setup steps">
            {[
              { id: 1 as const, label: "1. Speech" },
              { id: 2 as const, label: "2. Controls" },
              { id: 3 as const, label: "3. Sandbox" },
            ].map((s) => (
              <span
                key={s.id}
                className={`onboarding__step-pill${step === s.id ? " is-active" : step > s.id ? " is-done" : ""}`}
                aria-current={step === s.id ? "step" : undefined}
              >
                {s.label}
              </span>
            ))}
          </nav>
        </header>

        {error && (
          <Notice tone="danger" onDismiss={() => setError(null)}>
            {error}
          </Notice>
        )}

        {step === 1 && (
          <Card padding="lg" className="onboarding__card">
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                <Download size={18} aria-hidden />
                <strong>Step 1 — Local Speech Engine (Parakeet)</strong>
              </div>
              {models?.ready ? (
                <Badge tone="ok" dot>
                  Ready locally
                </Badge>
              ) : models?.fetch.state === "fetching" ? (
                <Badge tone="accent" dot>
                  Downloading
                </Badge>
              ) : (
                <Badge tone="muted">Preparing</Badge>
              )}
            </div>

            <p className="settings-row__help">
              Ghost runs Parakeet TDT 0.6B locally on your machine. Your audio never leaves this computer.
            </p>

            {models?.ready ? (
              <Notice tone="ok" title="Speech engine installed">
                Parakeet is ready for instant offline transcription.
              </Notice>
            ) : models?.fetch.state === "fetching" ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: 13 }}>
                  <span>
                    Downloading <strong>{models.fetch.file ?? "speech model"}</strong>…
                  </span>
                  <span className="t-num" style={{ color: "var(--text-2)" }}>
                    {fetchPct !== undefined
                      ? `${fetchPct}% (${formatBytes(models.fetch.done_bytes)} / ${formatBytes(models.fetch.total_bytes)})`
                      : "Starting…"}
                  </span>
                </div>
                <Progress value={fetchPct} label="Speech model download progress" tone="accent" />
                <p className="settings-row__help">
                  You can continue setup while the download finishes in the background.
                </p>
              </div>
            ) : models?.fetch.state === "failed" ? (
              <Notice
                tone="danger"
                title="Download paused"
                action={
                  <Button size="sm" variant="secondary" loading={busyAction === "models"} onClick={handleRetryModels}>
                    Retry download
                  </Button>
                }
              >
                {models.fetch.error ?? "Could not fetch Parakeet model files."}
              </Notice>
            ) : (
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                <span className="settings-row__help">
                  {models
                    ? `${models.missing.length} file(s) (${formatBytes(models.missing_bytes)}) needed for local dictation.`
                    : "Checking local speech models…"}
                </span>
                {models && !models.ready && (
                  <Button size="sm" variant="secondary" loading={busyAction === "models"} onClick={handleRetryModels}>
                    Download now
                  </Button>
                )}
              </div>
            )}

            <div className="onboarding__footer">
              <span className="settings-row__help">Runs offline via ONNX Runtime</span>
              <Button variant="primary" onClick={() => setStep(2)}>
                Continue
              </Button>
            </div>
          </Card>
        )}

        {step === 2 && (
          <Card padding="lg" className="onboarding__card">
            <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
              <Keyboard size={18} aria-hidden />
              <strong>Step 2 — Shortcut, Typing & Native GNOME Commit</strong>
            </div>
            <p className="settings-row__help">
              GNOME asks once per permission through its secure desktop portal.
            </p>

            <Card list>
              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">
                    <span>Dictation key</span>
                    <Badge tone={keyBadge.tone} size="sm">
                      {keyBadge.label}
                    </Badge>
                    {keyView?.key && <Kbd>{keyView.key}</Kbd>}
                  </div>
                  <p className="settings-row__help">
                    Hold or tap one global key to dictate from any app. GNOME will prompt to confirm the shortcut.
                  </p>
                </div>
                <div className="settings-row__control">
                  {!keyView?.on || keyView.state !== "ready" ? (
                    <Button
                      variant="primary"
                      size="sm"
                      loading={busyAction === "key"}
                      onClick={handleEnableKey}
                    >
                      {keyView?.on && keyView.state !== "off"
                        ? "Retry Dictation Key"
                        : "Enable Dictation Key"}
                    </Button>
                  ) : (
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={busyAction === "change-key"}
                      onClick={handleChangeKey}
                    >
                      Change Key
                    </Button>
                  )}
                </div>
              </div>

              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">
                    <span>Auto-typing into apps</span>
                    <Badge tone={typingBadge.tone} size="sm">
                      {typingBadge.label}
                    </Badge>
                  </div>
                  <p className="settings-row__help">
                    Opens a one-time GNOME Remote Desktop permission so Ghost can type directly at your cursor.
                  </p>
                </div>
                <div className="settings-row__control">
                  <Button
                    variant={keyView?.typing === "allowed" ? "secondary" : "primary"}
                    size="sm"
                    loading={busyAction === "typing"}
                    onClick={handleAllowTyping}
                  >
                    Allow Auto-Typing
                  </Button>
                </div>
              </div>

              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">
                    <span>Escape to cancel</span>
                    <Badge tone={escapeBadge.tone} size="sm">
                      {escapeBadge.label}
                    </Badge>
                  </div>
                  <p className="settings-row__help">
                    Lets you abort mid-sentence without typing anything; Escape belongs to your apps when idle.
                  </p>
                </div>
                <div className="settings-row__control">
                  <Button
                    variant="secondary"
                    size="sm"
                    loading={busyAction === "escape"}
                    onClick={handleAllowEscape}
                  >
                    Allow Escape to Cancel
                  </Button>
                </div>
              </div>
            </Card>

            {gnomeHelperActive ? (
              <Notice tone="ok" title="Native GNOME Shell helper active">
                Instant UTF-8 commit, caret anchoring, and focused app detection are enabled.
              </Notice>
            ) : (
              <Notice tone="info" title="Optional: Native GNOME Shell helper">
                For instant Unicode commit and exact caret anchoring on Wayland, run{" "}
                <code className="code-inline">apps/desktop/gnome-shell/install.sh</code> and enable{" "}
                <code className="code-inline">ghost-desktop@heka.dev</code>.
              </Notice>
            )}

            <div className="onboarding__footer">
              <Button variant="ghost" onClick={() => setStep(1)}>
                Back
              </Button>
              <Button variant="primary" onClick={() => setStep(3)}>
                Continue to Sandbox
              </Button>
            </div>
          </Card>
        )}

        {step === 3 && (
          <Card padding="lg" className="onboarding__card">
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                <Sparkles size={18} aria-hidden />
                <strong>Step 3 — Live Interactive Sandbox</strong>
              </div>
              {dict.view && (
                <Badge tone="accent" dot>
                  {dictationTitle(dict.view)}
                </Badge>
              )}
            </div>

            <p className="settings-row__help">
              Click inside the box below, {keyView?.key ? `hold ${keyView.key}` : "hold your dictation key"} (or click
              Try dictating), and speak naturally.
            </p>

            <div className="sandbox-checklist">
              <div className={`sandbox-check${dictatedCheck ? " is-done" : ""}`} data-check="dictate">
                <div className="sandbox-check__left">
                  {dictatedCheck ? (
                    <CheckCircle2 size={18} className="sandbox-check__icon" aria-hidden />
                  ) : (
                    <Circle size={18} className="sandbox-check__icon" aria-hidden />
                  )}
                  <span>
                    Dictate a messy thought (e.g. “Um, send Alex the roadmap, wait actually Friday at 2pm”)
                  </span>
                </div>
                {dictatedCheck && (
                  <Badge tone="ok" size="sm">
                    Done
                  </Badge>
                )}
              </div>

              <div className={`sandbox-check${escapeCheck ? " is-done" : ""}`} data-check="escape">
                <div className="sandbox-check__left">
                  {escapeCheck ? (
                    <CheckCircle2 size={18} className="sandbox-check__icon" aria-hidden />
                  ) : (
                    <Circle size={18} className="sandbox-check__icon" aria-hidden />
                  )}
                  <span>Start dictating and press Escape mid-sentence to cancel</span>
                </div>
                {escapeCheck ? (
                  <Badge tone="ok" size="sm">
                    Done
                  </Badge>
                ) : (
                  <Button variant="ghost" size="sm" onClick={() => setEscapeCheck(true)}>
                    Skip
                  </Button>
                )}
              </div>
            </div>

            <Textarea
              aria-label="Live dictation sandbox"
              rows={5}
              value={sandboxText}
              onChange={(e) => setSandboxText(e.target.value)}
              placeholder="Click here and hold your dictation key to try Ghost live…"
            />

            <div className="onboarding__footer">
              <div style={{ display: "flex", gap: 8 }}>
                <Button variant="ghost" onClick={() => setStep(2)}>
                  Back
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  leadingIcon={<Mic size={14} />}
                  onClick={() => void client.toggleDictation().catch((e) => setError(errorText(e)))}
                >
                  {dict.view && (dict.view.scene === "listening" || dict.view.scene === "starting")
                    ? "Stop dictating"
                    : "Try dictating"}
                </Button>
              </div>
              <Button variant="primary" onClick={handleFinish}>
                Start using Ghost
              </Button>
            </div>
          </Card>
        )}
      </div>
    </div>
  );
}
