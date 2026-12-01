/**
 * The live session and the waiting list, counted once. Pure, so it is tested without a browser.
 *
 * The rail's count is `liveNeeds`: the waiting list with the session's own change in it even
 * before the list has caught up with it, so a yes the conversation's dock shows is never missing
 * from the count, nor counted twice.
 */
import type { PendingProposal, WaitingItemView } from "@ghost/client-ts";

type NeedsLike = { decide: WaitingItemView[]; answer: WaitingItemView[]; know: WaitingItemView[] };

/**
 * The needs with the live session's change in Decide: the daemon lists every change waiting for
 * a yes (`change:<id>`, ADR 0030), but the list is read again only after an event, so for a
 * moment the dock can show a change the list doesn't have. It is the same item either way.
 */
export function liveNeeds<T extends NeedsLike>(needs: T, pending: PendingProposal | null, at: string = new Date().toISOString()): T {
  if (!pending || needs.decide.some((i) => i.change?.id === pending.id)) return needs;
  const item: WaitingItemView = { key: `change:${pending.id}`, source: "gate", title: `Waiting for your yes: ${pending.summary}`, state: "new", first_seen: at, changed_at: at, age_secs: 0, change: pending };
  return { ...needs, decide: [item, ...needs.decide] };
}
