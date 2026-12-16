# Seat actions on SwayFX

16 December 2026. The disposable headless session used SwayFX 0.6.1, SceneFX 0.5
and wlroots 0.20.2. The primary output was 800 × 600 at 1×. The second output
was 1600 × 1200 at 2×, with logical origin `(800, 0)`. Accessibility was off.
The synthetic panel reserved 28 logical pixels on each output. The native
stack ran on `20c66260` and `c0238f96` with the same fixtures and outputs.
Both runs of the existing stack driver passed with its plain-theme color
expectations. The newer Dracula theme uses pink and cyan for the same marks.

## Compositor stack

| Action | Observed result |
|---|---|
| Tile left and right | The respective logical rectangles were `(0, 28, 400, 572)` and `(400, 28, 400, 572)`. Pairing placed both windows in those rectangles. |
| Fullscreen | The board occupied `(0, 0, 800, 600)` and the compositor's fullscreen layer named the board surface. Exiting restored its half. |
| Move across scales | The board retained its surface identity after moving to the 2× output. Its geometry fit in that output's usable logical rectangle, `(800, 28, 800, 572)`. |
| Raise and close | Raising the target brought it to focus and the top of its output's stack. The named board disappeared and chat remained open. |
| Draw and clear | Two strokes were reported on a fresh committed frame of the 2× output. Hiding speech feedback kept both. Clearing the marks produced a fresh frame reporting zero annotation layers. The independent screenshot checks also verified the anchor followed its window and the plain capture excluded the marks. |
| Scroll | Three wheel batches of ten detents moved the chat to offsets 10, 20 and 20. The clean viewport pixels were identical across the final batch. |
| Drag and Stop | For the GTK gesture drag, Stop produced one release with the drop flag false. The subsequent explicit drag produced one successful release. For a native Wayland data-device drag, Stop cancelled the active source and the next explicit drop reached the target once. |

The old stack already proved floating layouts, a gesture drag, vertical wheel
input and anchored overlays. The checked worker operations extend these with
real fullscreen, target and path binding, settled page results, and a receipt
for strokes composited on a specific output frame. The pending data source
must be destroyed on Stop along with the Wayland grab. Ending only the grab
left the old source active and the next native drag aborted the compositor in
the initial trial. The passing trial exercised both Stop and the next drop.

## Typed worker lab

`checked_actions_in_compositor_stack` passed in 12.1 seconds against the
Dracula session. Each checked action produced a frame sampled after input.
From submission to verification, left and right tiling took 65 and 37 ms,
pairing 35 ms, raising 32 ms, entering fullscreen 63 ms, moving to 2× 53 ms
and closing only the named board 68 ms.

The held gesture drag took 1,528 ms including its 650 ms hold. A separate
held drag cancelled by Stop reported a release with no drop. The native
Wayland test cancelled a data drag after its start, then delivered and
visually verified one drop in 935 ms. The three wheel pages returned
`moved, moved, unchanged` in 230, 231 and 462 ms. The final page occupied
the same pixels, as confirmed by the fresh arrival of an identical frame.

The worker rendered a note, ring, arrow and numbered mark. At 2× the
independent screenshot's ring pixel was Dracula pink while the same pixel
in Ghost's clean frame remained white. Clearing returned the displayed
pixel to white and the compositor reported no annotation layers.

The first typed trial refused a drag on the still board. The capture
reuses identical pixel storage and records the new sample on the arrival,
so the stored frame's original timestamp stayed old. The checked actions
now confirm that the arrival and compositor stamp identify the same
committed frame. This also supplies fresh proof when a wheel page makes
no change.

## Live window-management scenario

The prior run records `demo-01-managing-windows` at 0 of 13.
[Cycle 1 scorecard](2026-12-16-skydive-real-cycle-1.md)

Run `20261216T111445Z` used `af9dad12` in the dev profile, with Kokoro,
Parakeet and live TypeSafe Jev. The spoken loop's verified outcomes were
also checked on the compositor scene independently of the worker receipt.
The scenario score remained 0 of 13, with 0 wrong actions and all 13 steps
blocked. The focused scorer recorded those blocked steps in its run ledger.

| Step | Spoken result and external observation |
|---|---|
| 2 | The left tile was submitted. The Notes window presented at `(0, 28, 423, 572)`, 23 pixels wider than the usable half. The worker reported the result as unverified. |
| 4 | “Move this over to my other monitor” moved the focused Notes surface to `(800, 28, 423, 572)` on output 4 at 2×. The worker verified the move 243 ms after submission. |
| 8 | “Make this full screen” placed that focused Notes surface at `(800, 0, 800, 600)`, matching all of output 4. The worker verified fullscreen 229 ms after submission. |

The scenario on the standalone branch uses absolute geometry from its scripted
1920 × 1080 primary and 2560 × 1440
secondary. It expects the left half at `(0, 0, 960, 1080)` and the right at
`(960, 0, 960, 1080)`. The headless seat reports the logical rectangles
above. Step 4 expects Notes to move to monitor 1 after step 3 would focus
Browser. Step 9 expects Notes to close after step 8 asks to fullscreen
Browser. Step 10 expects Browser on monitor 1 at 2× without a matching
browser move in the preceding script. The harness owner corrected the
references and reads compositor geometry in the integration fixtures.

The drawing fixture's missing converter was reproduced with system Python.
The private build already has `gi._gi_cairo`. The scenario fixture had been
importing the system `gi` package without adding the converter's directory
to its package path. The harness's fix gives the fixture the converter
from its disposable prefix. The stack's drawing fixture already loads it
that way.

## Checks

`cargo fmt --check`, `cargo clippy -p ghostd --all-targets -- -D warnings`
and `cargo nextest run -p ghostd` passed. Nextest ran 764 routine tests.
The ignored native worker test also passed in a separate disposable session.
The coordinator's integration run covers all 26 scenarios with the updated
voice routes and fixtures.
