/**
 * Owner: settings. Settings › General › Linked T3 thread (ADR 0081, M5): shows Ghost's single
 * stored T3 Code thread destination and its live verification state, lets the operator enter
 * an explicit workspace folder path or T3 project ID to list candidate threads, and supports
 * explicit link/switch and unlink.
 *
 * Privacy and control boundaries:
 * - Mounted only on Settings › General (never loaded on startup or other screens).
 * - Never auto-enumerates projects or threads; candidate choices load only on operator action.
 * - Never auto-selects a thread, never sends commands, and never persists titles or paths in
 *   browser storage.
 * - Preserves the current stored destination on any load, list, link, or unlink error.
 */
import type { ThreadChoiceView, ThreadLinkChoicesRequest } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { useCallback, useEffect, useReducer, useRef, useState, type FormEvent } from "react";

import { Link } from "../../app/router";
import {
  Badge,
  Button,
  Card,
  Disclosure,
  Field,
  Input,
  ListRow,
  Notice,
  Section,
  Spinner,
  errorText,
  formatDateTime,
  useLive,
  useToast,
} from "../../ui";
import { SECTION_TITLE, sectionDomId } from "./model";
import {
  INITIAL_THREAD_LINK_STATE,
  type ThreadLinkUiState,
  choiceAction,
  choiceStatusLabel,
  linkSummary,
  parseProjectSelector,
  threadLinkReducer,
  threadTitle,
} from "./threadLink";

const PROJECT_INPUT_ID = "set-thread-link-project";

function safeDateTime(raw: string | null | undefined): string | null {
  if (!raw) return null;
  return Number.isFinite(Date.parse(raw)) ? formatDateTime(raw) : null;
}

export interface ThreadLinkCardProps {
  state: ThreadLinkUiState;
  online: boolean;
  projectInput: string;
  inputError: string | null;
  onProjectInputChange: (value: string) => void;
  onRefresh: () => void;
  onSubmitProject: (e: FormEvent) => void;
  onBrowseLinkedProject: () => void;
  onSelectChoice: (choice: ThreadChoiceView) => void;
  onUnlink: () => void;
  onDismissActionError: () => void;
}

/**
 * Pure presentational view of the Settings › General › Linked T3 thread section.
 * Split from `ThreadLinkSection` so SSR/markup tests can verify every state and control.
 */
export function ThreadLinkCard({
  state,
  online,
  projectInput,
  inputError,
  onProjectInputChange,
  onRefresh,
  onSubmitProject,
  onBrowseLinkedProject,
  onSelectChoice,
  onUnlink,
  onDismissActionError,
}: ThreadLinkCardProps) {
  const { view, loading, loadError, choices, choicesLoading, choicesError, linkingThreadId, unlinking, actionError } = state;
  const mutating = linkingThreadId !== null || unlinking;
  const summary = view ? linkSummary(view) : null;
  const linkedAt = safeDateTime(view?.link?.linked_at);

  return (
    <Section
      id={sectionDomId("thread-link")}
      title={SECTION_TITLE["thread-link"]}
      description="Choose the single T3 Code thread Ghost links to. Ghost never picks or switches a thread on its own."
      className="set-section"
    >
      <div className="stack gap-3">
        {loadError && (
          <Notice
            tone="danger"
            title="Couldn’t check the linked T3 thread"
            action={
              <Button size="sm" variant="secondary" disabled={!online || loading} onClick={onRefresh}>
                Try again
              </Button>
            }
          >
            {loadError}
          </Notice>
        )}

        {actionError && (
          <Notice tone="danger" title="Couldn’t update the linked thread" onDismiss={onDismissActionError}>
            {actionError}
          </Notice>
        )}

        <Card list>
          {loading && !view ? (
            <ListRow
              title="Checking linked T3 thread…"
              description="Verifying the saved destination without reading thread messages."
              trailing={<Spinner size={16} />}
            />
          ) : view && summary ? (
            <>
              <ListRow
                align="start"
                title={summary.headline}
                description={linkedAt ? `${summary.description} Linked ${linkedAt}.` : summary.description}
                meta={
                  <Badge size="sm" tone={summary.badgeTone} dot={summary.badgeDot}>
                    {summary.badgeLabel}
                  </Badge>
                }
                trailing={
                  <span className="set-row-actions">
                    <Button size="sm" variant="ghost" loading={loading} disabled={!online || mutating} onClick={onRefresh}>
                      Verify
                    </Button>
                    {summary.canUnlink && (
                      <Button size="sm" variant="danger-ghost" loading={unlinking} disabled={!online || mutating || loading} onClick={onUnlink}>
                        Unlink
                      </Button>
                    )}
                  </span>
                }
              />

              {view.state === "ready" && (
                <p className="set-row">
                  To use voice commands, set <Link to="/settings/developer/experimental">Commands to T3 Code</Link> to <strong>t3</strong> and restart Ghost.
                </p>
              )}

              {summary.problem && (
                <div className="set-row">
                  <Notice tone={summary.problemTone} title="Saved link needs attention">
                    {summary.problem} Ghost kept your saved link until you switch to another thread or unlink it.
                  </Notice>
                </div>
              )}

              {view.link && (
                <div className="set-devices">
                  <Disclosure summary="Destination details">
                    <p className="set-details-line">
                      Environment: <span className="set-value is-mono">{view.link.environment_id}</span>
                    </p>
                    <p className="set-details-line">
                      Project ID: <span className="set-value is-mono">{view.link.project_id}</span>
                    </p>
                    <p className="set-details-line">
                      Thread ID: <span className="set-value is-mono">{view.link.thread_id}</span>
                    </p>
                  </Disclosure>
                </div>
              )}
            </>
          ) : (
            <ListRow
              title="Linked thread status unavailable"
              description="Check that Ghost is running, then try again."
              trailing={
                <Button size="sm" variant="secondary" loading={loading} disabled={!online} onClick={onRefresh}>
                  Check again
                </Button>
              }
            />
          )}

          <div className="set-row">
            <form onSubmit={onSubmitProject} autoComplete="off" className="stack gap-3">
              <Field
                id={PROJECT_INPUT_ID}
                label="Project folder or ID"
                help="Enter a full workspace folder path (starting with /), or paste a T3 project ID. T3 Code doesn’t list projects automatically."
                error={inputError ?? undefined}
              >
                <div className="set-subs__code-row">
                  <Input
                    value={projectInput}
                    placeholder="/home/you/projects/my-app"
                    spellCheck={false}
                    disabled={!online || choicesLoading || mutating}
                    onChange={(e) => onProjectInputChange(e.target.value)}
                  />
                  <Button type="submit" size="sm" variant="secondary" loading={choicesLoading} disabled={!online || mutating}>
                    Load threads
                  </Button>
                </div>
              </Field>

              {summary?.canBrowseLinkedProject && (
                <div className="row gap-2">
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={!online || choicesLoading || mutating}
                    onClick={onBrowseLinkedProject}
                  >
                    List threads in linked project
                  </Button>
                </div>
              )}

              {choicesError && (
                <Notice tone="danger" title="Couldn’t list T3 threads">
                  {choicesError}
                </Notice>
              )}
            </form>
          </div>

          {choices && (
            <div className="set-row stack gap-2">
              <div className="row gap-2" style={{ justifyContent: "space-between", flexWrap: "wrap" }}>
                <span className="set-label">
                  Threads{" "}
                  <span className="set-count">
                    ({choices.choices.length})
                  </span>
                </span>
                {choices.project_id && (
                  <span className="set-detail" title="Canonical T3 project ID">
                    {choices.project_id}
                  </span>
                )}
              </div>

              {choices.choices.length === 0 ? (
                <p className="set-note" style={{ margin: 0 }}>
                  No linkable threads were found in this project.
                </p>
              ) : (
                <Card list>
                  <ul aria-label="T3 Code threads" style={{ listStyle: "none", margin: 0, padding: 0 }}>
                    {choices.choices.map((choice) => {
                      const title = threadTitle(choice.title);
                      const action = choiceAction(choice, view);
                      const updated = safeDateTime(choice.updated_at);
                      const details = [choiceStatusLabel(choice.status), updated ? `Updated ${updated}` : null]
                        .filter(Boolean)
                        .join(" · ");
                      return (
                        <li key={`${choice.environment_id}:${choice.project_id}:${choice.thread_id}`}>
                          <ListRow
                            density="compact"
                            selected={action.isLinked}
                            title={title}
                            description={details}
                            meta={
                              action.isLinked ? (
                                <Badge size="sm" tone="ok" dot>
                                  Linked
                                </Badge>
                              ) : choice.read_only ? (
                                <Badge size="sm" tone="warn">
                                  Read-only
                                </Badge>
                              ) : undefined
                            }
                            trailing={
                              action.selectable ? (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  loading={linkingThreadId === choice.thread_id}
                                  disabled={!online || mutating || loading || choicesLoading}
                                  aria-label={`${action.label === "Switch" ? "Switch to" : "Link"} ${title}`}
                                  onClick={() => onSelectChoice(choice)}
                                >
                                  {action.label}
                                </Button>
                              ) : undefined
                            }
                          />
                        </li>
                      );
                    })}
                  </ul>
                </Card>
              )}
            </div>
          )}
        </Card>
      </div>
    </Section>
  );
}

/**
 * Connected Settings › General section for Ghost's linked T3 Code thread.
 * Verifies the current stored destination only when the operator opens Settings › General
 * (or presses Verify), and lists candidate threads only on explicit operator request.
 */
export function ThreadLinkSection() {
  const { client } = useGhost();
  const { online } = useLive();
  const toast = useToast();

  const [state, dispatch] = useReducer(threadLinkReducer, INITIAL_THREAD_LINK_STATE);
  const [projectInput, setProjectInput] = useState("");
  const [inputError, setInputError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const loadSeqRef = useRef(0);
  const choicesSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refresh = useCallback(async () => {
    const seq = ++loadSeqRef.current;
    dispatch({ type: "load_start" });
    try {
      const next = await client.threadLink();
      if (!mountedRef.current || seq !== loadSeqRef.current) return;
      dispatch({ type: "load_ok", view: next });
    } catch (e) {
      if (!mountedRef.current || seq !== loadSeqRef.current) return;
      dispatch({ type: "load_err", error: errorText(e) });
    }
  }, [client]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const loadChoices = useCallback(
    async (request: ThreadLinkChoicesRequest) => {
      const seq = ++choicesSeqRef.current;
      dispatch({ type: "choices_start" });
      try {
        const next = await client.threadLinkChoices(request);
        if (!mountedRef.current || seq !== choicesSeqRef.current) return;
        dispatch({ type: "choices_ok", choices: next });
      } catch (e) {
        if (!mountedRef.current || seq !== choicesSeqRef.current) return;
        dispatch({ type: "choices_err", error: errorText(e) });
      }
    },
    [client],
  );

  const submitProject = (e: FormEvent) => {
    e.preventDefault();
    const parsed = parseProjectSelector(projectInput);
    if (!parsed.ok) {
      setInputError(parsed.error);
      return;
    }
    setInputError(null);
    void loadChoices(parsed.request);
  };

  const browseLinkedProject = () => {
    const projectId = state.view?.link?.project_id;
    if (!projectId) return;
    setInputError(null);
    setProjectInput(projectId);
    void loadChoices({ project_id: projectId });
  };

  const selectChoice = async (choice: ThreadChoiceView) => {
    const switching = !!state.view && state.view.state !== "unlinked";
    dispatch({ type: "link_start", threadId: choice.thread_id });
    try {
      const saved = await client.setThreadLink({
        environment_id: choice.environment_id,
        project_id: choice.project_id,
        thread_id: choice.thread_id,
      });
      if (!mountedRef.current) return;
      dispatch({ type: "link_ok", view: saved });
      toast({
        tone: "ok",
        title: switching ? "Switched linked T3 thread" : "Linked T3 thread",
        description: threadTitle(saved.title),
      });
    } catch (e) {
      if (!mountedRef.current) return;
      dispatch({ type: "link_err", error: errorText(e) });
    }
  };

  const unlink = async () => {
    dispatch({ type: "unlink_start" });
    try {
      await client.clearThreadLink();
      if (!mountedRef.current) return;
      dispatch({ type: "unlink_ok" });
      toast({ tone: "ok", title: "Unlinked T3 thread" });
    } catch (e) {
      if (!mountedRef.current) return;
      dispatch({ type: "unlink_err", error: errorText(e) });
    }
  };

  return (
    <ThreadLinkCard
      state={state}
      online={online}
      projectInput={projectInput}
      inputError={inputError}
      onProjectInputChange={(val) => {
        setProjectInput(val);
        ++choicesSeqRef.current;
        dispatch({ type: "project_changed" });
        if (inputError) setInputError(null);
      }}
      onRefresh={() => void refresh()}
      onSubmitProject={submitProject}
      onBrowseLinkedProject={browseLinkedProject}
      onSelectChoice={(choice) => void selectChoice(choice)}
      onUnlink={() => void unlink()}
      onDismissActionError={() => dispatch({ type: "clear_action_error" })}
    />
  );
}
