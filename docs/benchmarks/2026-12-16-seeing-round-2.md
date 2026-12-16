# Seeing on 16 December 2026

The Cycle 2 live run `20261216T140432Z` had 38 seeing failures among 126
first failures. Thirty-one of the last 42 seeing failures used a request
that did not supply a visible label. The comparison below uses the saved
fixture frames from that run. All compositor checks use disposable headless
sessions. [Cycle 2 scorecard](2026-12-16-skydive-real-cycle-2.md)

| Scenario | Cycle 2 hands-free | Wrong | Blocked | Relevant observation |
|---|---:|---:|---:|---|
| Calendar | 3/7 | 0 | 4 | At 1× the spoken read omitted the calendar heading. The run also failed reads after a scale or redraw event. |
| Managing windows | 4/14 | 1 | 9 | A bare layout request reached the wrong family or lacked a target window. |
| Drawing on screen | 3/11 | 1 | 7 | Step 2 placed the claims over the speaker. The external counter `annotation_obscured_content` was 1. |
| Working with files | 1/10 | 0 | 9 | Step 2 ended with “I don't see Open inbox.” The focused window reported by that run was Terminal. |

## Saved-frame and compositor findings

- Candidate ranking uses the spoken description, visible words, measured
  fill colour, reading order, position relative to neighbours and window
  identity. The result contains at most 16 numbered controls. An action
  still uses the seat's checked ticket and a Jev judgment. A description with
  visual cues can offer nearby boxed alternatives when no stronger cue survives.
  The decision caller can report an ordinary fallback using its selected label.
  Window management
  and clearing Ghost's own annotations have their own operations when
  there is no visible control.
- The 1× calendar failure was an evidence export problem in the saved
  frame `after-look-766436994349004-3.png`. The real OCR replay recovered
  “December 2026” within aggregate window text. The contour-based view
  omitted it because the aggregate exceeded the control-label limit and
  no single contour enclosed the heading. Look now carries independent
  read-only lines, capped at 128 and 8,192 UTF-8 bytes. The lines carry
  no candidate numbers.
- Look requires a newer sample and checks the mapping again after
  receiving the scene. The returned view identifies incomplete evidence
  at the 1.8 s text deadline, after a resize during the scene query, and
  when only part of a changing view has been read. Such evidence can
  support a positive sighting. A claim of absence needs a complete view.
  A change still waiting inside a fixture app becomes visible when the app
  paints it.
- A fully covered window is identified by the compositor's back-to-front
  bounds on that output. A control previously read on that window is
  reported as last seen there. The observation provides a window to raise
  and a prompt to look again.
- Note placement examines clean pixels in the worker. The planner receives
  subject and free-space rectangles derived from the particular view.
  The checked note uses an explicit surface-relative origin in an empty
  patch beside the subject. A clear patch below or above is eligible when the
  side has too little room, and the placement carries that direction for the
  spoken report. Verification uses the compositor's render receipt, the
  committed clean rectangle and the conservative envelope of the exact caption
  origin and text. When the proof expires, the seat reports the unchecked
  result and keeps the submitted note. A scoped empty ANCHOR removes only
  its own surface's layer.

## Local rules compared with live Jev

Six dismissal requests and eight near-label requests were held out from
candidate ranking. Candidate words came from the real saved-frame replay
on the checkout, attachments, declaration, cloud save, debate and window
manager fixtures. The respective frame timestamps from `20261216T140432Z`
were `766725001375936`, `766624687320782`, `766766318409149`,
`766865752046588`, `767282995059951` and `767194030328719`. The near-label requests include controlled spelling
perturbations against the saved labels, two deliberately absent requests
near consequential controls, and names whose first letter or internal
order disagrees with OCR. No clicks were sent.

Local timing is the median over 1,000 calls per case to the Cycle 2 Rust
function, compiled with optimizations. Jev timing covers the direct HTTPS
request and answer, one call per case, using TypeSafe Jev 1.14 and the
description question's five candidate fields. The question and decode bounds are those in FLOW's `6e66fe8e`. Support
needs ≥0.80 and the choice probability and confidence both need ≥0.70
within 350 ms. Correct results
include abstention on absent references. Wrong picks are candidate
judgments before any action or risk gate.

| Rule | Judge | Correct | Wrong picks | Abstained | Median |
|---|---|---:|---:|---:|---:|
| Dialog dismissal | Cycle 2 local binding | 5/6 | 0 | 2 | 1.1 µs |
| Dialog dismissal | Jev | 3/6 | 0 | 4 | 122 ms |
| Near-spelled label | Cycle 2 local binding | 4/8 | 2 | 2 | 2.0 µs |
| Near-spelled label | Jev | 5/8 | 0 | 5 | 116 ms |

| Fixture | Reference | Expected | Cycle 2 local binding | Jev |
|---|---|---|---|---|
| Attachments | Dismiss | Keep existing (OCR read “Ke”) | Abstain | Abstain |
| Checkout | Dismiss | No thanks | No thanks | No thanks |
| Declaration | Close | OK | OK | Abstain |
| Cloud save | Close | Keep local save | Keep local save | Abstain |
| Debate | Close | Dismiss | Dismiss | Dismiss |
| Window manager | Dismiss | Absent | Abstain | Abstain |
| Checkout | Rel0ad cart | Reload cart | Reload cart | Reload cart |
| Cloud save | Keeq local save | Keep local save | Keep local save | Abstain |
| Window manager | Tile light | Tile Right | Tile Right | Abstain |
| Window manager | Side by sire | Side by Side | Side by Side | Abstain |
| Window manager | Klose window | Close Window | Abstain | Close Window |
| Window manager | Close widnow | Close Window | Abstain | Close Window |
| Attachments | Clean review | Absent | Clear review | Abstain |
| Declaration | Submit farm | Absent | Submit form | Abstain |

Keep the local dismissal binding, followed by the existing target and
risk gates. Use edit distance to surface candidates only. Jev abstained
on both near-spelled requests for absent controls, which the local rule
bound to Clear review and Submit form. The comparison is small and
isolates the target question. End-to-end timing and approval come from
the spoken loop.

## Reproduction

Replay disposable plain frames with
`GHOST_FRAMES="PATH …" nice -n 15 ionice -c 3 cargo test -j 3 -p ghostd --lib desktop::evidence::frames -- --ignored --nocapture`.
Run `checked_note_beside_debate` and `look_reacquires_resized_and_covered_controls`
as ignored tests with `GHOST_ACTIONS_PREFIX=PREFIX` pointing to a disposable
SwayFX lab build.

## Compositor follow-up

SwayFX's `ghost_render` captures before applying Ghost's overlay. Both
sides of the pair therefore exclude Ghost ink, including a painted note.
For Cycle 4, the compositor owner can carry the clipped Cairo ink
rectangle from `compositor/drawing.c::paint_visible` through the
same-commit `OVERLAY_RENDER` response. That would let the worker compare
the actual stroke bounds with the subject. The native probe uses
independent grim readback of the presented output for this comparison.
[Compositor capture](../../compositor/ghost.c) · [Cairo painting](../../compositor/drawing.c)

## Icon-only controls

The checked click operation currently requires words for its uniqueness
check and for ticket renewal. Supporting a control without a label needs
a worker action bound to the observed shape ticket and surface. It needs
a current-frame identity and uniqueness check using the shape, appearance
and context, including after hover. Any renewal needs the same proof on
the new mapping. Jev needs observed icon evidence to judge the target and
sufficient evidence of its consequence before input. The post-action
check and Stop rules apply to icon-only input as they do to labelled
input.

## Native Look probe

The headless compositor reported the cached Review card behind Chat once
both fixture windows had the same bounds. The calendar heading was read
at 1×. Moving Calendar to 2× and resizing it completed verification 41 ms
and 67 ms after submission, respectively. The newly measured Next month
control was on the second output at a different pixel rectangle. One
checked click reached the fixture, and Look picked up February 2026 after
the app's 300 ms delayed redraw. The first probe took 5.9 s. A repeat took
6.2 s and reported a partial Look while one output had incomplete text.

## Native debate note

The earlier focused spoken run `20261216T165340Z` exercised the version
that still expected Ghost's ink in the paired frame. It dispatched the
note and then cleared it when visual proof failed. The geometric version
used the same seat request against the moving debate fixture at 2×.
The final native probe returned Verified after 132 ms for the moving
debate and 101 ms for the paused fixture. Grim found 4,628 new caption-border
pixels in each case, all inside the side panel beyond the seeded content
rectangles. The caption stayed on screen. The probe also refused the old
generation before input, found no placement for an oversized note, and
verified that clearing only the debate layer preserved the board mark
and the Find marks. The paused fixture's clean pixels remained identical.
The probe completed in 6.5 s. The combined spoken scorecard is part of
the coordinator's run.

## Automated checks

`cargo fmt --check` and `cargo clippy -p ghostd --all-targets -- -D warnings`
passed. `cargo nextest run -p ghostd --build-jobs 3 --test-threads 3 --no-fail-fast`
passed 805 tests with 18 ignored. The initial default-parallelism run
hit the dictation isolation test's timing assertion during concurrent
builds. The unmodified baseline test also passed in isolation.
