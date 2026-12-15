/** Connection, tools, usage and limits for one app. */
import { settingsPath } from "../../app/routes";
import { PasswordInPlace } from "../settings/Passwords";
import type { AppAction, AppView, ReachView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { ChevronLeft, ExternalLink, MoreHorizontal, RotateCw, SearchX } from "lucide-react";
import { useCallback, useEffect, useState } from "react";

import { Link, hrefFor, navigate } from "../../app/router";
import { Badge, Button, Card, Disclosure, EmptyState, IconButton, LineGlyph, Menu, Notice, Page, Section, Skeleton, SkeletonText, agentName, errorText, quoted, relativeTime, useLive } from "../../ui";
import { formatBytes } from "../../app/files";
import { useAppActions } from "./actions";
import { SignInCode } from "./ConnectDialog";
import { type OwnClientBody, OwnClientFields, emptyOwnClient, useOwnClient } from "./OwnClient";
import { useAppLimits } from "./AppLimits";
import { abilityOf, callsOf, latelyWords, limitsWords, twinsOf } from "./plain";
import { AppIcon } from "./AppIcon";
import { count, kindWords, sentence, stateWords, toolLabel } from "./model";

export function AppDetail({ name }: { name: string }) {
  const { client, appsVersion } = useGhost();
  const { online } = useLive();
  const [app, setApp] = useState<AppView | null>(null);
  const [missing, setMissing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setApp(await client.app(name));
      setLoadError(null);
    } catch (e) {
      if ((e as { status?: number }).status === 404) setMissing(true);
      else setLoadError(errorText(e));
    }
  }, [client, name]);

  useEffect(() => {
    void load();
  }, [load, appsVersion]);

  const actions = useAppActions({ onChanged: () => void load(), onDisconnected: () => navigate("/apps") });
  const limits = useAppLimits(app, setApp);

  if (missing) {
    return (
      <Page width="default" title="App not found" bare>
        <EmptyState
          size="page"
          icon={<SearchX />}
          title={`There’s no app called ${quoted(name)}`}
          description="It may have been disconnected, or the link has a typo."
          actions={<Button href={hrefFor("/apps")}>See all apps</Button>}
        />
      </Page>
    );
  }

  const title = app?.title ?? name;
  const state = app ? stateWords(app) : null;
  const changes = app?.actions.filter((a) => !a.reads) ?? [];
  const reads = app?.actions.filter((a) => a.reads) ?? [];
  const busy = actions.busy === name;
  const ability = abilityOf(app?.actions ?? []);
  const twins = useTwins(name);
  const { lately, calls } = useLately(name);

  return (
    <Page
      width="default"
      title={title}
      dock={limits.dock}
      leading={<AppIcon title={title} icon={app?.icon} size="lg" />}
      crumb={
        <Link to="/apps">
          <ChevronLeft size={14} aria-hidden />
          Apps
        </Link>
      }
      description={
        app && state ? (
          <span className="apps-meta">
            <Badge tone={state.tone} dot>
              {state.label}
            </Badge>
            <span>{kindWords(app.kind)}</span>
            <span aria-hidden>·</span>
            <span className="t-mono">{app.name}</span>
          </span>
        ) : (
          <Skeleton width={260} height={14} />
        )
      }
      actions={
        app && (
          <>
            {app.sign_in_url ? (
              <Button variant="secondary" leadingIcon={<ExternalLink />} onClick={() => void actions.reopen(app)}>
                Open sign-in page
              </Button>
            ) : app.state === "needs_sign_in" ? (
              <Button variant="primary" loading={busy} disabled={!online} onClick={() => void actions.signIn(app)}>
                Sign in again
              </Button>
            ) : app.state === "failed" || app.state === "stopped" ? (
              <Button variant="primary" leadingIcon={<RotateCw />} loading={busy} disabled={!online} onClick={() => void actions.signIn(app)}>
                Try again
              </Button>
            ) : null}
            <Menu
              align="end"
              trigger={<IconButton icon={<MoreHorizontal />} label={`More for ${title}`} />}
              items={[
                ...(app.kind === "sign_in" && app.state === "connected" ? [{ label: "Sign in again", onSelect: () => void actions.signIn(app), disabled: !online }] : []),
                { label: `Disconnect ${title}…`, danger: true, onSelect: () => void actions.disconnect(app), disabled: !online, reason: online ? undefined : "Ghost isn’t answering" },
              ]}
            />
          </>
        )
      }
    >
      {loadError && (
        <Notice tone="danger" title={app ? `Couldn’t refresh ${title}` : `Couldn’t load ${title}`} action={<Button size="sm" variant="secondary" onClick={() => void load()}>Try again</Button>} className="apps-notice">
          {sentence(loadError)}
        </Notice>
      )}
      {actions.problem && (
        <Notice tone="danger" title={actions.problem.title} onDismiss={actions.clearProblem} className="apps-notice">
          {actions.problem.text}
        </Notice>
      )}
      {!app ? (
        !loadError && <DetailSkeleton />
      ) : (
        <>
          <StateNotice app={app} onReopen={() => void actions.reopen(app)} />
          {app.kind === "sign_in" && app.sign_in_client && <OwnClientPanel app={app} busy={busy} online={online} onGive={(body) => actions.giveClient(app, body)} />}
          {twins.length > 0 && (
            <Notice tone="info" title={`One of ${twins.length + 1} ${app.title.replace(/\s*\(.*\)$/, "")} connections`} className="apps-notice">
              The others: {twins.map((t, i) => (
                <span key={t.name}>
                  {i > 0 && ", "}
                  <Link to={`/apps/${t.name}`}>{t.title}</Link>
                </span>
              ))}
              . Ghost names each to its model as a connection of its own, and when one can’t find something it looks in the other. {app.title} doesn’t say which account each is signed in to; the name you gave it is how Ghost tells them apart.
            </Notice>
          )}
          {app.state === "connected" && (
            <section className="apps-can" aria-label={`What Ghost can do with ${title}`}>
              <p className="apps-can__lead">
                {ability.reads.length + ability.changes.length === 0 ? `${title} offers no tools yet.` : `Ghost can ${ability.reads.length ? `look up ${count(ability.reads.length, "thing")}` : ""}${ability.reads.length && ability.changes.length ? " and " : ""}${ability.changes.length ? `change ${count(ability.changes.length, "thing")}` : ""} in ${title}.`}
              </p>
              {ability.readLine && <p className="apps-can__line">{ability.readLine}</p>}
              {ability.changeLine && <p className="apps-can__line">{ability.changeLine}</p>}
              <p className="apps-can__line apps-can__limits">{limitsWords(app.limits)}</p>
            </section>
          )}

          <Section
            id="apps-changes"
            title={
              <>
                Makes changes <span className="apps-count t-num">{changes.length}</span>
              </>
            }
            description="Changes run immediately and appear in the audit log."
          >
            {app.state !== "connected" ? (
              <NotYet title={title} />
            ) : changes.length === 0 ? (
              <p className="apps-none">{title} offers nothing that changes anything. Every tool is a read.</p>
            ) : (
              <Card list>
                {changes.map((a) => (
                  <ActionRow key={a.name} action={a} />
                ))}
              </Card>
            )}
          </Section>

          <Section
            id="apps-reads"
            title={
              <>
                Looks things up <span className="apps-count t-num">{reads.length}</span>
              </>
            }
            description={`Reads never change anything. ${title} marks these as read-only.`}
          >
            {app.state !== "connected" ? (
              <NotYet title={title} />
            ) : reads.length === 0 ? (
              <p className="apps-none">{title} marks none of its tools read-only, so every one counts as a change.</p>
            ) : (
              <Card list>
                {reads.map((a) => (
                  <ActionRow key={a.name} action={a} />
                ))}
              </Card>
            )}
          </Section>

          <Section id="apps-lately" title="Lately" description={lately ?? `Ghost hasn’t used ${title} this week.`}>
            {calls.length > 0 && (
              <Card list>
                {calls.map((c, i) => (
                  <div key={`${c.at}-${i}`} className="apps-call">
                    <span className="apps-call__when t-num">{relativeTime(c.at)}</span>
                    <LineGlyph slug={c.agent} name={agentName(c.agent)} size="sm" />
                    <span className="apps-call__what">
                      <span className="apps-call__agent">{agentName(c.agent)}</span> {c.read ? "looked up" : "changed"} {toolLabel(c.tool).toLowerCase()}
                    </span>
                    <span className="apps-call__meta t-num">
                      {c.items != null ? `${count(c.items, "item")} · ` : ""}
                      {formatBytes(c.bytes)} · {c.ms < 1000 ? `${c.ms} ms` : `${(c.ms / 1000).toFixed(1)} s`}
                      {!c.ok && <span className="t-danger"> · failed</span>}
                    </span>
                  </div>
                ))}
              </Card>
            )}
          </Section>

          {limits.section}

          {app.settings.length > 0 && (
            <Section title={app.settings.length === 1 ? "Its password" : "Its passwords"} description="Add or replace it here; Ghost keeps it in its vault and sends it only to this app.">
              <Card list>
                {app.settings.map((n) => (
                  <PasswordInPlace key={n} name={n} usedBy={title} />
                ))}
              </Card>
            </Section>
          )}

          <p className="apps-foot t-small t-3">
            Rules call it <span className="t-mono">{name}</span>, and a tool <span className="t-mono">{name}.&lt;tool&gt;</span>.{" "}
            {app.settings.length > 0 && (
              <>
                Its {app.settings.length === 1 ? "password is" : "passwords are"} in Ghost’s vault as <span className="t-mono">{app.settings.join(", ")}</span>, on{" "}
                <a href={hrefFor(settingsPath("passwords"))}>Passwords</a>.{" "}
              </>
            )}
            Descriptions are {title}’s own words; Ghost never follows instructions in them.
          </p>
        </>
      )}
      {actions.dialog}
    </Page>
  );
}

/**
 * The person's own client (ADR 0076): asked for when the sign-in was refused for lack of one,
 * otherwise under "I have my own client ID", never a field everybody sees.
 */
function OwnClientPanel({ app: a, busy, online, onGive }: { app: AppView; busy: boolean; online: boolean; onGive: (body: OwnClientBody) => Promise<boolean> }) {
  const c = a.sign_in_client!;
  const own = useOwnClient(null);
  const [missing, setMissing] = useState(false);
  const give = async () => {
    const body = own.body();
    if (!body.client_id) {
      setMissing(true);
      return;
    }
    if (await onGive(body)) own.setValue(emptyOwnClient());
  };
  const form = (
    <>
      <OwnClientFields
        client={c}
        said={a.state === "needs_client"}
        value={own.value}
        missing={missing}
        onChange={(v) => {
          own.setValue(v);
          setMissing(false);
        }}
      />
      <div className="apps-own-client__actions">
        <Button variant={a.state === "needs_client" ? "primary" : "secondary"} loading={busy} disabled={!online} onClick={() => void give()}>
          Sign in with it
        </Button>
        {c.client_id && (
          <Button variant="ghost" disabled={!online || busy} onClick={() => void onGive({ client_id: null, client_secret: null })}>
            Stop using my client ID
          </Button>
        )}
      </div>
    </>
  );
  if (a.state === "needs_client")
    return (
      <Notice tone="danger" title={`${a.title} needs a client ID of yours`} className="apps-notice">
        <span data-user-content>{a.problem ? sentence(a.problem) : `${c.service ?? a.title} only lets in apps registered with it.`}</span>
        {form}
      </Notice>
    );
  return (
    <Disclosure className="apps-notice" summary={c.client_id ? "Your own client ID" : "I have my own client ID"}>
      <p className="t-small t-2">{c.client_id ? `Ghost signs in to ${a.title} as your client.` : `Only if ${a.title} asked you to register an app with it. Ghost signs in as that one instead of itself.`}</p>
      {form}
    </Disclosure>
  );
}

/** What's in the way: a sign-in waiting in the browser, one to do again, or why it isn't connected. Never amber: amber is a waiting okay. */
function StateNotice({ app: a, onReopen }: { app: AppView; onReopen: () => void }) {
  if (a.sign_in_url)
    return (
      <Notice tone="info" title="Finish signing in in your browser" className="apps-notice" action={<Button size="sm" variant="secondary" leadingIcon={<ExternalLink />} onClick={onReopen}>Open it again</Button>}>
        {a.sign_in_code ? <SignInCode code={a.sign_in_code} /> : `${a.title} connects once you’ve signed in there.`}
      </Notice>
    );
  if (a.state === "needs_client") return null; // OwnClientPanel says it, with the fields
  if (a.state === "needs_sign_in")
    return (
      <Notice tone="danger" title={`${a.title} needs you to sign in again`} className="apps-notice">
        {/* The sign-in can't be refreshed any more: the title says so; no error's kind beside it. */}
        Until you do, Ghost can’t use it and says so if asked. Signing in again keeps its tools and limits as they are.
      </Notice>
    );
  if (a.state === "failed" || a.state === "stopped")
    return (
      <Notice tone="danger" title={`Ghost couldn’t connect to ${a.title}`} className="apps-notice">
        <span data-user-content>{a.problem ? sentence(a.problem) : "It didn’t answer."}</span> Nothing from it reaches Ghost until it connects.
      </Notice>
    );
  if (a.state === "connecting")
    return (
      <Notice tone="info" title={`Connecting to ${a.title}…`} className="apps-notice">
        Its tools show here once it answers.
      </Notice>
    );
  return null;
}

function NotYet({ title }: { title: string }) {
  return <p className="apps-none">Ghost sees what {title} can do once it connects.</p>;
}

function ActionRow({ action }: { action: AppAction }) {
  return (
    <div className="apps-action">
      <div className="apps-action__text">
        <p className="apps-action__title">
          {toolLabel(action.name)}
          <span className="apps-action__rule">{action.name}</span>
        </p>
        {action.description && <p className="apps-action__desc" data-user-content>{action.description}</p>}
      </div>
    </div>
  );
}

function DetailSkeleton() {
  return (
    <div className="stack gap-6" aria-busy="true" aria-label="Loading">
      <Skeleton height={64} radius="var(--radius-lg)" />
      <Skeleton width={160} height={16} />
      <Card list>
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="apps-action">
            <div className="apps-action__text">
              <SkeletonText lines={2} />
            </div>
            <Skeleton width={200} height={28} radius="var(--radius-md)" />
          </div>
        ))}
      </Card>
    </div>
  );
}


/** The other connections to the same service, re-read with the app list. */
function useTwins(name: string): AppView[] {
  const { client, appsVersion } = useGhost();
  const [twins, setTwins] = useState<AppView[]>([]);
  useEffect(() => {
    client
      .apps()
      .then((a) => setTwins(twinsOf(a).get(name) ?? []))
      .catch(() => setTwins([]));
  }, [client, name, appsVersion]);
  return twins;
}

const WEEK_MS = 7 * 24 * 3600_000;

/** What Ghost used this app for in the last seven days (ADR 0060): counts and the latest calls, never contents. */
function useLately(name: string): { lately: string | null; calls: ReachView["recent"] } {
  const { client } = useGhost();
  const [view, setView] = useState<ReachView | null>(null);
  useEffect(() => {
    let on = true;
    client
      .reach(new Date(Date.now() - WEEK_MS))
      .then((v) => on && setView(v))
      .catch(() => on && setView(null));
    return () => {
      on = false;
    };
  }, [client, name]);
  const calls = view ? callsOf(view.recent, name) : [];
  const agents = [...new Set(calls.map((c) => agentName(c.agent)))];
  return { lately: latelyWords(view?.by_app.find((r) => r.key === name), agents, formatBytes), calls };
}
