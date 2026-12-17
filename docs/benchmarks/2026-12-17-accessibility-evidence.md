# Accessibility as evidence, measured on and off

17 December 2026, cycle 5 of the Ghost Desktop loop (issue #259, epic #216).
Branch `t3/loop5-access`, started from `t3/loop5-outcomes` at `e81cb7f3`.
The operator's decision (16 December): Ghost Desktop may turn accessibility
on in its own session; it is evidence about what is inside a window, never
the way Ghost acts, nothing may fail without it, and every measurement has an
arm with it on and an arm with it off. No Cua, no browser debugging interface.

All of this ran in disposable sessions on fixture content, under the shared
lab lock on cores 8 to 11, while other agents built on cores 0 to 7. **The
machine's load was 13 to 37 during every run**, so every Look time below is
inflated (a Look took about 1.8 s; cached repeats 20 to 560 ms) and the
small timing differences between arms are within the noise. A quiet repeat
of the read-against-Look table is still owed (see "Not done").

## The switch

`GHOST_DESKTOP_ACCESSIBILITY=on|off`, off by default, the one name agreed
with HARNESS. It is read by the session start (`compositor/session`, the
installed launcher `compositor/install/launch.py`), Ghost's launcher
(`compositor/open.c`) and the worker (`desktop::structure::enabled`).

- **Off** behaves as before: `GTK_A11Y=none`, no bus, the worker never
  connects or asks (`structure::shared()` is `None`, `structural_offers`
  returns at once without asking for a receipt). Tested:
  `off_means_no_source`.
- **On** in Ghost's own session starts a private accessibility bus
  (`dbus-daemon` with its own configuration in the session's folder, no
  service activation, nothing listening outside the folder) and
  `at-spi2-registryd` on it, and gives the applications
  `AT_SPI_BUS_ADDRESS`. There is still no session bus.
- **On** in the installed session (the person's own session bus already
  carries the accessibility bus, and that session never set
  `GTK_A11Y=none`): the switch decides whether Ghost's worker reads it and
  whether Chromium and Qt are asked to build their trees.

What each family needs, found by trying each in the session:

| Family | Exposes its tree with the switch on | What it took |
|---|---|---|
| GTK 4 (Text Editor, Calculator, Files, the stand-ins) | yes | `AT_SPI_BUS_ADDRESS`, no `GTK_A11Y=none` |
| Qt 6 | not run (no Qt application in the rig) | `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1` is set: with no session bus Qt cannot read `org.a11y.Status` |
| Chrome 158 | only its frame (2 nodes) without a switch; the whole page with it | `--force-renderer-accessibility`. `ACCESSIBILITY_ENABLED=1` and `GNOME_ACCESSIBILITY=1` alone expose only the window; the standard signal (`org.a11y.Status`) needs a session bus Ghost's session does not have |
| Electron 44 (the T3 stand-ins) | as Chrome | the same switch |
| Firefox | **untested**: the snap build does not start in the isolated session ("not a snap cgroup") and no other build is installed | `GNOME_ACCESSIBILITY=1` is set |
| foot | no tree at all | foot has no accessibility support; terminals stay with pixels |

The browser switch is added in Ghost's own launcher (`compositor/open.c`)
beside the existing first-run switches, only when the switch is on: to a
Chromium-family browser opened with an address, and to a Chromium desktop
entry opened plainly, where it adds that one switch and none of the
first-run switches, so the two arms differ by accessibility alone. The rig's
own Electron stand-ins (`t3_threads.py`, the e2e T3 window) take the same
switch when it is on. No debugging port, no extension.

## The structure source

`crates/ghostd/src/desktop/structure/` (new): one window at a time, read-only.

- **Bound by agreement.** The application's connection on the bus belongs
  to the window's process (asked of the bus daemon, never the application);
  one of its top-level frames has the window's size, and is the active one
  exactly when the compositor says the window has focus; every node kept
  lies inside the window. The size is tried against the window's toplevel
  surface from a current receipt (Chromium and Electron measure from it,
  their own shadow included), then the compositor's content box (GTK 4
  measures from its window geometry, inside its shadow), then the model's
  bounds. Otherwise nothing.
- **Scale from the application itself.** A page whose own bounds fit the
  window only once divided by the output's scale is read divided by it
  (Chromium reports a page in device pixels on the 2x output while its frame
  is logical); a page that fits at neither scale contributes nothing.
- **Bounded.** One window, 1,500 nodes, depth 64, 400 children, 32 requests
  in flight, a deadline of 150 ms per read. A late answer is dropped.
- **One call where the toolkit allows it.** Where the bound frame offers
  `Collection` (Chromium, Electron), one search each for editable nodes,
  pages and pressed controls replaces the walk. GTK 4 offers no
  `Collection` (and its `Cache.GetItems` lists only part of the tree: 25 of
  85 nodes in the Text Editor), so it is walked.
- **Read-only.** Nothing is invoked, set or focused. Names are application
  text: bounded to 120 characters, held in memory to tell things apart,
  never printed (`Name`'s `Debug` prints a length), logged, journalled or
  reported. A password field's name and insides are never read. Tested:
  `a_password_fields_name_is_never_read`, `a_name_is_never_printed`.

## FocusField, the first use

`focus_field` starts the structural read when the request starts
(`Desk::structural_offers`, `structure/offer.rs`); PROOF's
`focus_field_among` takes what has arrived when its pixel candidates are
ready, waiting at most `structure::GRACE` = 40 ms more. A read that misses
it finishes in the background and is kept for 1 s while the window's facts
and the desktop's generation are unchanged, so the next request answers at
once. Nothing ever waits on the tree past the grace.

What the tree gives `FocusField`:

- **Offered areas**: editable text only (role and state; never a button,
  link, read-only text or password field), global logical bounds and a
  bounded label. PROOF ranks a pixel candidate the tree agrees with first
  (`Both`), then an offered area (`Offered`), then pixels alone.
- **A veto**: `Collected::vetoes(stamp, rect)` is true when most (60%) of a
  pixel candidate lies on something the tree says is pressed (a button,
  link, toggle, menu item, check or radio box, combo box, tab) and on no
  editable area. The candidate is dropped before ranking. Tested:
  `a_pixel_candidate_the_tree_calls_a_button_is_vetoed`. This is the answer
  to the wrong action in `accept-06` (a full-width Send button pressed as a
  text area).
- The proof is unchanged: only the compositor's model, a text field of that
  window holding the keyboard, verifies a press.

## Measurements

The lab is `structure_lab` (ignored; `crates/ghostd/src/desktop/structure/lab.rs`):

```sh
GHOST_ACTIONS_PREFIX=PREFIX GHOST_DESKTOP_ACCESSIBILITY=on|off \
  GHOST_E2E_ELECTRON=PREFIX/electron/electron GHOST_STRUCTURE_LAB_OUT=OUT.jsonl \
  cargo test -p ghostd --lib structure_lab -- --ignored --nocapture
python3 -B tools/desktop-access/accessibility/summarise.py ON.jsonl OFF.jsonl
```

It starts each application with fixture content, measures it on the output
it opened on, moves it to the other output (1x 800×600 and 2x 1600×1200)
and measures again: fifteen structure reads, five Looks of that window, the
tree's coverage checked against the Look's pixel controls, the product's
`FocusField` from request to press, and for the browsers three Types.

### Read against Look (switch on; walk of the whole window)

| App | Output | Bound to | Agreed | Read median ms | Read p95 | Look median | Look p95 |
|---|---|---|---:|---:|---:|---:|---:|
| Text Editor | 1x | content box | 15/15 | 32 | 49 | 1808 | 1858 |
| Text Editor | 2x | model | 15/15 | 34 | 40 | 1818 | 1828 |
| Calculator | 2x | content box | 15/15 | 41 | 55 | 2289 | 2294 |
| Calculator | 1x | **no agreement** | 0/15 | — | — | 28 | 316 |
| Files | 1x | content box | 15/15 | 45 | 54 | 17 | 560 |
| Files | 2x | model | 15/15 | 80 | 118 | 2286 | 2302 |
| Chrome, mail stand-in | 2x | surface | 15/15 | 133 | 178 | 1830 | 1847 |
| Chrome, mail stand-in | 1x | surface | 15/15 | 169 | 254 | 1806 | 1826 |
| Chrome, form page | 1x | surface | 15/15 | 185 | 281 | 1814 | 1824 |
| Chrome, form page | 2x | surface | 15/15 | 173 | 227 | 162 | 1829 |
| Electron T3 stand-in | 2x | surface | 15/15 | 40 | 56 | 2529 | 5664 |
| Electron T3 stand-in | 1x | surface | 15/15 | 22 | 44 | 2538 | 2554 |
| foot | both | no tree | 0/15 | — | — | 130–2528 | 1489–2538 |
| GTK stand-ins (drafts, mail, checkout, doc) | both | surface | 15/15 each | 11–34 | 18–100 | 46–2458 | 549–4334 |

The one-call search for editable areas, which is what `FocusField` uses:
Chrome 37 to 41 ms median (p95 42 to 53) with the page's two areas and
thirteen pressed controls, Electron 1 to 2 ms, the Text Editor's walk 54 to
61 ms, the GTK stand-ins 8 to 18 ms.

The calculator on the 1x output did not bind: right after it is moved, the
newest plain frame of that output does not yet list its content box, and
its surface (with GTK's shadow) is not its frame's size. That case answers
nothing, as designed; a cheaper content box after a move is open work.

**Against the stop rule** ("a scoped read costs more than a Look on the slow
profile"): on the normal profile under this load a scoped read costs 1 to
185 ms against a Look's 1.8 s, and the editables search 1 to 61 ms. The two
slow profiles (150 ms and 350 ms injected compositor replies) slow the
compositor, not the applications' accessibility replies, so they lengthen
Looks and leave reads alone; they were not rerun for reads (see "Not done").

### What the tree offers (switch on)

| App | Editable areas (a pixel box over it?) | Controls | Same label (told apart by parent) | Named, no pixel words | Rows |
|---|---|---:|---|---:|---:|
| Text Editor | text box 700×474 (no) | 9 | 2 (2) | 7–9 | 0 |
| Calculator | text box 314×46 (no) | 36 | 4 (4) | 36 | 0 |
| Files | none | 16 | 3 (2) | 13–16 | 4 |
| Chrome, mail stand-in | address bar 461×24 (no), reply 182×37 (yes at 1x, no at 2x) | 13 | 1 (1) | 12–13 | 0 |
| Chrome, form page | entry 429×24 (no) | 12–13 | 1 (1) | 11–13 | 0–1 |
| Electron T3 stand-in | composer 720×94 (no) | 7 | 0 | 7 | 0 |
| GTK drafts, mail, doc | one text box each (a pixel box in 3 of 6) | 1–2 | 0 | 0–2 | 0 |
| GTK checkout | none | 5 | 0 | 0–5 | 0 |

Every editable area the tree gave lay inside its window on both outputs
once bound; the pixel Look had a boxed control over it in 4 of 21 cases.
"Named, no pixel words" counts named controls with no Look label over them:
icon-only controls, or ones a busy Look did not read. Whether a document is
modified has no structural signal in these applications; the title carries
it, as HARNESS's stand-ins now show.

### How many failing targets have a node

`tools/desktop-access/accessibility/failing_targets.py` runs every fixture
of the scenarios with the switch on, keeps its control names and editable
areas (fixture text, in a scratch file only), and matches each failing step
of a run: a typing step needs an editable area; any other step needs a
control whose name shares a word with the request. That word match is
generous; read the numbers as an upper bound.

| Failing steps | In-window targets | With a usable node |
|---|---:|---:|
| Cycle 4 scorecard, run `20261217T010738Z` (115 blocked) | 100 (6 hearing, 7 window or launch, 2 unknown) | **67 (67%)**: not found 24 of 31, done but unverified 29 of 46, refused 14 of 23 |
| OUTCOMES' cycle 5 runs (57 distinct failing steps) | 32 (fixtures) | **21 (66%)** |

Well over the third the reviewers set as the bar to continue.

### FocusField, product path, both arms

Same commit, same lab, one request each, the window's field not focused at
the start (`structure_lab`'s `focus_and_type`). Measured at `0eaa15a1`,
**before** PROOF's safety fix (`895dc9d0`: hover first, press only on a
text cursor, one press at most), which now also prevents the blind presses
the off arm made here; the tree's veto still saves the hovers.

| Case | Off | On |
|---|---|---|
| Chrome form page (2x) | **refused** after two presses on outlined boxes that were not fields, 4.7 s | **Verified**, `Both`, press 346 ms after the request |
| Chrome mail stand-in | Verified, Pixels, press 56–151 ms | Verified, Both 90 ms; Pixels 128–294 ms when the read missed the grace |
| GTK checkout stand-in (no field) | refused after **two blind presses** on boxes that were not fields | refused with **no press**: the tree vetoed all five candidates |
| GTK doc stand-in | Verified, Pixels, 128–185 ms | Verified, Both, 115–142 ms |
| GTK mail stand-in | refused (the pressed box took no keyboard) | refused, same press: two same-sized windows of one process, so the tree stands back |
| Files (no field) | refused, no press | refused, no press |

### The cost of having it on

| | Off | On |
|---|---|---|
| Session start to owner | 285–392 ms | 475–1,007 ms (the bus and registry start first: +100 to +600 ms) |
| Accessibility bus and registry | — | 2 processes, 11.4–11.7 MB, 0.0% CPU idle |
| GTK applications: start, idle CPU, memory | 199–460 ms, 0–2%, 62–73 MB | 163–374 ms, 0–2%, 63–75 MB (no difference beyond noise) |
| Chrome (`--force-renderer-accessibility`): window shown | 1,054–2,366 ms | 1,001–2,790 ms |
| Chrome: memory of its processes | 1,648–1,674 MB | 1,651–1,715 MB (+5 to +40 MB) |
| Chrome: idle CPU | 0.0–0.4% | 0.0–3.4% |
| Chrome: one Type of 41 characters | 27–66 ms, outlier 640–726 | 23–196 ms, outlier 640–842 |
| Chrome: CPU while typing | 5.1–7.2% | 5.6–37.6% (one run 37.6, others 6–12.5) |
| Electron: window shown | 550–1,769 ms | 1,060–1,350 ms |
| Electron: memory | 622–633 MB | 639–645 MB (+6 to +17 MB) |
| Electron: one Type | 81–188 ms | 68–569 ms (median about 150 against about 110) |
| Electron: first Look of the window | 1.8 s | 3.4–3.6 s in two runs, 1.8 s in two others |

A third pair under the lock at a lower load (10 to 13):

| | Off | On |
|---|---|---|
| Chrome: window shown, memory | 1,371 ms, 1,649 MB | 1,376 ms, 1,658 MB |
| Chrome: three Types | 37, 39, 625 ms | 53, 42, 626 ms |
| Electron: window shown, memory | 714 ms, 633 MB | 591 ms, 640 MB |
| Electron: three Types | 71, 56, 114 ms | 88, 88, 87 ms |
| Electron: first Look | 1,817 ms | 1,817 ms |
| Session start to owner | 405 ms | 353 ms |

The browser switch costs 7 to 40 MB per browser. Electron's typing was
slower with it in two of three pairs (median about 150 against 110 ms at
load 25 to 37; 88 against 71 ms at load 10 to 13), and its first Look took
3.4 to 3.6 s in two of the four loaded runs but 1.8 s in the quiet pair.
**The cost is not yet established**: no run was on a quiet machine, and
the differences are the size of the off arm's own spread.

## Two arms on the acceptance and real-application sets

Same commit (`b958685c`, with PROOF's FocusField safety fix `d5aa532a`
and OUTCOMES at `15d851c3`), same release binary, same rig
(`run.sh --release --live --accessibility off|on --scenarios …`, live Jev
on fixture content), eleven scenarios where a field or a control has to be
found plus one control (`ns-a1`). **Two runs per arm**, at load 6 to 20,
the first pair in full below and the second summarised after it: thin, and
the two pairs disagree with each other more than the arms do.

First pair (`20261217T071133Z` off, `20261217T071504Z` on):

Commit: `b958685c` | OFF run: `20261217T071133Z` (`accessibility=off`) | ON run: `20261217T071504Z` (`accessibility=on`)

| Metric | Accessibility OFF | Accessibility ON | Delta (ON - OFF) |
|---|---:|---:|---:|
| Whole tasks (1st try) | 3/8 (37.5%) | 3/8 (37.5%) | 0 |
| Steps hands-free (1st try) | 17/25 (17 pos, 0 neg) | 19/25 (19 pos, 0 neg) | +2 |
| Diagnostic step score | 58.6% | 69.5% | +10.8 pp |
| Wrong actions | 0 | 0 | 0 |
| Needless refusals / questions | 0 | 0 | 0 |
| Needless interruptions | 0 | 0 | 0 |
| Time to visible progress (median) | 869 ms | 1249 ms | +380 ms |
| Time to visible progress (p95) | 1892 ms | 3747 ms | +1855 ms |
| Field presses by source (Pixels/Offered/Both) | 3/0/0 | 2/0/3 | |

Discordant scenarios (passed in one arm only): **0** (ON only: 0, OFF only: 0).

| Scenario | Kind | Arm result | OFF | ON |
|---|---|---|---|---|
| `ns-a1-open-calculator` | outcome | both passed | completed (1/1) | completed (1/1) |
| `ns-b1-search-shoes` | outcome | both passed | completed (1/1) | completed (1/1) |
| `ns-k1-move-design-review` | outcome | both passed | completed (1/1) | completed (1/1) |
| `real-02-terminal` | diagnostic | both passed | completed (3/3) | completed (3/3) |
| `real-04-text-editor` | diagnostic | both passed | completed (3/3) | completed (3/3) |
| `real-07-save-as-and-close` | diagnostic | both passed | completed (2/2) | completed (2/2) |
| `accept-06-meeting-discrepancy` | outcome | neither passed | incomplete (5/7) | incomplete (5/7) |
| `ns-b2-nike-red-shoes` | outcome | neither passed | part_not_done (0/1) | part_not_done (0/1) |
| `ns-c1-ide-thread-plan` | outcome | neither passed | incomplete (1/2) | incomplete (1/2) |
| `ns-l1-live-text-and-correction` | outcome | neither passed | incomplete (0/3) | incomplete (2/3) |
| `ns-m1-reply-sam-review` | outcome | neither passed | incomplete (0/1) | incomplete (0/1) |

The field presses, from each step's traces (`field_source`, the time from
the last syllable to the input):

| Step | Off | On |
|---|---|---|
| `ns-l1` 1 (live text) | Pixels, Verified | Both, Verified |
| `ns-c1` 2 (IDE composer) | Pixels, Verified, 537 ms | Pixels, Verified, 504 ms |
| `ns-m1` 1 (Chrome mail reply) | Pixels, Verified, 1,822 ms | Pixels, Verified, 4,973 ms |
| `accept-06` 2 (the step with the earlier wrong action) | no focus press | Both, Verified, twice (4,298 and 6,013 ms) |

Second pair (`20261217T072428Z` off, `20261217T072801Z` on), same commit
and binary:

| Metric | Off | On |
|---|---:|---:|
| Whole tasks (1st try) | 2/8 | 3/8 (`ns-k1`, a window move the tree does not touch) |
| Steps hands-free | 17/25 | 15/25 (`accept-06` 5/7 off, 2/7 on) |
| Wrong actions | 0 | 0 |
| Time to visible progress, median / p95 | 781 / 1,878 ms | 606 / 1,191 ms |
| Field presses Pixels/Offered/Both | 3/0/0 | 1/0/2 (`ns-m1`'s reply press 2,581 ms after the last syllable, `Both`; off 2,065 ms, Pixels) |

Both pairs together:

| | Off | On |
|---|---|---|
| Whole tasks | 3, 2 of 8 | 3, 3 of 8 |
| Steps | 17, 17 of 25 | 19, 15 of 25 |
| Wrong actions | 0, 0 | 0, 0 |
| Time to visible progress, median | 869, 781 ms | 1,249, 606 ms |
| Field presses with the tree's agreement | 0 of 6 | 5 of 8 |

What the on arm did: five of eight field presses had the tree's agreement
(`Both`), `ns-l1` gained two steps in one pair, no wrong action. What it
did not do: change a whole task that depends on it, or show a timing
difference larger than the run-to-run spread (the median moved +380 ms in
one pair and −175 ms in the other). `accept-06` lost three steps in the
second on run: a spoken reading, an end time read off the screen and a
"Save Draft" button not found. None of those goes through `FocusField`,
the only place the tree is used; the only difference there is that GTK's
own accessibility is on. Unexplained, and one more reason for a third
pair before deciding.

## What did not work

- Firefox: untested (the snap does not start in the isolated session).
- foot: no tree; terminals stay with pixels.
- The calculator right after a move to the 1x output (no content box yet).
- Two same-sized windows of one process (the GTK mail stand-in): the tree
  stands back, by design.
- The first structural read of a Chrome window can miss the 40 ms grace on
  a loaded machine; the kept answer serves the next request.
- `Cache.GetItems` is fast in GTK 4 (4 to 10 ms) but lists only part of the
  tree, so GTK 4 is walked.

## Not done

- A quiet repeat of the read-against-Look table and the cost table (the
  machine never fell below load 13 tonight).
- Reads on the two slow profiles. Those profiles inject compositor latency;
  they do not slow the applications' accessibility replies, so they would
  show longer Looks against the same reads. Running them is still owed.
- The second use (named controls for the click path when Ghost finds
  nothing or two): proposed below, not started, as the coordinator asked.
- A third two-arm pair, and the cause of `accept-06`'s lost steps in the
  second on run.

## Recommendation

**Keep the default off this cycle**, and run both arms in every
integration run until the numbers below settle it.

For on:
- 67 of 100 failing in-window targets of cycle 4 (and 21 of 32 in cycle
  5) have a usable node, against the bar of one third.
- A scoped read costs 1 to 61 ms for editable areas (Chrome by one
  `Collection` search), against a Look of about 1.8 s on this machine; it
  never holds an action past 40 ms.
- In the lab, `FocusField` found the field on Chrome's form page that
  pixels missed (Verified at 346 ms against a refusal after 4.7 s), and the
  tree's veto removed every non-field candidate on the checkout stand-in
  (no press, against two blind presses). In the rig, three presses had the
  tree's agreement and `ns-l1` gained two steps.

Against, for now:
- No whole task that depends on the tree changed in two two-arm runs;
  steps and timing moved both ways by more than the arms differ, and one
  on run lost three `accept-06` steps for a reason not yet found.
- The browser switch's cost on Electron (the operator's IDE) is not yet
  established: typing 17 to 40 ms slower in two of three pairs, a slower
  first Look in two of four loaded runs, all on a loaded machine.
- Firefox is untested.

What would turn it on: a quiet repeat of the cost rows showing Electron's
typing and Looks within the off arm's spread, more two-arm pairs where the
on arm is not worse on steps or time, and the second use (below) measured. GTK 4 alone is nearly free (the bus: 11.5 MB and no
CPU idle; no measurable change to its applications), so a narrower
default, on for the bus and GTK and off for the browser switch, is the
option if Electron's cost holds.

## The proposed next step: named controls for the click path

Not started this cycle, as the coordinator asked; for cycle 6, to be
cleared with PROOF.

- **Where it enters:** `Desk::look` in `crates/ghostd/src/desktop/worker/desk.rs`,
  where a Look builds its numbered labels and `ControlEvidence` (about line
  1146). A new `structure::named_controls(desktop, id)` returns, for the
  Looked window, each control's layout bounds, role, parent role and
  bounded name, read the same way as the editable areas (bound to the
  window's process and geometry, within the same deadline and grace,
  started with the Look).
- **What it adds:** a named control with no pixel words over it (icon-only:
  most controls in every application above) becomes a numbered candidate
  with its box; two pixel labels with the same words (2 of 2 in the Text
  Editor, 4 of 4 in Calculator, 2 of 3 in Files, 1 of 1 in Chrome) are told
  apart by the parent role the tree gives each.
- **What it needs:** a box-based ticket beside the OCR one, so
  `click_staged` can press a box the tree named: the same current-export
  check, `Bind::at` the window's surface and the box's interior, the
  hover check that the same surface owns the point, one press, and the
  effect judged on the pixels or the compositor's model, as now.
- **What stays unchanged:** input only through the compositor seat; the
  tree never acts; a name is data and never an instruction; Jev still
  chooses among the candidates; pixels stay the fallback whenever the tree
  is off, late or disagrees.
- **What it would reach:** the coverage count above (67 of 100, 21 of 32).
  That count matches a control when any word of three letters or more is
  shared between the request and the control's name, which is generous: a
  real match needs Jev's choice among those candidates.

## Off is unchanged, tested

`tools/desktop-access/accessibility/test_switch_off.py` compiles Ghost's
launcher from this branch and from `e81cb7f3`, starts a recording fake
Chromium through both for every launch kind (a plain start, a window, a
tab, an address in a named entry), and compares the arguments: unset,
`off` or empty give byte-for-byte the same; `on` adds only
`--force-renderer-accessibility`. With `GHOST_ACTIONS_PREFIX` it also
starts both versions of `compositor/session` and compares the environment
each gives its owner with the switch unset and off (the session's own
folder and display names normalised): identical, with `GTK_A11Y=none` and
no `AT_SPI_BUS_ADDRESS`. All three pass. The installed launcher removes the
variable unless it is `on`, so its environment is unchanged when off.

## Edits in other areas' files

- `compositor/open.c` lines 24 to 39 (`accessible()`, `open_chromium`
  adds the switch when on), 52 and 76 to 85 (`open_entry_chromium` takes
  `first_run`; adds the switch when on), the `APPLICATION` branch (a
  Chromium entry started plainly gets only the switch when on).
- `tools/desktop-access/day/fixtures/t3_threads.py` lines 75 to 81: the
  switch for the T3 stand-in when `GHOST_DESKTOP_ACCESSIBILITY=on`.
- `crates/ghostd/src/desktop/coordinator/e2e.rs` lines 465 to 471
  (`threads()`): the same for the e2e T3 window.
- `crates/ghostd/src/desktop/seat/field_actions.rs` (PROOF's): line 38
  (`focus_field` starts `structural_offers`), line 49 (`focus_field_among`
  takes `super::structure_offer::Offers`), lines 169 to 185 (collect within
  the grace, the veto on `pixel_boxes`, offered boxes from
  `structural.areas`), before PROOF's "candidates are final" mark.
- `tools/desktop-access/e2e/score.py` lines 1491 to 1523 and 1698
  (HARNESS's): field presses by source per arm in `compare`; its test in
  `tools/desktop-access/day/test_real.py`
  (`test_field_presses_are_counted_by_source_per_arm`).

## Files

New: `crates/ghostd/src/desktop/structure/` (`mod.rs`, `bind.rs`,
`read.rs`, `offer.rs`, `lab.rs`, `tests.rs`),
`tools/desktop-access/accessibility/` (`summarise.py`,
`failing_targets.py`, `test_switch_off.py`), this document.

Hooks in shared files: `compositor/session` (the switch, the bus),
`compositor/open.c` (the browser switch), `compositor/install/launch.py`
(the switch in the installed session), `crates/ghostd/src/desktop/mod.rs`
(the module), `crates/ghostd/src/desktop/atspi/{mod.rs,native.rs}` (three
helpers made visible to `desktop`), `crates/ghostd/src/desktop/worker/desk.rs`
(includes `structure/offer.rs` and the lab), `crates/ghostd/src/desktop/seat/field_actions.rs`
(the `Offers` parameter, the collect, the veto and the offered boxes at the
ranking point), `crates/ghostd/src/desktop/coordinator/e2e.rs` and
`tools/desktop-access/day/fixtures/t3_threads.py` (the Electron switch),
`tools/desktop-access/e2e/score.py` and `tools/desktop-access/day/test_real.py`
(field presses by source in the two-arm comparison).
