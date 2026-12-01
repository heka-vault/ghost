/**
 * One line under an agent on the roster: running now (with its clock), or what it last did on
 * its own and what it said. Empty for an agent that never ran.
 */
import { useEffect, useState } from "react";

import { useToday } from "../../app/today";
import { relativeTime } from "../../ui";
import { clock } from "../../app/day/model";
import { activityOf } from "./roster";

export function RosterLine({ slug }: { slug: string }) {
  const { records } = useToday();
  const a = activityOf(slug, records.runs);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!a.running) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [a.running]);
  if (!a.running && !a.last) return null;
  return (
    <span className="conv-roster">
      {a.running ? (
        <span className="conv-roster__now">
          <span className="conv-roster__dot" aria-hidden />
          Running <span data-user-content>{a.running.name}</span> · <span className="t-num">{clock(a.running.started_at ?? a.running.scheduled_for, now)}</span>
        </span>
      ) : a.last ? (
        <span className="conv-roster__last">
          Ran <span data-user-content>{a.last.run.name}</span> {relativeTime(a.last.run.finished_at!)}
          {a.last.said && (
            <>
              {": "}
              <span className="conv-roster__said" data-user-content>
                {a.last.said}
              </span>
            </>
          )}
        </span>
      ) : null}
    </span>
  );
}
