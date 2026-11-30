/**
 * Owner: settings. Developer's live views, Memory (#196): what Ghost's memory is made of now
 * (`GET /memory`, asked every few seconds while the page is open), the speech models as
 * loaded, and the trend of the 15-minute samples over the last day or week
 * (`GET /memory/history`). Numbers only; the words are `./memory.ts`'s.
 *
 * States by URL (mock): `?memory=empty` no samples and no model loaded yet; `?memory=noheap`
 * a daemon that can't read its heap (off glibc), so working memory is one number.
 */
import type { MemoryHistoryView, MemoryView } from "@ghost/client-ts";
import { useGhost } from "@ghost/ui";
import { useEffect, useState } from "react";

import { Card, ListRow, Notice, SegmentedControl, Section, Skeleton, errorText } from "../../ui";
import { HISTORY_POLL_MS, MEMORY_POLL_MS, RANGE_HOURS, breakdown, memBytes, modelLoadLine, modelTitle, poll, shares, trendLine, trendSummary, type MemoryPart, type TrendRange } from "./memory";

const RANGES: { value: TrendRange; label: string }[] = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
];

/** Asks `GET /memory` now and every few seconds while mounted and connected; stops on unmount. */
function useMemoryNow(enabled: boolean) {
  const { client } = useGhost();
  const [view, setView] = useState<MemoryView | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!enabled) return;
    return poll(
      () => client.memory(),
      MEMORY_POLL_MS,
      (v) => {
        setView(v);
        setError(null);
      },
      (e) => setError(errorText(e)),
    );
  }, [client, enabled]);
  return { view, error };
}

/** Asks `GET /memory/history` for the range now and every minute while mounted. */
function useMemoryHistory(enabled: boolean, range: TrendRange) {
  const { client } = useGhost();
  const [history, setHistory] = useState<{ range: TrendRange; view: MemoryHistoryView } | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!enabled) return;
    return poll(
      () => client.memoryHistory(RANGE_HOURS[range]),
      HISTORY_POLL_MS,
      (view) => {
        setHistory({ range, view });
        setError(null);
      },
      (e) => setError(errorText(e)),
    );
  }, [client, enabled, range]);
  return { history: history?.range === range ? history.view : null, error };
}

function Value({ children }: { children: string }) {
  return <span className="set-value is-mono">{children}</span>;
}

/** The parts of working memory as one bar, each part a step quieter than the one before. */
function PartsBar({ parts }: { parts: MemoryPart[] }) {
  const s = shares(parts);
  return (
    <div className="mem-bar" role="img" aria-label={parts.map((p) => `${p.title} ${memBytes(p.bytes)}`).join(", ")}>
      {parts.map((p, i) => (s[i] > 0 ? <span key={p.key} className={`mem-bar__part is-${p.key}`} style={{ flexGrow: s[i] }} /> : null))}
    </div>
  );
}

/** What Ghost's memory is made of now. */
export function MemoryNow({ view }: { view: MemoryView }) {
  const p = view.process;
  const parts = breakdown(view);
  return (
    <Card list>
      <ListRow
        title="In memory"
        description={`Everything of Ghost’s in memory now, its program and libraries read from disk included. The most it has been: ${memBytes(p.peak_resident)}.`}
        meta={<Value>{memBytes(p.resident)}</Value>}
      />
      <ListRow
        title="Working memory"
        description={
          parts.length
            ? "What Ghost has taken for itself: the speech models, what its code holds, and the rest. It adds up from the parts below."
            : "What Ghost has taken for itself: the speech models, what its code holds, and the rest. This system doesn’t say what it is made of."
        }
        meta={<Value>{memBytes(p.anonymous)}</Value>}
      />
      {parts.length > 0 && (
        <div className="mem-parts">
          <PartsBar parts={parts} />
          <ul className="mem-parts__list">
            {parts.map((part) => (
              <li key={part.key} className="mem-part">
                <span className={`mem-part__swatch is-${part.key}`} aria-hidden />
                <span className="mem-part__words">
                  <span className="mem-part__title">{part.title}</span>
                  <span className="mem-part__description">{part.description}</span>
                </span>
                <Value>{memBytes(part.bytes)}</Value>
              </li>
            ))}
          </ul>
        </div>
      )}
      <ListRow title="Swapped out" description="Of Ghost’s memory, what the system moved to disk to make room." meta={<Value>{memBytes(p.swapped)}</Value>} />
      <ListRow title="Threads" description="Threads Ghost runs: its own and the libraries’." meta={<Value>{String(p.threads)}</Value>} />
      <ListRow title="Open files" description="Files, sockets and connections Ghost has open." meta={<Value>{String(p.open_files)}</Value>} />
      {view.tasks && (
        <ListRow
          title="Live tasks"
          description={`Pieces of work Ghost has going, on ${view.tasks.workers} worker${view.tasks.workers === 1 ? "" : "s"}. A number that only climbs is work left behind.`}
          meta={<Value>{String(view.tasks.alive)}</Value>}
        />
      )}
    </Card>
  );
}

/** The speech models as loaded, in the order they were. */
export function MemoryModels({ view }: { view: MemoryView }) {
  return (
    <Card list>
      {view.models.length ? (
        view.models.map((m) => <ListRow key={m.model} title={modelTitle(m.model)} description={m.model} meta={<Value>{modelLoadLine(m)}</Value>} />)
      ) : (
        <p className="meter-empty">None loaded yet. Ghost loads them as it starts.</p>
      )}
    </Card>
  );
}

/** The trend of working memory, swapped out drawn quietly under it. */
export function MemoryTrend({ history, range, now = Date.now() }: { history: MemoryHistoryView; range: TrendRange; now?: number }) {
  const w = 600;
  const h = 120;
  const from = now - RANGE_HOURS[range] * 3600_000;
  const samples = history.samples;
  if (!samples.length) return <p className="meter-empty">{trendSummary(samples)}</p>;
  const t = trendLine(samples, from, now, w, h);
  const span = range === "day" ? "The last day" : "The last week";
  return (
    <div className="meter">
      <svg className="meter-trace mem-trend" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" role="img" aria-label={`Working memory over ${span.toLowerCase()}`}>
        <line className="mem-trend__grid" x1={0} x2={w} y1={h / 2} y2={h / 2} />
        <path className="meter-trace__level" d={t.area} />
        <path className="mem-trend__edge" d={t.line} />
        {t.swapped && <path className="mem-trend__swapped" d={t.swapped} />}
      </svg>
      <p className="meter-legend">
        <span className="mem-legend__working">
          <span className="mem-legend__swatch" aria-hidden /> Working memory
        </span>
        {t.swapped && (
          <span className="mem-legend__swapped">
            <span className="meter-legend__swatch" aria-hidden /> Swapped out
          </span>
        )}
        <span className="mem-legend__scale">0 to {memBytes(t.top)}</span>
      </p>
      <p className="meter-scale">
        {span}. {trendSummary(samples)}
      </p>
    </div>
  );
}

/** Developer's live views, Memory: now, the models, and the trend. */
export function MemorySections({ connected }: { connected: boolean }) {
  const { view, error } = useMemoryNow(connected);
  const [range, setRange] = useState<TrendRange>("day");
  const { history, error: historyError } = useMemoryHistory(connected, range);
  return (
    <>
      <Section
        id="set-memory"
        title="Memory"
        description="What Ghost’s memory is made of now, asked every few seconds while this page is open. Numbers only."
        className="set-section"
      >
        {error && !view ? (
          <Notice tone="danger" title="Couldn’t read Ghost’s memory">
            {error}
          </Notice>
        ) : view ? (
          <MemoryNow view={view} />
        ) : (
          <Skeleton height={240} />
        )}
      </Section>
      <Section id="set-memory-models" title="Speech models, as loaded" description="What each model took as it loaded, and how long it took." className="set-section">
        {view ? <MemoryModels view={view} /> : <Skeleton height={96} />}
      </Section>
      <Section
        id="set-memory-trend"
        title="Over time"
        description="Working memory from the samples Ghost keeps every 15 minutes, for a week."
        actions={<SegmentedControl aria-label="How far back" size="sm" value={range} onChange={setRange} options={RANGES} />}
        className="set-section"
      >
        <Card>
          {history ? (
            <MemoryTrend history={history} range={range} />
          ) : historyError ? (
            <p className="meter-empty">Couldn’t read the samples: {historyError}</p>
          ) : (
            <Skeleton height={160} />
          )}
        </Card>
      </Section>
    </>
  );
}
