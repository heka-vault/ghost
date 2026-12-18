import type { DictationKeyView, SpeechModelsView } from "@ghost/client-ts";
import { phaseOf, phaseText, useGhost, versionLine } from "@ghost/ui";
import { useCallback, useEffect, useState } from "react";

import { dictationSentence, dictationTitle, useDictation } from "../app/dictation";
import { Badge, Button, Card, Page, Switch } from "../ui";

/**
 * Minimal dictation-only companion shell (Phase 1 baseline; Phase 3 builds the full
 * Flow Companion UI + Interactive Sandbox Onboarding).
 */
export function DictationHome() {
  const { client, status, connected } = useGhost();
  const dict = useDictation();
  const [keyView, setKeyView] = useState<DictationKeyView | null>(null);
  const [models, setModels] = useState<SpeechModelsView | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const [k, m] = await Promise.all([client.dictationKey(), client.speechModels()]);
      setKeyView(k);
      setModels(m);
    } catch {
      // Daemon starting or offline.
    }
  }, [client]);

  useEffect(() => {
    if (!connected) return;
    void refresh();
  }, [connected, status?.models_ready, refresh]);

  const toggleKey = async (on: boolean) => {
    setBusy(true);
    try {
      setKeyView(await client.setDictationKey({ on }));
    } finally {
      setBusy(false);
    }
  };

  const fetchModels = async () => {
    setBusy(true);
    try {
      setModels(await client.fetchSpeechModels());
    } finally {
      setBusy(false);
    }
  };

  const phase = phaseOf(status, connected);

  return (
    <Page
      width="narrow"
      title="Ghost Dictation"
      description={versionLine(status) || "Local speech-to-text for Linux"}
      actions={
        <Badge tone={phase === "ready" ? "ok" : phase === "recording" ? "accent" : "muted"}>
          {phaseText(phase)}
        </Badge>
      }
    >

      <Card>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 16 }}>
          <div>
            <strong>Dictation shortcut</strong>
            <div style={{ opacity: 0.75, fontSize: 13 }}>
              {keyView?.key ? `Hold or tap ${keyView.key} to dictate` : "Bind a global shortcut to dictate into any app"}
            </div>
          </div>
          <Switch
            checked={Boolean(keyView?.on)}
            disabled={!connected || busy}
            onChange={toggleKey}
            label="Enable dictation key"
          />
        </div>
      </Card>

      {models && !models.ready && (
        <Card>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 16 }}>
            <div>
              <strong>Parakeet speech model</strong>
              <div style={{ opacity: 0.75, fontSize: 13 }}>
                {models.fetch.state === "fetching"
                  ? `Downloading ${models.fetch.file ?? "model"}…`
                  : `${models.missing.length} file(s) required for local dictation`}
              </div>
            </div>
            <Button
              variant="primary"
              disabled={busy || models.fetch.state === "fetching"}
              onClick={fetchModels}
            >
              Download model
            </Button>
          </div>
        </Card>
      )}

      {dict.view && (
        <Card>
          <strong>{dictationTitle(dict.view)}</strong>
          {dict.view.text && <p style={{ marginTop: 8 }}>{dict.view.text}</p>}
          {dictationSentence(dict.view) && (
            <p style={{ marginTop: 6, opacity: 0.75 }}>{dictationSentence(dict.view)}</p>
          )}
        </Card>
      )}
    </Page>
  );
}
