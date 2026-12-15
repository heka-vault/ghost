# A voice command on a desktop made of pixels

Proposal · 15 December 2026 · [Evidence and probes](../research/see-decide-act.md) · [Existing decisions](desktop-decisions.md)

“Click Review draft.” While the operator speaks, Ghost has already found two
buttons called Review, read their neighboring labels and prepared the crops
that should change. The final word rules one out. Ghost moves the pointer.
Hover opens a menu over the button. **No click follows.** Ghost says
“A menu opened. Review draft is covered.” The person can say “close menu”
or “show numbers”. No second wake word or hardware intervention is needed.

This proposal revises the preferred action path in
[ADR 0082 §§2–3](../adr/0082-local-desktop-access-by-voice.md) and the
[earlier plan](ghost-desktop-access.md). Record that change before rollout.
Keep the one owner, observable outcomes, continuous command mode, real
microphone off and independent Stop. The whole test suite must work with
the accessibility bus absent. An AT-SPI observation can annotate a
description if corroborated. It cannot grant authority, establish safety,
resolve an otherwise ambiguous target or serve as recovery.

The proposed contribution is a specific combination. The person supplies
the next verb by voice. Continuous local perception prepares both the possible
targets **and the tests for their effects** during speech. A bounded decision
chooses among those targets. The same local owner can revoke the choice
between moving and pressing. Reviewed procedures describe the next observable
transition. I found pieces of this in voice grammars, visual agents, typed
browser agents and desktop drivers, but no reviewed product demonstrating
the complete combination for a day on GNOME. This is a testable product
claim, not a claim of invention priority.

## Ownership and timing

Keep the existing daemon and worker boundary. All stages below run locally
on the i5-11600K with integrated graphics. Only offline research on generated
fixtures may use hosted Jev, a vision model or a large planner to suggest
vocabulary, produce hard negatives or draft a skill for review. Nothing
they return enters a live observation or grants a capability. No network,
provider account, second input device or per-application plugin is required
for the common path.

| Owner | Work and limits | Proposed warm budget |
|---|---|---|
| Voice thread and coordinator | Keep local Stop detection live during recognition, readback and verification. Partial transcripts schedule work only. Final local recognition selects mode, verb and literal slots. | 180 ms last syllable to final, then 5 ms routing |
| Capture and observer | Latest image per monitor, changed tiles, contours, text, anchors and possible effects. One bounded OCR job at low priority, single inference thread initially. Drop outdated work before spending more CPU. | Target 8 ms per changed region for non-OCR work and 120 ms for a warm text crop, overlapped with speech |
| Decision service | Exact local matching first, optional small CPU classifier on prepared features. Hard deadline includes queue time. | 20 ms combined, no serial model cascade |
| Seat supervisor | Revalidate context and current image, map point and consume one permit. | 45 ms for checks, 30 ms for submission through first observed motion |
| Effect observer | Recheck after hover, then observe the requested transition. Feedback names what was actually seen. | Start useful feedback within 300 ms of recognition, separate completion deadline per skill |

**Trial goal of 300 ms p95 from last syllable to first observed pointer
movement** on a warm, stationary, unambiguous target. The allocations total
280 ms with 20 ms slack. They are hypotheses. The measured 66.22 ms p95
[fixture](../research/see-decide-act.md#disposable-measurements) includes a
redraw and one pixel comparison, with no speech or semantic grounding.
Measure the paired distribution directly. For already-positioned actions
time first input separately. Include cold cases, abstentions, overdue
proofs and missed deadlines in the denominator. Never move speculatively
to make a metric. A pending message identifies the target and outstanding
check. Keep the separate 250 ms p95 Stop-to-last-input goal and count
every missed Stop. Measure both from labeled speech end and from detection.

## 1. Keep a current map of visible evidence

The capture worker owns all pixels. Use the existing
[portal session](../../crates/ghostd/src/desktop/portal/mod.rs), restricted
PipeWire FD, [geometry](../../crates/ghostd/src/desktop/capture/geometry.rs)
and Shell workspace snapshot. Request monitor sources and cursor metadata
when supported. The present SelectSources call omits cursor mode. Negotiate
SPA cursor and damage explicitly. Read cursor-only buffers independently.
If unavailable, ask the authenticated Shell helper for pointer position.
A hidden cursor cannot be reconstructed from unchanged pixels.

Use these conceptual records inside the worker. Identifiers are opaque,
generation-local and never supplied by a model. Text and images have
redacted Debug and no general serialization.

```text
Scene = (session generation, stream mapping, Shell owner, workspace,
         focus window, surface stack revision, geometry, scale, transform)
Frame = (Scene, stream, sequence, producer time, receive time, crop, format)
Evidence<T> = (value, source, first frame, last checked frame, observed time,
               uncertainty, supporting tiles, context tiles)
Region = (id, parent, bounds, safe interior, text runs, icon observations,
          control hypotheses, neighbors, occlusion, competing interpretations)
Snapshot = (Scene, frame vector, coverage by region, regions, pointer sample)
```

* **Acquire.** Hold the latest validated image and the last one consumed
  per source. At the existing 4096 × 2160 × 4 ceiling, two pairs cost
  about 135 MiB before PipeWire buffers and analysis. Cap additional
  working crops and evict superseded ones. If overloaded, drop background
  classification first. No queue of screenshots. Clear evidence on
  lock, sharing mismatch, owner loss, source reset or session end.
* **Invalidate first.** Compare 64-pixel tiles against the last consumed
  image, using damage as a scheduling hint. Gaps or geometry changes
  force complete comparison or reset. Mark affected regions and their
  dependency neighborhoods unknown before publishing any new results.
  Propagate changes to label relations, duplicate search scope, modal
  state and overlay exclusions. A new duplicate anywhere in the command's
  scope invalidates uniqueness. Never silently discard candidates at a cap.
* **Rebuild.** Separate application chrome, text lines, controls and canvas
  regions with simple edges, connected components, alignment and containment.
  Attach [incremental OCR](../../crates/ghostd/src/desktop/perception/mod.rs)
  with word boxes, exact source and score. Keep icon templates and inferred
  roles separate from printed words. Preserve competing readings. A phrase
  near a rectangle is a hypothesis. Require a safe inset and a visible
  relation to the requested target. Unlabeled canvases remain pointable
  through spoken grid refinements. No inferred enabled flag.
* **Publish.** Immutable snapshots carry coverage, including failed OCR,
  unseen monitors and unknown overlays. Reuse IDs only for unambiguous
  unchanged geometry and context. A scroll, split or duplicate retires
  uncertain associations. A delivered number refers to that specific
  menu generation. Hide Ghost's marks and require clean evidence before
  acting. For drawings, keep stroke coordinates relative to a verified
  visual anchor, hide on disagreement and offer voice reattachment.
* **Age.** Keep the existing 750 ms observation limit for description as
  a starting point. Try a 100 ms maximum for actionable visual evidence
  and 50 ms for pointer position, with immediate invalidation on relevant
  events. Age begins at capture. A new check of identical pixels can renew
  evidence only on a genuinely fresh frame with the same context. Do not
  stamp cached frames with the current time. Quiet PipeWire is ambiguous.
  Request a fresh sample if available. Otherwise decline the action and
  measure how often this blocks an idle screen.

The first compositor experiment if idle screens block ordinary use is a
small, consent-bound **presentation receipt**. Ask Mutter to return the
granted output, presentation serial, visible surface under the proposed
point, focus, logical transform, pointer hotspot and accumulated damage
since a named frame, or unknown on any gap. This is proposed work. Shell's
current window snapshot cannot attest to undelivered damage. A stronger
experiment would let Mutter reject a submitted event if the surface or
serial changed before routing. Neither hook identifies a widget. Keep
OCR, policy and models out of Shell and Mutter.

## 2. Decide only what the person left open

Route Stop and pause before all menus, dictation, T3 and skill handling.
Keep linked T3 instructions and pending answers in their existing routes.
Window focus never relinks a thread. In desktop mode route explicit visual
commands after those reserved routes and before open conversation. Literal
dictation is data in its own mode. Never parse a page, tooltip, OCR line,
skill description or model response as speech.

The coordinator creates an intent from the final utterance and the active
mode. A reviewable grammar authorizes the verb. “Find Send” cannot cause a
press. “Type click Send” supplies a string only. Partial speech can warm
a crop or rank targets. A correction discards the work. The decision service
gets bounded feature records through a read-only channel, no portal,
keyboard, clipboard, scripts, network or execution tool.

| Question | Valid response | Consumer and deadline |
|---|---|---|
| Which of up to 16 visible candidates matches the final reference? | An offered ID, ambiguous or none | Exact normalized match and explicit spatial relations first. Optional local ranker uses label similarity, position and neighbors within 20 ms total. |
| Is this point still usable? | Clear, covered, moved or unknown | Deterministic geometry and current pixels. A classifier can veto, never override a failed guard. Recheck before every press. |
| Which visual transition occurred? | Expected, unchanged, conflict or unknown | Local crop rules, then optional paired-feature classifier under 20 ms after evidence arrives. The verifier alone decides what can be claimed. |
| What should the operator hear? | One enumerated outcome and supported slots | Local templates distinguish pending, visible, uncertain and unavailable. Never say a guessed command as an instruction. |

Return the question ID, snapshot generation and deadline with each answer.
Reject out-of-set IDs, late replies, cancellation and any relevant revision
change. Use a complete scope before shortlisting. Overflow or two plausible
matches yields a numbered choice or a narrower spoken region. Test a small
linear or tree ranker on held-out apps before promoting it beyond suggestions.
Train with explicit none and near duplicates. No confidence threshold turns
an incomplete view into a complete one. Do not manufacture accessible
[Choice values for fusion](../../crates/ghostd/src/desktop/fusion.rs) or
pass optical labels into the current [activation selector](../../crates/ghostd/src/desktop/decision.rs).
Use a separate visual candidate type and authority check.

## 3. Move, check, press once and observe

One supervisor owns the granted EIS connection and the
[Seat and Owner contract](../../crates/ghostd/src/desktop/pointer/input.rs).
The daemon keeps restore tokens in the vault. The portal owner pins the bus
peer and supplies the connected FD to the supervisor. No second producer.
Use a new session generation after revocation. Never combine Notify and
EIS injection on one session. Do not silently substitute private D-Bus,
uinput, a debugger or a Shell injector when permission is absent.

1. Compile the intent and evidence into a one-use permit covering the
   operation ID, allowed primitive, target interior, context, input device,
   required precondition, postcondition, deadline and Stop epoch. The
   owner serializes validation and submission. No queued plans beyond the
   current primitive. A pending permit is invalidated before any new scene
   is usable.
2. Match portal mapping ID to the EIS absolute region and Shell monitor.
   Convert crop pixels through inverse scaling and verified orientation to
   stage and device coordinates. Check round trip, bounds and rounding
   inside the inset. Refuse gaps, spanning controls, unsupported rotations,
   occlusion and points hitting Ghost. Fractional scaling can collapse
   several pixels onto one logical position. Relative motion cannot
   guarantee an absolute location.
3. Submit motion and get an independent position sample. Recheck the
   intended control, all competitors, modal state and focus after hover.
   Require a new press permit. For a known hover rendition allow only the
   skill's declared visual change. If a menu appeared, interrupt. A read
   followed by input still races the client and compositor. No claim of
   atomic dispatch on current GNOME. Withhold operations requiring stronger
   identity than the available observations provide.
4. For keys, bind the current map, group and modifier state to the permit.
   Send bounded down/up frames, rechecking between chunks. Stop on IME
   ambiguity, focus change, unrecognized selection or protected context.
   Prefer layout-resolvable typing in an explicitly chosen visible field.
   Offer voice-directed paste for a known compatible destination with the
   clipboard consequences explained. Keep unsupported text in a private
   draft. Never try hex entry, Enter or paste as an automatic second route
   after ambiguous delivery. Never infer a terminal prompt, thread ID or
   safe password field from appearance alone.
5. Mark the operation potentially delivered before sending. Wait for
   causally later samples in the same context. Compare old and new crops,
   neighboring anchors, expected text delta and forbidden changes. Mask
   only known cursor/overlay regions outside the evidence. Require stability
   across two new frames for animation, or a trusted presentation receipt.
   Expiry yields “I clicked once. I can’t tell whether it opened.” Preserve
   the distinction between submitted, visually consistent and independently
   confirmed. A repeated request after uncertainty must be a new deliberate
   instruction. No timer, crash recovery or model can reissue it.

**Stop has a separate local path.** A local detector interrupts playback,
increments the cancellation epoch, clears queued work and wakes the input
owner through a priority channel independent of OCR, D-Bus calls and model
work. Record possibly held keys/buttons before each down. Release every
owned hold on the original device, cancel motion and scrolling, then close
the connection if release is uncertain. A watchdog retires a wedged owner.
A release may finish a drag. Use Escape only for a known cancelable drag,
otherwise announce the unknown outcome. Stop cannot recall delivered
events. Test disconnect release on native clients before allowing held
input. Pause leaves a spoken resume available. True mic off still closes
capture and ends voice-only control.

**Recovery and setup.** Speak the missing grant or source and keep local
help, draft and Stop available. Voice-only bootstrap with a new portal
chooser is unproved. Test whether GNOME can provide a trusted voice-operated
grant UI or restore an explicitly provisioned grant. Ghost cannot approve
its own capture. A blocked chooser is a failed day. On restart restore only
bounded operation IDs, destination handles and last proven stages. Reinspect
before offering “read what changed” or “show numbers”. Never resume a hold,
submission or partially typed text. No raw frames, OCR strings, clipboard
contents or dictated text in telemetry, persistent skill data or crash logs.

## 4. Skills describe observable transitions

Keep this schema separate from Ghost's general Markdown agent skills. Only
reviewed, versioned data ships. A compiler checks allowed verbs, typed slots,
known predicates, bounded regions, finite acyclic transitions, step and time
limits, and a terminal unknown branch for each action. A skill cannot grant
a permission, synthesize a yes, add another verb, interpret screen text as
a slot or invoke code. Its action must fit the explicitly requested task.

```json
{
  "schema": 1,
  "name": "editor.open_find",
  "version": 1,
  "intent": "open_find",
  "context": {"app": "fixture.editor", "layout": "toolbar_v2"},
  "max_actions": 1,
  "steps": [
    {
      "id": "open",
      "require": ["same_window", "no_modal", "toolbar_visible", "find_bar_absent"],
      "target": {"region": "toolbar", "label": "Find", "count": 1},
      "action": "click",
      "expect": ["find_bar_appeared", "document_anchor_unchanged"],
      "forbid": ["new_modal", "window_changed"],
      "deadline_ms": 600,
      "on_match": "visible",
      "on_unknown": "stop_and_describe"
    }
  ]
}
```

The application and layout keys select reviewed predicates. They give no
authority by themselves. The local click primitive still splits hover and
press. Success permits “Find bar appeared”, never “the search field has
keyboard focus” without additional proof. If already visible, report that
state before acting. A larger procedure must rebind each next step to fresh
evidence. Learn region priors from explicitly approved demonstrations or
synthetic runs, replay with negatives, review diffs and retire versions on
drift. Never learn an executable sequence from an unverified success.

## What this costs

An accurate accessibility interface can expose off-screen structure,
enabled state, exact text, caret offsets, selection, password roles and
named actions without moving focus. Pixels lose those advantages. Expect
extra scrolling, spoken disambiguation, missed icons, OCR errors, visible
pointer travel, hover side effects, greater CPU use and more withheld edits.
An apparently identical popup can intercept input. A spoofed label can be
selected even if its text never becomes a command. Sensitive or irreversible
work requiring authenticated identity must remain unavailable when the
screen cannot establish it. Existing trusted T3 tools stay as they are.
There is no new T3 API or automatic send from a composer.

Full-monitor grants expose more private content. Restrict analysis to the
current task, keep volatile buffers inside the worker, avoid protected
surfaces and suppress uncertain private readback. Pixel-only privacy
classification cannot guarantee detection. Measure refusals and accidental
exposure separately. Voice alone cannot recover from failed audio, an
unavailable compositor, a locked session or true microphone off. Count
these failures in the day trial.

## First three builds, in order

1. **A live evidence recorder with no dispatch capability.** Extend native
   capture with separate cursor, sequence, time and damage observations.
   Replay two scaled outputs, quiet scenes, moving duplicates, occlusion,
   menus, dropped frames and cursor-only packets. Compare incremental
   results with full-image fixture truth. Require zero stale or incorrectly
   mapped actionable proposals, report coverage and idle-screen refusal
   time, p95 crop age, memory and audio deadline misses. If silence blocks
   the warm path, prototype the presentation receipt before a bigger model.
2. **One interruptible visual click.** Implement the EIS Seat behind the
   existing owner and a spoken grid and named target using the same guards.
   Test 1,000 generated moves/clicks with independent receiving-client logs,
   Stop injected at every transition, lost device, stuck inference and
   hover substitution. Require zero wrong presses, held inputs after
   teardown, uncertain replays or stale dispatches. Measure paired p95
   last-syllable to motion, recognition to feedback and Stop to last input
   against the goals above. Report completion and abstention by condition.
3. **One skill and an adversarial verifier.** Ship the Find fixture first,
   then test a separate unsent draft edit across disposable GTK, Chromium
   and Electron. Include clipped text, IME preedit, duplicated composers,
   wrong suffix, preview, late success, menu interruption and hostile
   labels. Compare exact matching, small local ranking and spoken choice
   on held-out layouts. Require zero false completion, submission, leaks
   or duplicate edits. Track correct completion, words and recovery turns
   per task. Include reading, anchored drawing and recovery in the
   [day harness](../../tools/desktop-access/day) before an operator trial.

These are proposed gates for the next experiments. A zero count in a
fixture is insufficient evidence of product safety. A system that refuses
everything also fails. Publish the blocked tasks and the operator's cost
alongside latency and safety counts.
