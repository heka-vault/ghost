/**
 * Settings tab:
 *   - Dictation & Delivery (key, typing, escape, into, clipboard policy, floating bubble)
 *   - Microphone (device picker + live audio level meter while listening)
 *   - Tidy & Per-App Styles (provider off/subscription/openrouter, OpenRouter write-only vault key,
 *     default level slider, per-app style buckets + app_id overrides)
 *   - Privacy & App (history retention, Parakeet models, GNOME Shell helper tip, error reports,
 *     software updates, Run setup again, Uninstall)
 */
import type {
  ClipboardMode,
  DevicesView,
  DictationInto,
  DictationKeyBody,
  DictationKeyView,
  HistoryRetention,
  PasswordsView,
  PerAppStyles,
  ReportsView,
  SpeechModelsView,
  StyleBucket,
  TidySource,
  UninstallView,
} from "@ghost/client-ts";
import { errorText, useGhost } from "@ghost/ui";
import { KeyRound, Mic, Plus, RefreshCw, Trash2 } from "lucide-react";
import { type FormEvent, useCallback, useEffect, useState } from "react";

import { useDictation } from "../app/dictation";
import { bubbleEnabled, useFloating } from "../app/floating";
import { type LeftoverKind, removeGhostAndQuit } from "../app/uninstall";
import {
  availableLine,
  cancelUpdate,
  checkForUpdate,
  installUpdate,
  setUpdateCheck,
  useUpdate,
} from "../app/update";
import {
  Badge,
  Button,
  Card,
  Checkbox,
  Dialog,
  Input,
  Kbd,
  Notice,
  Progress,
  Section,
  SegmentedControl,
  Select,
  Slider,
  Switch,
  useToast,
} from "../ui";

const OPENROUTER_KEY_NAME = "OPENROUTER_API_KEY";

const DEFAULT_STYLES: PerAppStyles = {
  enabled: true,
  code_level: 15,
  chat_level: 45,
  writing_level: 75,
  overrides: [],
};

const RETENTION_OPTIONS: { value: HistoryRetention; label: string }[] = [
  { value: "off", label: "Off (don't save)" },
  { value: "days7", label: "7 days" },
  { value: "days30", label: "30 days" },
  { value: "forever", label: "Forever" },
];

const BUCKET_OPTIONS: { value: StyleBucket; label: string }[] = [
  { value: "code", label: "Code" },
  { value: "chat", label: "Chat" },
  { value: "writing", label: "Writing" },
  { value: "default", label: "Default" },
];

function tidyLevelLabel(level: number): string {
  if (level <= 0) return "0 · Raw";
  if (level < 40) return `${level} · Fix`;
  if (level < 70) return `${level} · Clean`;
  if (level < 90) return `${level} · Polish`;
  return `${level} · Rewrite`;
}

function statusBadge(state: string): { label: string; tone: "ok" | "warn" | "bad" | "muted" } {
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

export interface SettingsTabProps {
  onRunSetup: () => void;
  onKeyViewChange?: (view: DictationKeyView) => void;
}

export function SettingsTab({ onRunSetup, onKeyViewChange }: SettingsTabProps) {
  const { client, connected, status, dictation: dictationLive } = useGhost();
  const dict = useDictation();
  const floating = useFloating();
  const toast = useToast();
  const [updateView, setUpdateView] = useUpdate(status?.version ?? "");

  const [keyView, setKeyView] = useState<DictationKeyView | null>(null);
  const [devices, setDevices] = useState<DevicesView | null>(null);
  const [styles, setStyles] = useState<PerAppStyles>(DEFAULT_STYLES);
  const [models, setModels] = useState<SpeechModelsView | null>(null);
  const [passwords, setPasswords] = useState<PasswordsView | null>(null);
  const [reports, setReports] = useState<ReportsView | null>(null);
  const [uninstall, setUninstall] = useState<UninstallView | null>(null);
  const [uninstallOpen, setUninstallOpen] = useState(false);
  const [selectedKinds, setSelectedKinds] = useState<Set<LeftoverKind>>(new Set());

  const [openrouterDraft, setOpenrouterDraft] = useState("");
  const [overrideAppId, setOverrideAppId] = useState("");
  const [overrideBucket, setOverrideBucket] = useState<StyleBucket>("code");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [micLevel, setMicLevel] = useState(0);

  const loadAll = useCallback(async () => {
    setError(null);
    const results = await Promise.allSettled([
      client.dictationKey(),
      client.audioDevices(),
      client.dictationStyles(),
      client.speechModels(),
      client.passwords(),
      client.reports(),
    ]);
    if (results[0].status === "fulfilled") {
      setKeyView(results[0].value);
      onKeyViewChange?.(results[0].value);
    }
    if (results[1].status === "fulfilled") setDevices(results[1].value);
    if (results[2].status === "fulfilled") setStyles(results[2].value);
    if (results[3].status === "fulfilled") setModels(results[3].value);
    if (results[4].status === "fulfilled") setPasswords(results[4].value);
    if (results[5].status === "fulfilled") setReports(results[5].value);
  }, [client, onKeyViewChange]);

  useEffect(() => {
    void loadAll();
  }, [connected, status?.models_ready, loadAll]);

  // Live audio level meter while listening.
  useEffect(() => {
    if (!dict.view || dict.view.scene !== "listening") {
      setMicLevel(0);
      return;
    }
    let raf = 0;
    const tick = () => {
      setMicLevel(dictationLive.level().level);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [dict.view?.scene, dictationLive]);

  const updateKey = async (patch: DictationKeyBody, message?: string) => {
    setBusy("key");
    setError(null);
    try {
      const next = await client.setDictationKey(patch);
      setKeyView(next);
      onKeyViewChange?.(next);
      if (message) toast({ title: message, tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const runKeyAction = async (name: string, fn: () => Promise<DictationKeyView>) => {
    setBusy(name);
    setError(null);
    try {
      const next = await fn();
      setKeyView(next);
      onKeyViewChange?.(next);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleMicChange = async (value: string) => {
    setBusy("mic");
    setError(null);
    try {
      const next = await client.setAudioInput(value === "" ? null : value);
      setDevices(next);
      toast({ title: "Microphone updated", tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const updateStyles = async (next: PerAppStyles) => {
    setStyles(next);
    setError(null);
    try {
      const saved = await client.setDictationStyles(next);
      setStyles(saved);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const handleAddOverride = async (e: FormEvent) => {
    e.preventDefault();
    const app_id = overrideAppId.trim();
    if (!app_id) return;
    const overrides = [
      ...styles.overrides.filter((o) => o.app_id.toLowerCase() !== app_id.toLowerCase()),
      { app_id, bucket: overrideBucket },
    ];
    await updateStyles({ ...styles, overrides });
    setOverrideAppId("");
    toast({ title: `Mapped ${app_id}`, tone: "ok" });
  };

  const handleRemoveOverride = async (app_id: string) => {
    const overrides = styles.overrides.filter((o) => o.app_id !== app_id);
    await updateStyles({ ...styles, overrides });
  };

  const handleSaveOpenRouterKey = async (e: FormEvent) => {
    e.preventDefault();
    const value = openrouterDraft.trim();
    if (!value) return;
    setBusy("vault");
    setError(null);
    try {
      await client.setPassword(OPENROUTER_KEY_NAME, value);
      setOpenrouterDraft("");
      const [pw, kv] = await Promise.all([client.passwords(), client.dictationKey()]);
      setPasswords(pw);
      setKeyView(kv);
      onKeyViewChange?.(kv);
      toast({ title: "OpenRouter key saved to encrypted vault", tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleDeleteOpenRouterKey = async () => {
    setBusy("vault");
    setError(null);
    try {
      await client.deletePassword(OPENROUTER_KEY_NAME);
      const [pw, kv] = await Promise.all([client.passwords(), client.dictationKey()]);
      setPasswords(pw);
      setKeyView(kv);
      onKeyViewChange?.(kv);
      toast({ title: "OpenRouter key removed", tone: "neutral" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleUnlockVault = async () => {
    setBusy("vault");
    setError(null);
    try {
      await client.unlockPasswords();
      setPasswords(await client.passwords());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleReportsToggle = async (send: boolean) => {
    setBusy("reports");
    setError(null);
    try {
      setReports(await client.setReports(send));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleFetchModels = async () => {
    setBusy("models");
    setError(null);
    try {
      setModels(await client.fetchSpeechModels());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleOpenUninstall = async () => {
    setBusy("uninstall");
    setError(null);
    try {
      const view = await client.uninstallView();
      setUninstall(view);
      const defaults = new Set<LeftoverKind>(
        view.categories
          .filter((c) => !c.persons && c.items.length > 0)
          .map((c) => c.id as LeftoverKind),
      );
      setSelectedKinds(defaults);
      setUninstallOpen(true);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const handleConfirmUninstall = async () => {
    setBusy("uninstall-go");
    try {
      await removeGhostAndQuit(Array.from(selectedKinds));
      setUninstallOpen(false);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const openrouterInfo = passwords?.passwords.find((p) => p.name === OPENROUTER_KEY_NAME);
  const openrouterSet = Boolean(openrouterInfo?.set || keyView?.openrouter);
  const bubbleSupported = floating.status ? floating.status.support.kind !== "no" : true;
  const bubbleOn = floating.status ? bubbleEnabled(floating.status.settings) : true;
  const typingBadge = statusBadge(keyView?.typing ?? "unknown");
  const escapeBadge = statusBadge(keyView?.escape ?? "unknown");

  const micOptions = [
    { value: "", label: "System default" },
    ...(devices?.inputs ?? []).map((d) => ({
      value: d.name,
      label: d.is_default ? `${d.description || d.name} (default)` : d.description || d.name,
    })),
  ];

  const updateNotice = availableLine(updateView);

  return (
    <div className="settings-stack">
      {error && (
        <Notice tone="danger" onDismiss={() => setError(null)}>
          {error}
        </Notice>
      )}

      {/* -------------------------------------------------- Dictation & Delivery */}
      <Section title="Dictation & Delivery">
        <Card list>
          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <span>Enable dictation key</span>
                {keyView?.key && <Kbd>{keyView.key}</Kbd>}
                {keyView?.on && keyView.state !== "ready" && (
                  <Badge tone={statusBadge(keyView.state).tone} size="sm">
                    {statusBadge(keyView.state).label}
                  </Badge>
                )}
              </div>
              <p className="settings-row__help">
                Hold or tap one global key to start and stop local dictation in any app.
              </p>
            </div>
            <div className="settings-row__control">
              {keyView?.on && keyView.state === "ready" && (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={busy === "change-key"}
                  onClick={() => void runKeyAction("change-key", () => client.changeDictationKey())}
                >
                  Change key
                </Button>
              )}
              {keyView?.on && keyView.state !== "ready" && (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={busy === "key"}
                  onClick={() => void updateKey({ on: true })}
                >
                  Retry
                </Button>
              )}
              <Switch
                checked={Boolean(keyView?.on)}
                disabled={busy === "key"}
                aria-label="Enable dictation key"
                onChange={(on) => void updateKey({ on })}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <span>Auto-typing permission</span>
                <Badge tone={typingBadge.tone} size="sm">
                  {typingBadge.label}
                </Badge>
              </div>
              <p className="settings-row__help">
                Grants Ghost Wayland keyboard typing via GNOME Remote Desktop portal.
              </p>
            </div>
            <div className="settings-row__control">
              <Button
                size="sm"
                variant="secondary"
                loading={busy === "typing"}
                onClick={() => void runKeyAction("typing", () => client.allowDictationTyping())}
              >
                Allow typing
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
                Press Escape while dictating to drop words without typing them.
              </p>
            </div>
            <div className="settings-row__control">
              <Button
                size="sm"
                variant="secondary"
                loading={busy === "escape"}
                onClick={() => void runKeyAction("escape", () => client.allowDictationEscape())}
              >
                Allow Escape
              </Button>
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Dictate into</div>
              <p className="settings-row__help">
                Type directly at your active cursor or collect notes into Ghost’s private draft box.
              </p>
            </div>
            <div className="settings-row__control">
              <SegmentedControl<DictationInto>
                aria-label="Dictate into"
                size="sm"
                value={keyView?.into ?? "cursor"}
                options={[
                  { value: "cursor", label: "Focused app" },
                  { value: "ghost", label: "Ghost draft" },
                ]}
                onChange={(into) => void updateKey({ into })}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Clipboard policy</div>
              <p className="settings-row__help">
                Decide when finished dictation text is also copied to your clipboard.
              </p>
            </div>
            <div className="settings-row__control">
              <SegmentedControl<ClipboardMode>
                aria-label="Clipboard policy"
                size="sm"
                value={keyView?.clipboard_mode ?? "on_fallback"}
                options={[
                  { value: "on_fallback", label: "Copy on fallback" },
                  { value: "always", label: "Always copy" },
                  { value: "never", label: "Manual only" },
                ]}
                onChange={(clipboard_mode) => void updateKey({ clipboard_mode }, "Clipboard policy saved")}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Show floating bubble</div>
              <p className="settings-row__help">
                {floating.status && floating.status.support.kind === "no"
                  ? floating.status.support.why
                  : "Displays a click-through dictation pill beside your cursor while speaking."}
              </p>
            </div>
            <div className="settings-row__control">
              <Switch
                checked={bubbleOn}
                disabled={!bubbleSupported}
                aria-label="Show floating bubble"
                onChange={(next) => {
                  if (!floating.status) return;
                  void floating.set({ ...floating.status.settings, bubble: next });
                }}
              />
            </div>
          </div>
        </Card>
      </Section>

      {/* ------------------------------------------------------------ Microphone */}
      <Section title="Microphone">
        <Card list>
          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <Mic size={14} aria-hidden /> Input device
              </div>
              <p className="settings-row__help">
                PipeWire audio source used when capturing dictation.
              </p>
            </div>
            <div className="settings-row__control">
              <Select
                aria-label="Microphone device"
                value={devices?.current_input ?? ""}
                options={micOptions}
                disabled={busy === "mic"}
                onChange={(e) => void handleMicChange(e.target.value)}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Live input level</div>
              <p className="settings-row__help">
                {dict.view?.scene === "listening"
                  ? "Capturing audio from the selected microphone."
                  : "Start dictating to see live microphone input level."}
              </p>
            </div>
            <div className="settings-row__control">
              <div className="mic-meter" role="meter" aria-label="Microphone level" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(micLevel * 100)}>
                <div
                  className="mic-meter__fill"
                  style={{ transform: `scaleX(${Math.max(0.02, Math.min(1, micLevel))})` }}
                />
              </div>
            </div>
          </div>
        </Card>
      </Section>

      {/* -------------------------------------------------- Tidy & Per-App Styles */}
      <Section
        title="Tidy & Per-App Styles"
        description="Optional post-pass cleanup that removes fillers, fixes punctuation, and adapts tone per app."
      >
        <Card list>
          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <span>Tidy provider</span>
                {keyView?.tidy_with && (
                  <Badge tone="accent" size="sm">
                    {keyView.tidy_with}
                  </Badge>
                )}
              </div>
              <p className="settings-row__help">
                Choose local-only raw transcription or tidy with Claude Code or OpenRouter.
              </p>
            </div>
            <div className="settings-row__control">
              <SegmentedControl<TidySource>
                aria-label="Tidy provider"
                size="sm"
                value={keyView?.tidy_source ?? "off"}
                options={[
                  { value: "off", label: "Off" },
                  { value: "subscription", label: "Claude Code" },
                  { value: "openrouter", label: "OpenRouter" },
                ]}
                onChange={(tidy_source) => void updateKey({ tidy_source })}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <KeyRound size={14} aria-hidden />
                <span>OpenRouter API key</span>
                <Badge tone={openrouterSet ? "ok" : "muted"} size="sm">
                  {openrouterSet ? "Stored in vault" : "Not set"}
                </Badge>
              </div>
              <p className="settings-row__help">
                Write-only encrypted Secret Service vault. Keys are never displayed after saving.
              </p>
            </div>
            <div className="settings-row__control">
              {passwords?.vault.state === "locked" ? (
                <Button size="sm" variant="secondary" loading={busy === "vault"} onClick={() => void handleUnlockVault()}>
                  Unlock vault
                </Button>
              ) : (
                <form className="vault-form" onSubmit={(e) => void handleSaveOpenRouterKey(e)}>
                  <Input
                    type="password"
                    size="sm"
                    aria-label="OpenRouter API key"
                    value={openrouterDraft}
                    onChange={(e) => setOpenrouterDraft(e.target.value)}
                    placeholder={openrouterSet ? "Replace stored key…" : "sk-or-v1-…"}
                  />
                  <Button
                    type="submit"
                    size="sm"
                    variant="secondary"
                    loading={busy === "vault"}
                    disabled={!openrouterDraft.trim()}
                  >
                    Save key
                  </Button>
                  {openrouterSet && (
                    <Button
                      size="sm"
                      variant="danger-ghost"
                      disabled={busy === "vault"}
                      onClick={() => void handleDeleteOpenRouterKey()}
                    >
                      Remove
                    </Button>
                  )}
                </form>
              )}
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Default tidy level</div>
              <p className="settings-row__help">
                Controls how much Tidy edits your words when no app style bucket applies.
              </p>
            </div>
            <div className="settings-row__control" style={{ minWidth: 240 }}>
              <Slider
                aria-label="Default tidy level"
                min={0}
                max={100}
                step={5}
                value={keyView?.tidy_level ?? 45}
                format={tidyLevelLabel}
                readoutWidth={88}
                onChange={(tidy_level) => void updateKey({ tidy_level })}
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Per-app style buckets</div>
              <p className="settings-row__help">
                Automatically pick a tidy level based on the focused app (Code, Chat, Writing).
              </p>
            </div>
            <div className="settings-row__control">
              <Switch
                checked={styles.enabled}
                aria-label="Enable per-app style buckets"
                onChange={(enabled) => void updateStyles({ ...styles, enabled })}
              />
            </div>
          </div>

          {styles.enabled && (
            <>
              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">Code apps level</div>
                  <p className="settings-row__help">Terminals, IDEs, and editors.</p>
                </div>
                <div className="settings-row__control" style={{ minWidth: 240 }}>
                  <Slider
                    aria-label="Code style level"
                    min={0}
                    max={100}
                    step={5}
                    value={styles.code_level}
                    format={tidyLevelLabel}
                    readoutWidth={88}
                    onChange={(code_level) => void updateStyles({ ...styles, code_level })}
                  />
                </div>
              </div>

              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">Chat apps level</div>
                  <p className="settings-row__help">Slack, Discord, Element, and messaging apps.</p>
                </div>
                <div className="settings-row__control" style={{ minWidth: 240 }}>
                  <Slider
                    aria-label="Chat style level"
                    min={0}
                    max={100}
                    step={5}
                    value={styles.chat_level}
                    format={tidyLevelLabel}
                    readoutWidth={88}
                    onChange={(chat_level) => void updateStyles({ ...styles, chat_level })}
                  />
                </div>
              </div>

              <div className="settings-row">
                <div className="settings-row__info">
                  <div className="settings-row__title">Writing apps level</div>
                  <p className="settings-row__help">Email clients, docs, and note-taking apps.</p>
                </div>
                <div className="settings-row__control" style={{ minWidth: 240 }}>
                  <Slider
                    aria-label="Writing style level"
                    min={0}
                    max={100}
                    step={5}
                    value={styles.writing_level}
                    format={tidyLevelLabel}
                    readoutWidth={88}
                    onChange={(writing_level) => void updateStyles({ ...styles, writing_level })}
                  />
                </div>
              </div>

              {styles.overrides.map((ov) => (
                <div key={ov.app_id} className="settings-row">
                  <div className="settings-row__info">
                    <div className="settings-row__title">
                      <code className="code-inline">{ov.app_id}</code>
                      <Badge tone="neutral" size="sm">
                        {ov.bucket}
                      </Badge>
                    </div>
                  </div>
                  <div className="settings-row__control">
                    <Button
                      size="sm"
                      variant="danger-ghost"
                      leadingIcon={<Trash2 size={13} aria-hidden />}
                      aria-label={`Remove override ${ov.app_id}`}
                      onClick={() => void handleRemoveOverride(ov.app_id)}
                    >
                      Remove
                    </Button>
                  </div>
                </div>
              ))}

              <form className="override-add" onSubmit={(e) => void handleAddOverride(e)}>
                <Input
                  size="sm"
                  aria-label="Override app ID"
                  value={overrideAppId}
                  onChange={(e) => setOverrideAppId(e.target.value)}
                  placeholder="App ID (e.g. code, com.mitchellh.ghostty)"
                />
                <Select
                  size="sm"
                  aria-label="Override style bucket"
                  value={overrideBucket}
                  options={BUCKET_OPTIONS}
                  onChange={(e) => setOverrideBucket(e.target.value as StyleBucket)}
                />
                <Button
                  type="submit"
                  size="sm"
                  variant="secondary"
                  leadingIcon={<Plus size={13} aria-hidden />}
                  disabled={!overrideAppId.trim()}
                >
                  Add override
                </Button>
              </form>
            </>
          )}
        </Card>
      </Section>

      {/* --------------------------------------------------------- Privacy & App */}
      <Section title="Privacy & App">
        <Card list>
          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">History retention</div>
              <p className="settings-row__help">
                Text only (0600 JSON on disk). Audio is never saved.
              </p>
            </div>
            <div className="settings-row__control">
              <Select
                aria-label="Settings history retention"
                value={keyView?.history_retention ?? "days7"}
                options={RETENTION_OPTIONS}
                onChange={(e) =>
                  void updateKey(
                    { history_retention: e.target.value as HistoryRetention },
                    "Retention updated",
                  )
                }
              />
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <span>Parakeet speech model</span>
                {models?.ready ? (
                  <Badge tone="ok" size="sm">
                    Ready locally
                  </Badge>
                ) : models?.fetch.state === "fetching" ? (
                  <Badge tone="accent" size="sm">
                    Downloading…
                  </Badge>
                ) : (
                  <Badge tone="warn" size="sm">
                    Missing
                  </Badge>
                )}
              </div>
              <p className="settings-row__help">
                {models?.ready
                  ? `Installed in ${models.folder}`
                  : models?.fetch.state === "fetching"
                    ? `Downloading ${models.fetch.file ?? "model files"}…`
                    : "Download local Parakeet TDT 0.6B weights for offline dictation."}
              </p>
              {models?.fetch.state === "fetching" && (
                <div style={{ marginTop: 6, maxWidth: 260 }}>
                  <Progress
                    value={
                      models.fetch.total_bytes > 0
                        ? Math.round((models.fetch.done_bytes / models.fetch.total_bytes) * 100)
                        : undefined
                    }
                    label="Model download progress"
                  />
                </div>
              )}
            </div>
            {models && !models.ready && (
              <div className="settings-row__control">
                <Button
                  size="sm"
                  variant="secondary"
                  loading={busy === "models"}
                  disabled={models.fetch.state === "fetching"}
                  onClick={() => void handleFetchModels()}
                >
                  Download model
                </Button>
              </div>
            )}
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">
                <span>GNOME Shell helper</span>
                <Badge tone={floating.status?.helper ? "ok" : "muted"} size="sm">
                  {floating.status?.helper ? "Active" : "Optional"}
                </Badge>
              </div>
              <p className="settings-row__help">
                {floating.status?.helper
                  ? "Native UTF-8 commit, caret anchoring, and focused app detection are active."
                  : "Run apps/desktop/gnome-shell/install.sh for native Unicode commit and caret anchoring."}
              </p>
            </div>
          </div>

          {reports && (
            <div className="settings-row">
              <div className="settings-row__info">
                <div className="settings-row__title">Scrubbed error reports</div>
                <p className="settings-row__help">
                  Sends crash diagnostics only; dictated words and secrets are never included.
                </p>
              </div>
              <div className="settings-row__control">
                <Switch
                  checked={reports.send}
                  disabled={busy === "reports"}
                  aria-label="Send scrubbed error reports"
                  onChange={(send) => void handleReportsToggle(send)}
                />
              </div>
            </div>
          )}

          {updateView && (
            <div className="settings-row">
              <div className="settings-row__info">
                <div className="settings-row__title">
                  <span>Software updates</span>
                  <Badge tone={updateNotice ? "accent" : "neutral"} size="sm">
                    {updateNotice ?? `v${updateView.current}`}
                  </Badge>
                </div>
                <p className="settings-row__help">
                  {updateView.unavailable ??
                    (updateView.phase.state === "failed"
                      ? updateView.phase.error
                      : updateView.available
                        ? `Ghost ${updateView.available.version} is ready to install.`
                        : "Ghost is up to date.")}
                </p>
              </div>
              {!updateView.unavailable && (
                <div className="settings-row__control">
                  <Switch
                    size="sm"
                    checked={updateView.check}
                    aria-label="Check for updates automatically"
                    onChange={(on) => void setUpdateCheck(on).then(setUpdateView).catch((e) => setError(errorText(e)))}
                  />
                  {updateView.phase.state === "downloading" ? (
                    <Button size="sm" variant="ghost" onClick={() => void cancelUpdate()}>
                      Cancel
                    </Button>
                  ) : updateView.available ? (
                    <Button
                      size="sm"
                      variant="primary"
                      onClick={() => void installUpdate().then(setUpdateView).catch((e) => setError(errorText(e)))}
                    >
                      Update and restart
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="secondary"
                      leadingIcon={<RefreshCw size={13} aria-hidden />}
                      loading={updateView.phase.state === "checking"}
                      onClick={() => void checkForUpdate().then(setUpdateView).catch((e) => setError(errorText(e)))}
                    >
                      Check now
                    </Button>
                  )}
                </div>
              )}
            </div>
          )}

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Interactive setup</div>
              <p className="settings-row__help">
                Re-open the 3-step onboarding checklist and live dictation sandbox.
              </p>
            </div>
            <div className="settings-row__control">
              <Button size="sm" variant="secondary" onClick={onRunSetup}>
                Run setup again
              </Button>
            </div>
          </div>

          <div className="settings-row">
            <div className="settings-row__info">
              <div className="settings-row__title">Uninstall Ghost</div>
              <p className="settings-row__help">
                Review and remove local Ghost files, speech models, or vault entries cleanly.
              </p>
            </div>
            <div className="settings-row__control">
              <Button
                size="sm"
                variant="danger-ghost"
                loading={busy === "uninstall"}
                onClick={() => void handleOpenUninstall()}
              >
                Uninstall…
              </Button>
            </div>
          </div>
        </Card>
      </Section>

      <Dialog
        open={uninstallOpen}
        onClose={() => setUninstallOpen(false)}
        title="Uninstall Ghost"
        description="Choose what Ghost should remove before quitting. Personal data and vault items stay unchecked unless you choose them."
        size="md"
        footer={
          <>
            <Button variant="ghost" onClick={() => setUninstallOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              loading={busy === "uninstall-go"}
              disabled={selectedKinds.size === 0}
              onClick={() => void handleConfirmUninstall()}
            >
              Remove selected & quit
            </Button>
          </>
        }
      >
        <div className="settings-group">
          {uninstall?.categories
            .filter((c) => c.items.length > 0)
            .map((cat) => {
              const kind = cat.id as LeftoverKind;
              const checked = selectedKinds.has(kind);
              return (
                <Checkbox
                  key={cat.id}
                  checked={checked}
                  label={cat.title}
                  description={cat.warning ?? cat.sentence}
                  onChange={(on) => {
                    setSelectedKinds((prev) => {
                      const next = new Set(prev);
                      if (on) next.add(kind);
                      else next.delete(kind);
                      return next;
                    });
                  }}
                />
              );
            })}
          {uninstall?.finish && (
            <p className="settings-row__help">
              Final step after Ghost quits: <code className="code-inline">{uninstall.finish}</code>
            </p>
          )}
        </div>
      </Dialog>
    </div>
  );
}
