/**
 * History tab: searchable, text-only dictation feed (audio is never saved),
 * with quick retention selector, Clear all confirmation, Copy, inline Re-tidy, and Delete.
 */
import type { DeliveryKind, HistoryEntry, HistoryRetention, StyleBucket } from "@ghost/client-ts";
import { errorText, formatDateTime, relativeTime, useGhost } from "@ghost/ui";
import { Copy, RotateCw, Search, ShieldCheck, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { copyText } from "../app/clipboard";
import { isEnded, useDictation } from "../app/dictation";
import {
  Badge,
  Button,
  Card,
  ConfirmDialog,
  EmptyState,
  Input,
  Notice,
  Select,
  useToast,
} from "../ui";

const RETENTION_OPTIONS: { value: HistoryRetention; label: string }[] = [
  { value: "off", label: "Off (don't save)" },
  { value: "days7", label: "Keep 7 days" },
  { value: "days30", label: "Keep 30 days" },
  { value: "forever", label: "Keep forever" },
];

const RETIDY_PRESETS: { level: number; label: string }[] = [
  { level: 0, label: "Raw" },
  { level: 15, label: "Code" },
  { level: 45, label: "Light" },
  { level: 75, label: "Polished" },
];

function deliveryMeta(kind: DeliveryKind): { label: string; tone: "ok" | "accent" | "warn" | "neutral" } {
  switch (kind) {
    case "input_method":
      return { label: "Native", tone: "ok" };
    case "typed":
      return { label: "Typed", tone: "accent" };
    case "clipboard":
      return { label: "Clipboard", tone: "warn" };
    case "failed":
      return { label: "Not inserted", tone: "neutral" };
  }
}

function bucketLabel(bucket: StyleBucket): string {
  switch (bucket) {
    case "code":
      return "Code";
    case "chat":
      return "Chat";
    case "writing":
      return "Writing";
    default:
      return "Default";
  }
}

export function HistoryTab() {
  const { client, connected } = useGhost();
  const dict = useDictation();
  const toast = useToast();

  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const [retention, setRetention] = useState<HistoryRetention>("days7");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [retidyingId, setRetidyingId] = useState<string | null>(null);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);

  const firstQuery = useRef(true);
  useEffect(() => {
    if (firstQuery.current) {
      firstQuery.current = false;
      setDebouncedQuery(query.trim());
      return;
    }
    const t = window.setTimeout(() => setDebouncedQuery(query.trim()), 200);
    return () => window.clearTimeout(t);
  }, [query]);

  const load = useCallback(
    async (q: string) => {
      setError(null);
      try {
        const res = await client.dictationHistory(q ? { q } : undefined);
        setEntries(res.entries);
        setRetention(res.retention);
      } catch (e) {
        setError(errorText(e));
      } finally {
        setLoading(false);
      }
    },
    [client],
  );

  useEffect(() => {
    void load(debouncedQuery);
  }, [connected, debouncedQuery, load]);

  // Auto-refresh when a live dictation finishes.
  const endedScene = dict.view && isEnded(dict.view.scene) ? `${dict.startedAt ?? 0}:${dict.view.scene}` : null;
  useEffect(() => {
    if (!endedScene) return;
    void load(debouncedQuery);
  }, [endedScene, debouncedQuery, load]);

  const handleRetentionChange = async (next: HistoryRetention) => {
    setRetention(next);
    try {
      await client.setDictationKey({ history_retention: next });
      await load(debouncedQuery);
      toast({ title: "History retention updated", tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    }
  };

  const handleCopy = async (entry: HistoryEntry) => {
    try {
      await copyText(entry.text);
      toast({ title: "Copied to clipboard", tone: "ok" });
    } catch (e) {
      toast({ title: "Copy failed", description: errorText(e), tone: "danger" });
    }
  };

  const handleRetidy = async (entry: HistoryEntry, level: number) => {
    setRetidyingId(entry.id);
    setError(null);
    try {
      const updated = await client.retidyDictationHistory(entry.id, level);
      setEntries((prev) => prev.map((item) => (item.id === entry.id ? updated : item)));
      toast({ title: `Re-tidied (${RETIDY_PRESETS.find((p) => p.level === level)?.label ?? level})`, tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setRetidyingId(null);
    }
  };

  const handleDelete = async (id: string) => {
    setDeletingId(id);
    setError(null);
    try {
      await client.deleteDictationHistoryEntry(id);
      setEntries((prev) => prev.filter((item) => item.id !== id));
      toast({ title: "Entry deleted", tone: "neutral" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setDeletingId(null);
    }
  };

  const handleClearAll = async () => {
    try {
      await client.clearDictationHistory();
      setEntries([]);
      setConfirmClear(false);
      toast({ title: "History cleared", tone: "ok" });
    } catch (e) {
      setError(errorText(e));
      setConfirmClear(false);
    }
  };

  return (
    <div className="settings-group">
      <div className="history-toolbar">
        <Input
          className="history-toolbar__search"
          type="search"
          aria-label="Search dictation history"
          leading={<Search size={14} aria-hidden />}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search dictated text or app…"
        />
        <Select
          aria-label="History retention"
          value={retention}
          options={RETENTION_OPTIONS}
          onChange={(e) => void handleRetentionChange(e.target.value as HistoryRetention)}
        />
        <Button
          variant="danger-ghost"
          size="md"
          disabled={entries.length === 0}
          onClick={() => setConfirmClear(true)}
        >
          Clear all
        </Button>
      </div>

      <div className="history-toolbar__meta">
        <Badge tone="ok" icon={<ShieldCheck size={12} aria-hidden />}>
          Text only — audio is never saved
        </Badge>
        <span className="history-entry__time t-num">
          {entries.length} {entries.length === 1 ? "entry" : "entries"}
        </span>
      </div>

      {error && (
        <Notice tone="danger" onDismiss={() => setError(null)}>
          {error}
        </Notice>
      )}

      {!loading && entries.length === 0 ? (
        <Card>
          <EmptyState
            title={
              debouncedQuery
                ? "No matching dictations"
                : retention === "off"
                  ? "History is turned off"
                  : "No dictations yet"
            }
            description={
              debouncedQuery
                ? `Nothing in your history matched “${debouncedQuery}”.`
                : retention === "off"
                  ? "Choose a retention window above if you want Ghost to keep recent text-only entries."
                  : "Hold your dictation shortcut anywhere and your text-only history will appear here."
            }
          />
        </Card>
      ) : (
        <div className="history-list">
          {entries.map((entry) => {
            const delivery = deliveryMeta(entry.delivered_via);
            const busyRetidy = retidyingId === entry.id;
            const busyDelete = deletingId === entry.id;
            return (
              <Card key={entry.id} className="history-entry">
                <p className="history-entry__text">{entry.text}</p>
                <div className="history-entry__meta">
                  <div className="history-entry__tags">
                    <span className="history-entry__time" title={formatDateTime(entry.created_at)}>
                      {relativeTime(entry.created_at) || formatDateTime(entry.created_at)}
                    </span>
                    {entry.app_id && (
                      <Badge variant="outline" size="sm" mono>
                        {entry.app_id}
                      </Badge>
                    )}
                    <Badge tone="neutral" size="sm">
                      {bucketLabel(entry.style_bucket)}
                    </Badge>
                    <Badge tone={delivery.tone} size="sm">
                      {delivery.label}
                    </Badge>
                    {entry.snippets_applied && entry.snippets_applied.length > 0 && (
                      <Badge tone="accent" size="sm">
                        {entry.snippets_applied.length} snippet
                        {entry.snippets_applied.length === 1 ? "" : "s"}
                      </Badge>
                    )}
                  </div>

                  <div className="history-entry__actions">
                    <div className="history-retidy" role="group" aria-label={`Re-tidy ${entry.id}`}>
                      <span className="history-retidy__label">
                        <RotateCw size={11} aria-hidden /> Re-tidy
                      </span>
                      {RETIDY_PRESETS.map((preset) => (
                        <Button
                          key={preset.level}
                          size="sm"
                          variant={entry.tidy_level === preset.level ? "secondary" : "ghost"}
                          loading={busyRetidy && entry.tidy_level !== preset.level ? false : false}
                          disabled={busyRetidy || busyDelete}
                          onClick={() => void handleRetidy(entry, preset.level)}
                        >
                          {preset.label}
                        </Button>
                      ))}
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      leadingIcon={<Copy size={13} aria-hidden />}
                      onClick={() => void handleCopy(entry)}
                    >
                      Copy
                    </Button>
                    <Button
                      size="sm"
                      variant="danger-ghost"
                      leadingIcon={<Trash2 size={13} aria-hidden />}
                      loading={busyDelete}
                      aria-label={`Delete entry ${entry.id}`}
                      onClick={() => void handleDelete(entry.id)}
                    >
                      Delete
                    </Button>
                  </div>
                </div>
              </Card>
            );
          })}
        </div>
      )}

      <ConfirmDialog
        open={confirmClear}
        title="Clear all dictation history?"
        description="This permanently removes all saved dictation entries from this computer."
        confirmLabel="Clear all"
        tone="danger"
        onConfirm={handleClearAll}
        onCancel={() => setConfirmClear(false)}
      />
    </div>
  );
}
