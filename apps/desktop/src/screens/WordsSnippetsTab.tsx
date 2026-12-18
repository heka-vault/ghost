/**
 * Words & Snippets tab:
 *   - Voice Snippets: deterministic trigger → multi-line expansion CRUD + enable switches + live preview box.
 *   - Personal Dictionary: custom names, jargon, and acronyms with optional sounds-like hints.
 */
import type { DictationSnippet, DictationTerm } from "@ghost/client-ts";
import { errorText, useGhost } from "@ghost/ui";
import { Pencil, Plus, Sparkles, Trash2, X } from "lucide-react";
import { type FormEvent, useCallback, useEffect, useMemo, useState } from "react";

import { previewSnippets } from "../app/snippetsPreview";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Field,
  Input,
  Notice,
  Section,
  Switch,
  Textarea,
  useToast,
} from "../ui";

export function WordsSnippetsTab() {
  const { client, connected } = useGhost();
  const toast = useToast();

  const [snippets, setSnippets] = useState<DictationSnippet[]>([]);
  const [dictionary, setDictionary] = useState<DictationTerm[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [savingSnippet, setSavingSnippet] = useState(false);
  const [savingTerm, setSavingTerm] = useState(false);

  // Add / Edit snippet form
  const [editingIndex, setEditingIndex] = useState<number | null>(null);
  const [trigger, setTrigger] = useState("");
  const [expansion, setExpansion] = useState("");

  // Live snippet preview
  const [previewInput, setPreviewInput] = useState("");

  // Personal dictionary form
  const [termInput, setTermInput] = useState("");
  const [soundsLikeInput, setSoundsLikeInput] = useState("");

  const load = useCallback(async () => {
    setError(null);
    try {
      const [snipRes, keyRes] = await Promise.all([
        client.dictationSnippets(),
        client.dictationKey(),
      ]);
      setSnippets(snipRes.snippets ?? []);
      setDictionary(keyRes.dictionary ?? []);
    } catch (e) {
      setError(errorText(e));
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [connected, load]);

  const persistSnippets = async (next: DictationSnippet[], successMessage: string) => {
    setSavingSnippet(true);
    setError(null);
    try {
      const res = await client.setDictationSnippets(next);
      setSnippets(res.snippets ?? next);
      toast({ title: successMessage, tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSavingSnippet(false);
    }
  };

  const handleSnippetSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const cleanTrigger = trigger.trim();
    const cleanExpansion = expansion.trim();
    if (!cleanTrigger || !cleanExpansion) return;

    if (editingIndex !== null) {
      const next = snippets.map((item, idx) =>
        idx === editingIndex
          ? { ...item, trigger: cleanTrigger, expansion }
          : item,
      );
      await persistSnippets(next, "Snippet updated");
      setEditingIndex(null);
    } else {
      const next: DictationSnippet[] = [
        ...snippets,
        { trigger: cleanTrigger, expansion, enabled: true },
      ];
      await persistSnippets(next, "Snippet added");
    }
    setTrigger("");
    setExpansion("");
  };

  const handleToggleSnippet = async (index: number, enabled: boolean) => {
    const next = snippets.map((item, idx) => (idx === index ? { ...item, enabled } : item));
    await persistSnippets(next, enabled ? "Snippet enabled" : "Snippet disabled");
  };

  const handleDeleteSnippet = async (index: number) => {
    const next = snippets.filter((_, idx) => idx !== index);
    if (editingIndex === index) {
      setEditingIndex(null);
      setTrigger("");
      setExpansion("");
    }
    await persistSnippets(next, "Snippet deleted");
  };

  const startEditSnippet = (index: number) => {
    const target = snippets[index];
    if (!target) return;
    setEditingIndex(index);
    setTrigger(target.trigger);
    setExpansion(target.expansion);
  };

  const cancelEditSnippet = () => {
    setEditingIndex(null);
    setTrigger("");
    setExpansion("");
  };

  const previewResult = useMemo(
    () => previewSnippets(previewInput, snippets),
    [previewInput, snippets],
  );

  const persistDictionary = async (next: DictationTerm[], successMessage: string) => {
    setSavingTerm(true);
    setError(null);
    try {
      const res = await client.setDictationKey({ dictionary: next });
      setDictionary(res.dictionary ?? next);
      toast({ title: successMessage, tone: "ok" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSavingTerm(false);
    }
  };

  const handleAddTerm = async (e: FormEvent) => {
    e.preventDefault();
    const term = termInput.trim();
    if (!term) return;
    const sounds_like = soundsLikeInput
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean)
      .slice(0, 5);
    const next: DictationTerm[] = [
      ...dictionary.filter((d) => d.term.toLowerCase() !== term.toLowerCase()),
      sounds_like.length > 0 ? { term, sounds_like } : { term },
    ];
    await persistDictionary(next, "Added to dictionary");
    setTermInput("");
    setSoundsLikeInput("");
  };

  const handleRemoveTerm = async (term: string) => {
    const next = dictionary.filter((d) => d.term !== term);
    await persistDictionary(next, "Removed from dictionary");
  };

  return (
    <div className="settings-stack">
      {error && (
        <Notice tone="danger" onDismiss={() => setError(null)}>
          {error}
        </Notice>
      )}

      <Section
        title="Voice Snippets"
        description="Deterministic trigger phrases expand instantly into single- or multi-line text with zero LLM latency."
      >
        <div className="settings-group">
          <Card>
            <form className="snippets-form" onSubmit={(e) => void handleSnippetSubmit(e)}>
              <Field label={editingIndex !== null ? "Edit trigger phrase" : "Trigger phrase"}>
                <Input
                  value={trigger}
                  onChange={(e) => setTrigger(e.target.value)}
                  placeholder="e.g. my calendar link, sign off"
                />
              </Field>
              <Field label="Expansion text">
                <Textarea
                  rows={3}
                  value={expansion}
                  onChange={(e) => setExpansion(e.target.value)}
                  placeholder={"e.g. Best regards,\nAlex"}
                />
              </Field>
              <div className="snippets-form__actions">
                {editingIndex !== null && (
                  <Button variant="ghost" size="sm" onClick={cancelEditSnippet}>
                    Cancel
                  </Button>
                )}
                <Button
                  type="submit"
                  variant="primary"
                  size="sm"
                  leadingIcon={<Plus size={14} aria-hidden />}
                  loading={savingSnippet}
                  disabled={!trigger.trim() || !expansion.trim()}
                >
                  {editingIndex !== null ? "Save snippet" : "Add snippet"}
                </Button>
              </div>
            </form>
          </Card>

          {snippets.length === 0 ? (
            <Card>
              <EmptyState
                size="compact"
                title="No voice snippets yet"
                description="Add a trigger phrase above so saying it expands automatically."
              />
            </Card>
          ) : (
            <Card list>
              {snippets.map((snippet, index) => (
                <div key={snippet.id ?? `${snippet.trigger}-${index}`} className="snippet-row">
                  <div className="snippet-row__main">
                    <span className="snippet-row__trigger">“{snippet.trigger}”</span>
                    <pre className="snippet-row__expansion">{snippet.expansion}</pre>
                  </div>
                  <div className="snippet-row__actions">
                    <Switch
                      size="sm"
                      checked={snippet.enabled ?? true}
                      disabled={savingSnippet}
                      aria-label={`Enable snippet ${snippet.trigger}`}
                      onChange={(checked) => void handleToggleSnippet(index, checked)}
                    />
                    <Button
                      size="sm"
                      variant="ghost"
                      leadingIcon={<Pencil size={13} aria-hidden />}
                      aria-label={`Edit snippet ${snippet.trigger}`}
                      onClick={() => startEditSnippet(index)}
                    >
                      Edit
                    </Button>
                    <Button
                      size="sm"
                      variant="danger-ghost"
                      leadingIcon={<Trash2 size={13} aria-hidden />}
                      aria-label={`Delete snippet ${snippet.trigger}`}
                      onClick={() => void handleDeleteSnippet(index)}
                    >
                      Delete
                    </Button>
                  </div>
                </div>
              ))}
            </Card>
          )}

          <Card>
            <Field
              label={
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  <Sparkles size={14} aria-hidden /> Test snippet expansion
                </span>
              }
              help="Type a sample dictated sentence to preview deterministic trigger expansion locally."
            >
              <Input
                aria-label="Test snippet expansion"
                value={previewInput}
                onChange={(e) => setPreviewInput(e.target.value)}
                placeholder="Type a sentence containing one of your triggers…"
              />
            </Field>
            {previewInput && (
              <div style={{ marginTop: 10 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <span style={{ fontSize: 12, color: "var(--text-3)" }}>Preview output:</span>
                  {previewResult.applied.length > 0 ? (
                    previewResult.applied.map((t) => (
                      <Badge key={t} tone="ok" size="sm">
                        Matched: {t}
                      </Badge>
                    ))
                  ) : (
                    <Badge tone="muted" size="sm">
                      No triggers matched
                    </Badge>
                  )}
                </div>
                <div className="snippet-preview__output" data-testid="snippet-preview-output">
                  {previewResult.text}
                </div>
              </div>
            )}
          </Card>
        </div>
      </Section>

      <Section
        title="Personal Dictionary"
        description="Teach Ghost custom names, acronyms, and project terms (up to 200 terms) so Tidy spells them right."
      >
        <Card className="settings-group">
          <form className="dict-add" onSubmit={(e) => void handleAddTerm(e)}>
            <Field label="Word or name">
              <Input
                value={termInput}
                onChange={(e) => setTermInput(e.target.value)}
                placeholder="e.g. Parakeet, Ghostd, Kubernetes"
              />
            </Field>
            <Field label="Sounds like" optional>
              <Input
                value={soundsLikeInput}
                onChange={(e) => setSoundsLikeInput(e.target.value)}
                placeholder="e.g. para keet, ghost dee"
              />
            </Field>
            <Button
              type="submit"
              variant="primary"
              loading={savingTerm}
              disabled={!termInput.trim()}
            >
              Add word
            </Button>
          </form>

          {dictionary.length === 0 ? (
            <p className="settings-row__help">No custom words added yet.</p>
          ) : (
            <div className="dict-chips">
              {dictionary.map((item) => (
                <span key={item.term} className="dict-chip">
                  <strong>{item.term}</strong>
                  {item.sounds_like && item.sounds_like.length > 0 && (
                    <span className="dict-chip__alias">({item.sounds_like.join(", ")})</span>
                  )}
                  <button
                    type="button"
                    className="dict-chip__remove"
                    aria-label={`Remove ${item.term}`}
                    onClick={() => void handleRemoveTerm(item.term)}
                  >
                    <X size={12} aria-hidden />
                  </button>
                </span>
              ))}
            </div>
          )}
        </Card>
      </Section>
    </div>
  );
}
