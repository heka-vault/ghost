/**
 * Owner: session. What waits for the operator, said as messages in Ghost's conversation (ADR
 * 0079: the interface is the conversation; this was the head of Today until Today was removed).
 * Each open item on the waiting list arrives from whoever sent it, with its one action in reach:
 * Confirm and Cancel (the click is confirmation evidence, ADR 0013), an answer in the operator's
 * own words or a choice, Decline (ADR 0051), Got it, Later and Open (ADR 0029). Until the
 * operator can settle each of these by replying in words, the buttons stay.
 *
 * And the agents at work right now, with live clocks and a way to stop a run, above the composer.
 *
 * Titles, questions and choices are other systems' and agents' words: shown as text only.
 */
import type { PendingProposal, QuestionView, WaitingItemView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { BellOff, ExternalLink } from "lucide-react";
import { useEffect, useState } from "react";

import { placeOf } from "../../app/places";
import { useDesign } from "../../design/context";
import { expectSignIn, openSignIn } from "../apps/signin";
import { hrefFor } from "../../app/router";
import { nameOf, useToday } from "../../app/today";
import { Button, IconButton, Input, LineGlyph, Menu, PendingChange, alwaysDone, cx, errorText, relativeTime, useLive, useToast } from "../../ui";
import { appWords } from "../../ui/always";
import { needLine, runReason, took } from "../../app/day/model";
import { actionFailure, canSend, expiresIn, sourceLabel, untilTomorrowMorning } from "../../app/day/needs";
import { count, tallyFor } from "../../app/day/telemetry";
import "./waiting.css";

type Done = string | { title: string; description: string };
type Act = (key: string, run: () => Promise<unknown>, done?: Done) => Promise<void>;

function useAct(): { busy: string | null; act: Act } {
  const toast = useToast();
  const { reload } = useToday();
  const [busy, setBusy] = useState<string | null>(null);
  const act: Act = async (key, run, done) => {
    setBusy(key);
    try {
      const failed = actionFailure(await run());
      if (failed) toast({ title: failed.title, description: failed.text || undefined, tone: failed.tone });
      else if (done) toast(typeof done === "string" ? { title: done } : done);
      reload();
    } catch (e) {
      toast({ title: "That didn’t work", description: errorText(e), tone: "danger" });
    } finally {
      setBusy(null);
    }
  };
  return { busy, act };
}


/** Who an item is from: the agent that asked or ran, else Ghost, who relays a watch's, an app's or its own news. */
export function senderOf(item: WaitingItemView): { slug: string; name: string | null } {
  const q = item.question && item.question.kind === "question" ? item.question : null;
  if (item.source.startsWith("agent:")) return { slug: item.source.slice(6).split(":")[0], name: q?.asked_by ?? null };
  if (q && item.source.startsWith("client:")) return { slug: "ghost", name: q.asked_by };
  return { slug: "ghost", name: null };
}

/**
 * The open waiting list as messages in Ghost's conversation (ADR 0079): each item from whoever
 * sent it, oldest first so the newest sits right above the composer, with its one action in
 * reach. A settled item leaves; what was decided is in the record. `pending` and `questions`:
 * the live session's change (the dock shows it) and the questions asked in the session (the
 * transcript shows them), left out here so nothing shows twice.
 */
export function WaitingMessages({ pending = null, questions = [] }: { pending?: Pick<PendingProposal, "id"> | null; questions?: readonly Pick<QuestionView, "key">[] }) {
  const today = useToday();
  const { client } = useGhost();
  const { online } = useLive();
  const { busy, act } = useAct();
  const design = useDesign();
  const mock = import.meta.env.DEV && !!design;
  const items = waitingShown(today.needs, pending, questions);
  const many = items.filter((i) => i.change).length + (pending ? 1 : 0) > 1;
  if (!items.length) return null;

  return (
    <section className="waiting" aria-label="Waiting for you">
      {items.map((i) => {
        const from = senderOf(i);
        const who = from.name ?? nameOf(today.agents, from.slug);
        return (
          <article key={i.key} className={cx("waiting-msg", i.change ? "is-decide" : i.question ? "is-answer" : "is-know", i.state === "new" && "is-new")} aria-label={`${who}: ${needLine(i)}`}>
            <p className="waiting-msg__head">
              <LineGlyph slug={from.slug} name={who} size="sm" />
              <span className="waiting-msg__who">{who}</span>
              <span className="waiting-msg__meta" title={i.source}>
                {sourceLabel(i) !== who ? `${sourceLabel(i)} · ` : ""}
                <time dateTime={i.first_seen}>{relativeTime(i.first_seen)}</time>
                {i.state === "snoozed" ? " · back from later" : ""}
              </span>
            </p>
            {i.change ? (
              <Decide item={i} busy={busy === i.key} act={act} online={online} many={many} />
            ) : i.question ? (
              <AnswerCard item={i} question={i.question} busy={busy === i.key} act={act} online={online} />
            ) : (
              <Know item={i} busy={busy === i.key} act={act} online={online} mock={mock} client={client} />
            )}
          </article>
        );
      })}
    </section>
  );
}

/**
 * The open items as one thread, oldest first: decisions, questions and news alike, without the
 * live session's change (by its id) or a question asked in the session (by its key). Pure.
 */
export function waitingShown(
  needs: { decide: WaitingItemView[]; answer: WaitingItemView[]; know: WaitingItemView[] },
  pending: Pick<PendingProposal, "id"> | null = null,
  questions: readonly Pick<QuestionView, "key">[] = [],
): WaitingItemView[] {
  const asked = new Set(questions.map((q) => q.key));
  return [...needs.decide, ...needs.answer, ...needs.know]
    .filter((i) => !(pending && i.change?.id === pending.id))
    .filter((i) => !(i.question && (asked.has(i.question.key) || asked.has(i.key))))
    .sort((a, b) => a.first_seen.localeCompare(b.first_seen) || a.key.localeCompare(b.key));
}

/** News: its words, the place that fixes it when Ghost knows one, Open, Later and Got it. */
function Know({ item: i, busy, act, online, mock, client }: { item: WaitingItemView; busy: boolean; act: Act; online: boolean; mock: boolean; client: ReturnType<typeof useGhost>["client"] }) {
  const place = placeOf(i);
  return (
    <div className="waiting-know">
      <p className="waiting-know__title" data-user-content>
        {i.title}
      </p>
      <span className="waiting-know__actions">
        {place?.signIn ? (
          <Button
            size="sm"
            variant="secondary"
            loading={busy}
            disabled={!online}
            onClick={() => {
              const app = place.signIn!;
              expectSignIn(app);
              void act(
                i.key,
                async () => {
                  const r = await client.signIn(app);
                  if (r.sign_in_url) await openSignIn(r.sign_in_url, { again: true, mock });
                },
                { title: "Finish signing in in your browser", description: "It shows as connected under Apps once you’re done." },
              );
            }}
          >
            Sign in again
          </Button>
        ) : (
          place && (
            <Button size="sm" variant="secondary" href={hrefFor(place.path)}>
              {place.label}
            </Button>
          )
        )}
        {i.link && <IconButton size="sm" variant="ghost" label="Open" icon={<ExternalLink />} href={i.link} />}
        <Menu
          align="end"
          aria-label="Remind me later"
          trigger={<IconButton size="sm" variant="ghost" label="Later" icon={<BellOff />} disabled={!online} />}
          items={[
            { label: "In 30 minutes", onSelect: () => void act(i.key, () => client.snooze(i.key, 30), "Snoozed") },
            { label: "In 2 hours", onSelect: () => void act(i.key, () => client.snooze(i.key, 120), "Snoozed") },
            { label: "Tomorrow morning", onSelect: () => void act(i.key, () => client.snooze(i.key, untilTomorrowMorning()), "Snoozed") },
          ]}
        />
        <Button size="sm" variant="secondary" loading={busy} disabled={!online} onClick={() => void act(i.key, () => client.acknowledge(i.key))}>
          Got it
        </Button>
      </span>
    </div>
  );
}

/**
 * What is working right now, right above the composer (2026-11-14: “you can't tell it is
 * working” is the complaint people make of other assistants, so this is never one step away):
 * each run as one plain row, who is running what, how long, what it has reached so far in
 * words, and Stop. The tool it is on is the row's tooltip, never its words.
 */
export function WorkingNow() {
  const today = useToday();
  const { client } = useGhost();
  const { online } = useLive();
  const { busy, act } = useAct();
  const [now, setNow] = useState(() => Date.now());
  const running = today.working.length > 0;
  useEffect(() => {
    if (!running) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [running]);
  if (!running) return null;
  return (
    <section className="waiting-working" aria-labelledby="waiting-working">
      <h2 className="sr-only" id="waiting-working">
        Working now
      </h2>
      <ul className="waiting-work" role="list">
        {today.working.map((r) => {
          const who = nameOf(today.agents, r.agent);
          const started = r.started_at ?? r.scheduled_for;
          // What the run is touching (ADR 0060): its calls so far and the latest one.
          const reach = tallyFor(today.reachDay, today.calls, `run-${r.id}`);
          const touching = [...today.calls].reverse().find((c) => c.session_id === `run-${r.id}`) ?? null;
          const queued = r.status === "queued";
          const meta = [runReason(r), reach.calls > 0 ? `${count(reach.calls)} ${reach.calls === 1 ? "call" : "calls"} so far` : queued ? "waiting for its turn" : "starting", reach.apps.length > 0 ? `in ${listWords(reach.apps.map(appWords))}` : ""].filter(Boolean).join(" · ");
          return (
            <li key={r.id} className="waiting-work__item">
              <span className="waiting-work__lane" aria-hidden>
                <span className="waiting-work__fill" />
              </span>
              <LineGlyph slug={r.agent} name={who} size="sm" />
              <span className="waiting-work__text" title={touching ? `${touching.app}.${touching.tool}` : undefined}>
                <span className="waiting-work__line">
                  <strong>{who}</strong> {queued ? "will run" : "is working on"} <span data-user-content>{r.name}</span>
                </span>
                <span className="waiting-work__meta">{meta}</span>
              </span>
              <span className="waiting-work__clock t-num">{queued ? "queued" : `for ${took(started, new Date(now).toISOString())}`}</span>
              <Button size="sm" variant="secondary" aria-label={`Stop ${who}’s run`} loading={busy === r.id} disabled={!online} onClick={() => void act(r.id, () => client.cancelRun(r.id), "Stopped")}>
                Stop
              </Button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function listWords(xs: string[]): string {
  return xs.length <= 1 ? (xs[0] ?? "") : `${xs.slice(0, -1).join(", ")} and ${xs[xs.length - 1]}`;
}

/**
 * A change waiting for the operator's yes: the one `PendingChange` card, as everywhere. Confirm
 * calls the gate's confirm by id and nothing else (the click is confirmation evidence, ADR 0013).
 * Its "More choices" makes the decision stick for the change's own tool (ADR 0070).
 */
function Decide({ item, busy, act, online, many }: { item: WaitingItemView; busy: boolean; act: Act; online: boolean; many: boolean }) {
  const { client } = useGhost();
  const change = item.change!;
  return (
    <div className="waiting-decide">
      <PendingChange
        summary={needLine(item)}
        rationale={change.rationale}
        operation={`${change.source}.${change.operation}`}
        target={change.target}
        showTarget={many}
        expiresAt={change.expires_at}
        busy={busy}
        disabled={!online}
        onConfirm={() => void act(item.key, () => client.confirmProposal(change.id), "Done")}
        onCancel={() => void act(item.key, () => client.cancelProposal(change.id), "Left alone; nothing changed")}
        always={change.always}
        onAlways={(choice) => void act(item.key, async () => (await client.decideAlways(change.id, choice)).outcome ?? null, alwaysDone(choice, change.always))}
      />
      {item.link && (
        <p className="waiting-decide__link">
          <a href={item.link} target="_blank" rel="noreferrer">
            Open
          </a>
        </p>
      )}
    </div>
  );
}

/** An agent's (or a tool's) question: its choices, the operator's own words, or Decline. */
function AnswerCard({ item, question, busy, act, online }: { item: WaitingItemView; question: QuestionView; busy: boolean; act: Act; online: boolean }) {
  const { client } = useGhost();
  const [text, setText] = useState("");
  const send = (words: string) => void act(item.key, () => client.answerQuestion(question.key, words), "Answered");
  return (
    <div className="waiting-card is-answer">
      {expiresIn(question) && <p className="waiting-card__over">{expiresIn(question)}</p>}
      <p className="waiting-card__line" data-user-content>
        {question.question}
      </p>
      {question.detail && (
        <p className="waiting-card__why" data-user-content>
          {question.detail}
        </p>
      )}
      <div className="waiting-card__actions">
        {question.choices.map((c) => (
          <Button key={c} size="sm" variant="secondary" loading={busy} disabled={!online} onClick={() => send(c)}>
            <span data-user-content>{c}</span>
          </Button>
        ))}
        {!question.choices_only && (
          <form
            className="waiting-card__form"
            onSubmit={(e) => {
              e.preventDefault();
              if (canSend(question, text)) send(text.trim());
            }}
          >
            <Input size="sm" value={text} placeholder={question.choices.length ? "Or in your own words" : "Your answer"} aria-label={`Your answer to ${question.asked_by}`} onChange={(e) => setText(e.target.value)} maxLength={2000} />
            <Button size="sm" type="submit" disabled={!online || !canSend(question, text)} loading={busy}>
              Send
            </Button>
          </form>
        )}
        <Button size="sm" variant="ghost" loading={busy} disabled={!online} onClick={() => void act(item.key, () => client.declineQuestion(question.key), "Declined")}>
          Decline
        </Button>
      </div>
    </div>
  );
}
