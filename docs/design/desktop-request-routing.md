# From a spoken desktop request to the seat

The [desktop action contract](ghost-see-decide-act.md) applies to every row. The
coordinator supplies exact spans from the operator's speech. Jev chooses a
reviewed procedure and its operation together. Before asking, the coordinator
checks every captured value against the original span byte for byte. The
judge can choose a numbered binding or decline. It cannot supply an argument.
Only procedures matching an entire span enter that menu. Broad label and topic
patterns apply when there is no specific binding. When the speech has clause
boundaries, Jev also chooses among complete ordered partitions. A single action
goes straight to the procedure question. A restriction stays with its request
in every partition and constrains the entire queue. An ambiguous answer
authorizes nothing. Ghost can name two alternatives only if both actually bind.

The seat owns every input. Screen text can identify a target, never supply a
verb. Each step looks again. A missing receipt, refusal, Stop or held press
drops the remaining steps. A spoken yes applies to a single held press.

## Request families

The seat interface below distinguishes the operations in the cycle 1 base
from operations in the parallel ACTIONS change. A missing operation is a
spoken refusal. No named window request falls back to the window in focus.

| Family and spoken example | Request or local action | Evidence before continuing |
|---|---|---|
| Stop, cancel, pause or exit | Local controls. Stop signals the compositor eventfd independently of the worker and Jev. | Discard pending work and acknowledge interruption. A delivered change may still have taken effect. |
| Read screen, read a topic, compare times, count visible rows | Look for visible text. Compare numeric spans locally after Jev selects the comparison. | Read the source aloud. Missing rows cannot establish zero. Conflicting times require a spoken decision before any write. |
| Read the stop order or verify a column | Look for a numbered sequence. For a named column, use ActionView with the column bounds inferred from aligned headings. | Read unique, contiguous ordinals from one list only. A column name by itself gives no evidence of order. |
| List windows | Look, then read the compositor window list. | Use current application identities. An unidentified window stays unidentified. |
| Click, choose, open a page or reply box, edit via a visible control | Look, then Click with a view number and unique label number. | Recheck the surface and target. Compare the expected transition on a fresh export. A hover is insufficient. |
| Write this, reply, write in a named draft | Type with literal text and optional destination phrase. Bubble shows partial dictation only. | The same surface has the keyboard, the editor serial advances and pixels change there alone. Explicit literal mode never supplies a destination. |
| Open a draft in an app | Wait for the destination. ManageWindow with Place of the named app at Front, then Click New draft. | Confirm the named app first. Never launch the object as an app or compose in the previous foreground window. |
| Send or post | A single Click after the target and consequences checks. | Require a visible receipt. Never infer submission from a cleared field or replay an uncertain send. |
| Open an installed application | Launch by visible desktop entry name. | A newly focused window must match that name. A new unrelated surface is insufficient. |
| Find matches | Find with the spoken search text. | Count the worker's marks on unchanged matches, only within observed coverage. |
| Tile left, right or a quarter, raise, minimize, move to another monitor | Window with Placement for the focused window on the base. ACTIONS adds ManageWindow with Place(target, placement). | Check the same window's actual bounds, focus or destination output. Crops alone cannot establish monitor coordinates. |
| Bring Terminal forward or pull up the browser | ManageWindow with Place(Named(name), Front). | Exactly one named window becomes focused. Never launch another instance. |
| Pair two windows | ManageWindow with Pair(left, right) or PairVisible. | First named window on the left. PairVisible needs exactly two visible windows on the focused output. |
| Enter or leave full screen | ManageWindow with Fullscreen(target, enabled). The base supports filling the work area only. | The compositor must attest to actual fullscreen state, including the panel area. |
| Close that one, close the named window | ManageWindow with Close(Referenced) or Close(Named(name)). | The specified window disappears. Missing references and ambiguous names refuse. |
| Move a card, reorder a stop or drag an item | ActionView, then Drag with a bound viewport, path, hold time, label and Inside, Above or Below effect. | The subject moves into the destination or crosses the named anchor. Missing or ambiguous subjects refuse. File and attachment moves can use a uniquely labelled move control. |
| Scroll a list, count meetings across months or count chat mentions | ActionView, then Scroll with a ScrollPage bound to the observed viewport. Reacquire after each page. | Require fresh, overlapping dated rows or numbered messages. Deduplicate across boundaries. Distinguish a partial count from a completed month. |
| Draw a note, ring, arrow or numbered mark, clear drawings | ActionView, then Annotate with MarkAction Add(target, annotations). Clear uses Annotate with MarkAction Clear. | Verify window-relative marks and no input to the underlying content. Captions are note data only. |
| Show the previous save or verify attached files after a restart | Fresh Look on the replacement worker. For an explicit show request only, Click the unique Show control matching the saved identifier. | Verify a changed selection or two matching sets of distinct file names. Never reissue Save, export, attach, load or send. |

## Integration details

Window targets use Focused for “this”, Referenced for “that one” and Named
for an explicit name. The [adapter](../../crates/ghostd/src/desktop/coordinator/desk/adapter.rs)
mirrors the ACTIONS seat types on the cycle 1 base. It dispatches focused
placements and refuses unsupported requests. After integrating ACTIONS,
replace that module with the seat imports and two bindings below.

```rust
use super::*;
pub(super) use seat::{
    ActionLabel, ActionView, Annotation, DragAction, DragEffect, MarkAction,
    Request as Plan, ScrollDirection, ScrollPage, Viewport, WindowAction,
    WindowTarget,
};

pub(super) fn request(plan: Plan) -> Option<Request> {
    Some(plan)
}

pub(super) async fn inspect(
    controls: &mut dyn Controls,
    target: WindowTarget,
) -> Option<ActionView> {
    match controls.seat(Request::ActionView(target)).await {
        Some(SeatReply::ActionView(view)) => view,
        _ => None,
    }
}
```

The [page reader](../../crates/ghostd/src/desktop/coordinator/desk/calendar.rs)
sends `Request::Scroll(ScrollPage { view, region, pointer, direction, detents })`.
The viewport carries output, surface, generation, epoch, frame_ns and rect.
The region encloses the observed rows in output buffer pixels. The pointer
sits inside that region. The initial calibration is two detents for a calendar
and ten for chat. A verified count of one means movement, zero means a stable
boundary. Seek the top, then work down. A stale frame, changed surface,
unreadable boundary, disjoint page, duplicate identity or page limit stops
the count. Only a verified bottom after the top allows an exact answer.

The [gesture planner](../../crates/ghostd/src/desktop/coordinator/desk/gestures.rs)
uses the full observed drag label and binds the desired relation to the same
viewport. A numbered row can be identified by a unique spoken suffix. When a
drop changes the visible ordinal, the seat must compare the stable title
across frames. A literal comparison including the old ordinal cannot prove
that drop. Marks use signed surface origins and scale to convert the buffer
position to logical units. An arrow starting at “that” needs a fresh match
for the last ring on the same surface and generation.

## Evidence and privacy

A before and after pair must bracket the submitted input on the worker's
monotonic clock. Both observations use the same step, turn, epoch and final
revision. Jev receives only the classified pair and an expected transition.
If the seat withholds a crop, no effect question is sent and no replacement
crop is requested. A fresh scene receipt, an editor receipt, or a newly
observed result row from safe local OCR can independently establish the
corresponding effect. A counted operation needs one increment in a matching
row and unchanged peers. An ordinary click without that evidence stays
unverified. Ghost reports one attempt and stops there. A negative answer
vetoes success. The journal and the spoken result use the same decision.

A lost connection after Save stops the queue. Ghost can inspect again on the
replacement worker and report a new receipt without saving again. It retains
only the identifier hash for a later Show request. It never uses the receipt
to resume a pending quit, upload or send.

## Why these checks are local

The [request replay](../../tools/desktop-access/engines/request_tune.py)
uses fixture text and Jev live. On the same 56 development and 46 held-out
argument checks, the previous remote membership question accepted 45 of 46
valid development cases and 38 of 38 held-out cases. It accepted no invalid
cases at the 0.35 cutoff. Exact membership accepted all 84 valid cases and
rejected all 18 substitutions, with median and p95 both below one millisecond.
The remote check shared the procedure batch, so its removal saves no separate
round trip. In live run `20261216T112209Z`, the window family and procedure
both scored 1 for “Move this over to my other monitor.” The membership answer
was “none” despite the exact captures “this” and “other monitor”.

There is no choice of boundary when a request has only one action. In
`20261216T110001Z` the unchanged draft request scored 0.98 for both family
and skill, but only 0.04 for the proposed single span. In `20261216T114815Z`
three proposed splits separated a limitation from its action. Jev declined
all three, correctly following the instruction to keep qualifications
attached. The split question now runs only for multiple actions or competing
partitions. The limits still block conflicting operations before any input.

Across the same eight live scenarios at `b161f677` and `19a058bd`, median
and p95 elapsed time for the final proposal decisions went from 93 and 160 ms
(42 decisions) to 81 and 155 ms (45 decisions, including one restriction
without an action). These times exclude waiting for a speech continuation,
execution and verification. Each proposed span has one concurrent family
and procedure batch. The split question, when needed, runs alongside them.
Each has a 450 ms deadline. A decline on the chosen path never switches to
another path.
