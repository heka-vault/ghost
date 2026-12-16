# The seat: the right window, protected fields, fast looks, fewer refusals, small text

16 December 2026 · issue #259, loop 1 (seat) ·
[Rig](../../tools/desktop-access/e2e/README.md) ·
[Protocol v2](../../compositor/README.md#bound-input-protocol-v2-16-december) ·
[Earlier end-to-end runs](2026-12-15-end-to-end.md)

Both runs: the release build, a disposable headless SwayFX 0.6.1 session
(Dracula, plain view) with outputs 800 × 600 at 1× and 1600 × 1200 at 2×,
Kokoro speech through Parakeet, the coordinator's seat loop, the fixture
Jev (a confident answer after 90 ms; nothing left the machine), on the
shared workstation. Other agents' builds and another agent's end-to-end run
were going during both, so absolute times carry that load. **Before** is
`origin/main` at eea9b61b on its own compositor build; **after** is this
branch at 8a9d4ee0 on its compositor rebuilt from clean. Each fix below is
measured on the same plan: 200 × "Click Save draft" and the eleven other
requests of `tools/desktop-access/e2e/run.sh PREFIX --release --clicks 200`.
An earlier after-run at 4c0d41d8 (before the typing and crop fixes below)
gave pointer motion 318 / 664 ms and the same 200 of 200.

## 1. A request acts only on the window it resolved to

In the first real scenario run, "Write a launch note in the Typefully
draft" typed into the Gmail reply that had focus, and only the ledger's
field record noticed. Now:

- **Bound in the compositor.** Every input names the surface it resolved
  to (protocol v2, a ninth request word and a target box). TEXT, KEY and
  TAP must match the keyboard destination; a press, a scroll or a wheel
  must match the surface under the pointer and land inside its box. The
  compositor checks this in the same permit as the input, on its own event
  loop, and refuses (nothing delivered) rather than redirect. Zero is
  refused, so an unbound input is impossible.
- **The named window first.** A typed request that names a window ("in the
  Typefully draft", "in the terminal", "the one on the left") carries that
  phrase to the worker (`seat::typed_request`; never in literal
  dictation). The worker finds the one window it names in the compositor's
  scene by application id, title words (allowing a misheard name:
  "typeflea" finds Typefully) or position, brings it to the front, sees it
  focused, and binds the text to its keyboard surface. No window, or more
  than one, is refused with a plain reason ("I don't see typeflea draft
  open, so I didn't type anything."; "I see 2 windows that could be …").
- **Verified where it landed.** After the editor's serial moves, the
  surface must still have the keyboard, its pixels must have changed on a
  plain view made after the text, and no other window's pixels may have
  (beyond a caret's worth); otherwise the step is unverified and says so.

| Scenario step | Before | After |
|---|---|---|
| accept-01 step 3, "Write a launch note in the Typefully draft." | "Typed." into **Gmail's reply** (`reply_body` = "a launch note in the typeflea draft.") | Typefully found ("typeflea" for Typefully) and brought to the front; it has no draft open (step 2 failed in routing), so: "There's no text field in focus in typeflea draft." **Gmail's reply untouched** (`reply_body` = "") |

Tests that do not depend on a scenario:

- the stack lab (`seat.py`, `wrong_window`): two GTK windows with identical
  fields; text bound to A while B has focus is refused; a key bound to A
  is refused; a window opening on top between resolution and delivery
  makes the bound text refused; a press bound to A over another window is
  refused; text bound to the focused field lands exactly. Result: 3 / 3 refused with nothing delivered, and the bound text exact (stack lab below).
- `seat::tests`: the destination phrase split off typed text, literal
  dictation never carrying one, resolution to one window or none, and
  identical windows never guessed between;
  `compositor::wire::tests::every_input_carries_its_binding_in_the_header`.

## 2. Protected fields

Until now every crop was classified clear. Now:

- The compositor reports, per surface, whether a text input is enabled and
  its content purpose and hints (FIELDS, and with every plain view for its
  own frame), and flags a protected input (password or PIN purpose, hidden
  or sensitive hint) and a password manager by application identity.
- The worker and OCR add what the protocol cannot say, from pixels: rows
  of masked characters (solid discs, touching discs split at their
  pinches, and runs of identical asterisks), and the field beside or below
  a label naming a secret (password, passcode, PIN in capitals, card
  number, CVV, security code, secret, token, API key, private key,
  recovery code).
- Protected rectangles are masked before OCR and their words are dropped
  after it, so they never reach the evidence map, a log or the ledger; the
  ledger's frames are painted over. Typing into a protected input is
  refused before anything is sent.
- A crop for Jev is judged on every pixel it would send: a protected
  rectangle beside the target is painted over and the crop is sent; one
  over the target, or an area that could not be classified, withholds the
  crop and the decision rests on text and geometry.

Detector on generated forms
([fixtures.py](../../tools/desktop-access/stack/fixtures.py), `cargo test -p
ghostd --lib native_protected_field_detection -- --ignored --nocapture`).
Thresholds were chosen on the tune split only. "held" was measured once
before a second round of tuning and is regenerated here; "fresh" is a seed
never looked at while tuning:

| split | fields | false negatives | false positives | secrets read from pixels | read when the compositor reports the field |
|---|---:|---:|---:|---:|---:|
| tune | 333 | 16 / 194 (8.2 %) | 0 / 139 (0.0 %) | 1 | 0 |
| held, regenerated | 737 | 36 / 423 (8.5 %) | 20 / 314 (6.4 %) | 2 | 0 |
| **fresh, never tuned on** | 768 | **44 / 438 (10.0 %)** | **35 / 330 (10.6 %)** | 1 | 0 |
| held, first measurement (before the second round) | 772 | 67 / 447 (15.0 %) | 70 / 325 (21.5 %) | 2 | 0 |

On the fresh split by kind: masked fields of bullets 93 of 108 found, PIN
dots 92 of 113, labelled plaintext secrets 110 of 112, ordinary fields a
hostile page labels "Password" 99 of 105; wrongly flagged: 13 of 108
ellipses, 16 of 113 bulleted list items, 6 of 109 ordinary fields. A false
positive only withholds or paints over a crop; a false negative on a field
the compositor reports is still caught by the report.

Not covered from pixels: a plaintext secret with no label naming it, a
label OCR does not read (a small "CVV" sometimes reads as nothing), and
masks of tiny ASCII asterisks. A focused input that declares its purpose
(GTK password entries, Chromium with text-input-v3) is covered by the
compositor's report regardless.

Tests: `a_password_field_beside_a_requested_button_is_masked_out_of_the_crop`,
`a_crop_is_judged_by_what_is_protected_in_it`,
`masked_rectangles_never_reach_the_page`,
`a_labelled_field_loses_its_words_and_nothing_else` (a hostile page that
labels an ordinary field "Password" loses that field's words and crop
only), `rows_of_ring_letters_are_not_bullets`, and the native detector run,
which asserts no secret is read when the compositor reports it.

## 3. Speed of a look

Three causes, all fixed:

- **One pair per request.** PAIRED with output zero pairs every output in
  one request (one pending pair per output slot), so the two outputs no
  longer take turns.
- **Structural epoch.** The compositor's epoch moved on every client commit
  (a caret blink, the repaint that answers a plain view), and every epoch
  started a new evidence generation: the map was rebuilt and every output
  read again by OCR. It now moves for structure only (surfaces, places,
  focus, grabs, outputs, the window list without titles).
- **An empty output is read.** An output with nothing on it never had
  current text, so every Look waited for the 900 ms fallback. A whole read
  that found nothing is now current.

The views are also kept warm: after a Look or a bubble the seat asks for a
fresh pair of every output every 150 ms for 2.5 s, and a Look on an
unchanged screen keeps its view number.

Look duration in the worker (ms, median / p95):

| | before | after |
|---|---:|---:|
| every Look | 1015 / 1810 (224) | **18 / 33** (400) |
| warm (within 2.5 s of a Look or bubble) | — (no warming) | 18 / 27 (191) |
| not warm (the evidence map kept from the last request) | — | 18 / 42 (209) |
| the session's first Look | 1813 | 635 |

Click stages, 200 clicks, ms after the last syllable (median / p95):

| stage | before | after |
|---|---:|---:|
| final words | 557 / 1366 | 225 / 488 |
| Jev target | 984 / 2917 | 316 / 590 |
| pointer motion | **995 / 2818** | **321 / 625** |
| input delivered | 1014 / 2841 | 335 / 632 |
| effect verified | 1019 / 2850 | 353 / 658 |
| first feedback | 1142 / 3177 | 455 / 770 |

Against the 300 ms target from the last syllable to the pointer moving, the
median is 21 ms over and the p95 325 ms over. In the median click the time
is the recognizer (speech end about 80 ms after the last syllable, final
words at 225 ms), the fixture Jev's 90 ms for the target, and about 5 ms in
the seat from the decision to the pointer moving. The p95 is the recognizer
under load (final words p95 488 ms) and the same 90 ms. Final words were faster after than
before partly because the worker no longer re-reads whole outputs by OCR
while the person speaks, and partly because of the load from other agents,
which this report cannot separate.

The first click of a session (cold): before, it failed ("I can't see the
screen right now": a 4.7 s look); after, it was verified with the pointer
moving 1107 ms after the last syllable (the session's first Look took 635
ms and the target question waited for it).

The privacy check runs before the effect question and adds to the time
before Ghost's sentence: after a click the gap from local verification to
the first feedback was about 100 ms (123 before); after a window move or a
launch, whose crops are large and whose text may not be read yet, it waits
up to 300 ms for the evidence's own OCR and then reads the crop itself.
First feedback after "Open the calculator" was 1278 ms (838 before); after
"Tile this" 1294 (1722) and "Move this" 943 (2583), where the faster Look
outweighs it.

## 4. Refused steps

| | before | after |
|---|---:|---:|
| click requests | 200 | 200 |
| verified | 192 | 200 |
| failed with nothing pressed, the person asked to repeat | 8 (4.0 per 100) | **0** |
| attempts refused before input (all, incl. those the coordinator recovered with a second look) | 5 of 197 (2.5 per 100) | 1 of 204 (0.5 per 100) |
| stale targets renewed by the worker without asking the person | — | 2 |

The one refused attempt after found no current export to inspect within
four tries; the coordinator looked again and the click was verified. The
earlier after-run at 4c0d41d8 had 0 refused attempts in 200.

The causes: the session settling and the plain-view repaints moved the
scene epoch (now structural); an INSPECT on the capture's export was
refused because the compositor already had a newer one, which said nothing
about the target (now asked again on the newer export); a displayed-only
export refreshed the stamp but not the evidence, so a target went
"quiet" (now the click asks for a plain view while it waits); and a change
beside the target (a status line) made the ticket stale. A stale ticket is
renewed once for the same words on current evidence, and nothing is ever
pressed on evidence that is not current. Before, all eight failures asked
the person to repeat themselves ("I can't see the screen right now" ×4, "I
don't see save draft" ×3, one more); after, none did.

The rest of the plan, before → after: the T3 stand-in's "Send it", "Open
the sidebar" and "Switch to the thread about release notes" went from
failed or refused to verified, and the T3 audit (one send, no Enter) from
failed to ok.

The ledger's other refused step, demo-02 step 2 ("write the three claims he
just made next to him"), was refused before any input with "The screen
changed before I could act. Say it again." The compositor refuses the text
because the window in focus has no text field it can go into; Ghost now
says "There's no text field in focus." and does not ask the person to
repeat. The step still fails: it asks for words drawn beside the speaker,
an annotation, not typing (routing, not the seat).

## 5. Small text

The case that failed on screen is Dracula's light labels on dark buttons
inside a light window. OCR found a dark surface only from rows with a run
of 16 equal pixels, and a small button's padding and letter gaps are
shorter than that: at 10 to 16 pixels those labels read as nothing. OCR now
also finds a dark surface as one connected region of near-equal grey with
light paper beside it, and turns it (and the holes in its letters) into
paper with dark ink. A 1× output (from the compositor's output scale) is
read at twice the size.

Recall of generated button labels (`native_small_text_recall`; 36 words
per size and theme; a word counts when OCR returns it exactly inside its
button):

| size px | Dracula before | Dracula after (1× read / 2×) | light before | light after (1× / 2×) | dark buttons in a light window before | after (1× / 2×) |
|---:|---:|---:|---:|---:|---:|---:|
| 10 | 81 % | 81 % / **100 %** | 92 % | 92 % / **100 %** | 0 % | 78 % / **100 %** |
| 11 | 89 % | 89 % / **100 %** | 100 % | 100 % / **100 %** | 0 % | 94 % / **100 %** |
| 12 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 0 % | 89 % / **89 %** |
| 13 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 0 % | 100 % / **100 %** |
| 14 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 0 % | 100 % / **94 %** |
| 15 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 17 % | 78 % / **100 %** |
| 16 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 17 % | 100 % / **100 %** |
| 17–24 | 100 % | 100 % / **100 %** | 100 % | 100 % / **100 %** | 100 % | 97–100 % / **97–100 %** |
| all sizes | 529 / 540 | 529 / **540** | 535 / 538 | 535 / **538** | 300 / 540 | 517 / **533** |

"Before" is origin/main's OCR on the same images (always a 1× read).
"After" reads a 1× output at twice the size, the bold column.

The doubled read costs about 1.8 times the OCR time of a whole 800 × 600
page (about 190 → 350 ms here); in the loop OCR reads only changed regions.
Two of the protected-label rules had cost recall and were fixed on the way:
"Pin" (a button that pins a message) is not a PIN label, and a row of
round letters is not a row of bullets.

## Stack lab, compositor rebuilt from clean

`compositor/build PREFIX --lab` from clean (SwayFX 0.6.1, SceneFX 0.5,
wlroots 0.20.2; no warnings from Ghost's files), then
`compositor/session --x-ime PREFIX python3 tools/desktop-access/stack/seat.py PREFIX --lab`
and `compositor/session PREFIX python3 tools/desktop-access/stack/recovery.py`.
The lab's Python clients speak protocol v2 and bind every input to the
surface INSPECT reports on the same frame, as the worker does. The first
run of `seat.py` found a real bug (the X11 text bridge read the binding
words as text; fixed), so the compositor was rebuilt from clean again and
everything below is from that build. The machine's load average was about
50 during the second run (other agents), so the stage times are slower than
[2026-12-15-swayfx.md](2026-12-15-swayfx.md); the first run, lightly
loaded, had Stop at 0.29 / 1.55 ms and redraw to motion at 19.4 / 29.5 ms.

| Check | Result |
|---|---|
| Overlay exclusion: clean exports never carry Ghost's marks | 6 / 6; seven primitives, batch, refusal and clear |
| Clean capture and motion, redraw to delivered motion (ms, median / p95 / max) | 39.7 / 63.9 / 106 (load average 50) |
| A popup invalidates a hover; hit, keyboard and pointer agree; wheel; relative motion and cursor metadata | pass |
| Mixed-scale pointer (2× output) | exact at (200, 100), (400, 300), (600, 500) |
| Stop to release (ms, median / p95 / max) | 29.7 / 57.8 / 58.5 (load); 0.29 / 1.55 / 4.47 on the first run |
| Heartbeat expiry release; focus-changing click; focus loss revokes Shift | 523 ms; down and up; pass |
| Unicode into the eight fixtures (GTK, foot, Electron and Chrome on Wayland, GTK, Electron and Chrome on X11, XTerm) | exact, 6 and 35 characters each |
| **Wrong window**: text, a key and a press bound to one window refused when another has focus or opens on top; identical fields | 3 / 3 refused, nothing delivered; bound text exact |
| Owner death mid-drag | release 1.8 ms after the kill; the seat survived |
| recovery.py: owner killed while holding, replacement, four output transitions, fullscreen, scale and hotplug releases, grab blocked | 3 of 4 runs pass (release 2.5–3.9 ms, restart 146–194 ms); one run's first hover was refused under load (the script never retries) |

## What still fails

Most important first.

1. **The 300 ms target.** The median click moves the pointer 318 ms after
   the last syllable and the p95 664 ms. The seat's own share is a few
   milliseconds; the rest is the recognizer's final words and the target
   question to Jev. Starting the target question on stable partial words
   (the coordinator's part) is the next step.
2. **Feedback after a large crop.** The privacy check waits up to 300 ms for
   the evidence's OCR and then reads the crop itself when a whole window
   was repainted (a move, a launch). A lazy effect question, asked while the
   person already hears the local verification, would take this off the
   turn; that is the coordinator's protocol, not done here.
3. **Pixel detection of protected fields** misses one field in ten on the
   fresh split (tiny ASCII asterisks; a plaintext secret with no label; a
   label OCR does not read) and wrongly withholds one ellipsis or list item
   in ten. Fields that declare their purpose are covered by the compositor.
4. **Small text**: light labels on dark buttons in a light window still
   miss one word in nine at 12 px.
5. **The Typefully scenario as a whole** still fails before step 3: "Open a
   draft … in Typefully" is heard as a request to open an app called "a
   draft" (routing, not the seat).
6. `recovery.py` refused its first hover once in four runs under a load
   average of about 50 (a fresh witness window's damage, or an export over
   100 ms old); it never retries, and passed the other three.
