# A live model of Ghost's desktop (loop cycle 4, 17 December)

The operator, 16 December: "We should not have to always start from a
blank canvas and attempt to figure out what the current state is... Our
goal is really deep integration with the system that we're building." And:
"I want to be able to say things like open the calculator, start the
terminal, open Grok, open the finder so I can see which applications we
have."

Branch `t3/loop4-desktop`. Everything below ran on this workstation in
isolated SwayFX sessions started by the tests (own HOME, runtime directory
and displays). Nothing touched the operator's session.

## What was built

- **The compositor tells Ghost what the desktop is.** `compositor/world.inc`
  keeps a digest of every window (id, app id, title, output, bounds, focus,
  minimized, stacking), every output (geometry, scale, transform, usable
  area, full-screen window), the focused output, the keyboard destination
  and that field's text-input flags. When the digest changes it pushes a
  WORLD_CHANGED notice on the frame line. It checks after each render,
  each control request, each focus or grab change and each layout change,
  and every 250 ms for titles. WORLD (op 31) answers all of it with no
  export guard: it is information, never a binding for input.
- **The seat worker keeps the model** (`world::Live`, a thread). It reads
  WORLD on each notice, builds `world::Desktop` with the installed catalog
  (desktop entries with name, generic name, keywords, categories and exec;
  rescanned when their folders change) and the window Ghost last acted on.
  It pushes the result to the coordinator on its own line.
  `Worker::world()` is the coordinator's read: an `Arc` clone, no request,
  no Look. `seat::Request::Desktop` answers the same on request.
- **Candidates for Jev**: `Desktop::window_candidates(phrase)` and
  `Desktop::app_candidates(phrase)` give at most six candidates, ranked by
  name, kind ("the terminal"), keywords and sound-alike keys. A
  deterministic `best` is given only when one is plainly meant; ties go to
  focus, then the last window acted on, then the top of the stack. App
  candidates also say whether the words name a website, a folder or the
  application list.
- **Window requests act on the model.** A window operation or a launch
  names the WORLD answer's epoch instead of an export. The compositor
  refuses it only if the scene's structure changed since that read (then
  Ghost reads again and sends once more), never because something else
  repainted. Verification is the compositor's own state: the tile's exact
  bounds, the full-screen layer, the stacking and focus, the window gone.
- **Opening real apps.** `Request::Open` and the existing `Request::Launch`
  resolve against the catalog. A running app is brought forward or
  restored, never launched twice unless a new window is asked for. A
  website opens in the default browser when no installed app answers. A
  folder ("my downloads folder") opens in the file manager. Verification
  is by identity: a new or newly focused window of the entry that was
  opened, a browser window for a site, a file manager for a folder.
  Another app's window appearing meanwhile never counts.
- **The application list** (LAUNCHER, op 32): a numbered Dracula panel
  drawn by the compositor over every window, never in the plain view Ghost
  reads. "Show me my applications" shows it, then "number 5", "next page"
  or a name act on it. It hides itself once something is opened from it.

  ![The application list on a fixture catalog](2026-12-17-desktop-model/application-list.png)

  *A `--demo` session with only the sixteen fixture entries the lab writes;
  the green dot marks the running "Terminal".*
- **Drag, scroll and marks look again.** When the screen changed between
  the look and the press (nothing sent), the worker looks again at the same
  window by its surface. It moves the press with its subject's label and
  the rest of the gesture with the window, and acts once more. Never after
  an uncertain result, never a third time.

- **Named shortcuts** (`seat::Request::Keys { window, chord }`): Enter,
  Save, Save As, New, Open, Close, Quit, Undo, Redo, Select all, Copy,
  Cut, Paste, Find, Escape and Tab. That set is closed; nothing is
  free-form. A reviewed table by kind of application gives the keys
  (`world/keys.rs`):
  - standard GTK, Qt and Chromium apps: Ctrl+S and friends;
  - terminals: Shift for copy and paste, and no Save, Undo or Select all,
    which belong to the shell there;
  - Foot: no close-tab;
  - Chrome: Ctrl+Shift+Q to quit.

  The window is brought forward on the model first. Then the compositor
  presses the chord as one operation (CHORD, op 33) to that window's
  keyboard destination, so no modifier can be left held. Never into a
  protected field, except Escape and Tab.
- **Roles.** "My browser", "my editor", "my terminal", "my files", "my
  calculator", "my mail" and "my IDE" come from the session's default
  applications (`mimeapps.list`), then the usual member of each kind.
  The operator's file `~/.config/ghost/desktop-roles.json` wins, and also
  sets the web search address (default Google):

  ```json
  {"ide": "t3code.desktop", "search": "https://duckduckgo.com/?q={query}"}
  ```

  A spoken domain ("nike dot com") and a search
  (`world::OpenTarget::Search`) open in the browser role (LAUNCH mode
  APP_URI). They are Verified only when a browser window's title shows the
  site's name or the words: the model has titles, never addresses, since
  Wayland gives no URL.
- **A real desktop on install.** The `ghost-desktop` package now depends
  on a terminal (foot), a text editor (gnome-text-editor), a file manager
  (nautilus), a calculator (gnome-calculator) and a browser:
  `firefox-esr | firefox | chromium | chromium-browser | google-chrome-stable`.
  Any installed browser satisfies it. Otherwise Debian 13 gets its own
  `firefox-esr`, and Ubuntu 26.04 its own `firefox`; Ubuntu has only the
  snap-backed transitional packages, which are its default browser
  anyway. `compositor/debian/check` confirms all five are present.
- **Less caution** (the operator, 16 December). A named Close resolves
  like any other window request (it needed a stricter match before), and
  Close and Quit shortcuts act when asked. Kept: binding to the right
  window, protected fields, local Stop, and never retrying an input whose
  delivery is uncertain.

### Word decisions

- **"Finder"** alone is the file manager, as on a Mac. The application list
  is offered as the alternative, so "open the finder so I can see which
  applications we have" can choose the list from the whole sentence.
  "Show me my applications", "what apps do I have" and "the launcher" are
  the list.
- **Sites** live in a short built-in list plus the operator's own file,
  `~/.config/ghost/desktop-sites.json` (`{"name": "https://…"}`, https
  only). A site named exactly ("open Grok") beats an installed app that only
  contains the word in a longer name. An app named exactly ("open Slack")
  beats its site.
- **An explicit `XDG_DATA_DIRS` is the whole catalog.** The system's
  Flatpak and Snap folders are added only when it is unset. Before this, a
  private session's catalog included the machine's snaps.
- **A clean install's application list** shows the terminal, the text
  editor, Files, the calculator and the browser above. It also shows the
  recommended Fuzzel, network connection editor, Volume Control, wdisplays
  and Blueman, plus whatever else is installed.

## The model on a real compositor

Lab `the_model_follows_the_compositor` (`seat/world_lab.rs`), debug build.
A real Foot window opens, renames itself and closes.

| Measurement | Quiet machine | Busy machine (a release build on the other cores) |
|---|---:|---:|
| First model after the worker attached | 2 ms | 6 ms |
| A new window in the model after starting the app | 56 ms | 165 ms |
| A new title in the model after the rename | under 60 ms | 51 ms |
| A closed window gone from the model | 4 ms | 8 ms |
| One WORLD read (op 31), mean / worst of 200 | 17 / 71 µs | 150 µs / 16 ms |
| The coordinator's read (`Arc` clone) | 34 ns | 61 ns |
| Window plus app candidates for one phrase (debug build) | 1.5 ms | 2.6 ms |

"A new window after starting the app" includes Foot's own start. What the
model adds after the compositor maps the window is the notice and one
WORLD read.

## Window and app requests on real apps

Lab `real_apps_open_arrange_and_list`: the machine's installed apps
(GNOME Calculator, the system terminal, Nautilus, Google Chrome) in an
isolated session. Each row is one request through the worker's own
dispatch, as the coordinator sends it. Times run from the request reaching
the worker.

| Request | Outcome | Request to input (ms) | Request to verified (ms) | Whole request (ms) |
|---|---|---|---|---|
| show my applications | Verified | 0.2 | 0.2 | 0.2 |
| next page | Verified | 1.0 | 1.0 | 1.0 |
| show the calculator's page | Verified | 13.4 | 13.4 | 13.4 |
| open number 5 (Calculator) | Verified | 4.7 | 195.1 | 195.2 |
| start the terminal | Verified | 6.3 | 84.7 | 84.8 |
| open the calculator (running) | Verified | 3.4 | 9.0 | 9.1 |
| tile the calculator left | Verified | 0.3 | 18.4 | 18.4 |
| put the terminal on the right | Verified | 0.5 | 27.0 | 27.1 |
| move this to the other monitor | Verified | 1.1 | 21.2 | 21.3 |
| bring the calculator forward | Verified | 6.9 | 27.1 | 27.1 |
| make it full screen | Verified | 9.7 | 27.2 | 27.3 |
| leave full screen | Verified | 19.2 | 31.8 | 31.9 |
| put the calculator and the terminal side by side | Verified | 0.4 | 25.3 | 25.3 |
| maximize that one | Verified | — | 0.1 | 0.1 |
| minimize this | Verified | 2.4 | 18.3 | 18.3 |
| minimize the terminal | Verified | 8.5 | 11.7 | 11.7 |
| open the terminal (minimized) | Verified | 8.2 | 11.9 | 12.0 |
| close the calculator | Verified | 0.4 | 18.9 | 18.9 |
| open the calculator (a terminal opens too) | Verified | 15.7 | 209.2 | 209.3 |
| open my downloads folder | Verified | 23.1 | 272.2 | 272.4 |
| open files | Verified | — | 1.6 | 1.6 |
| open the browser | Verified | 10.1 | 1930.4 | 1930.5 |
| open grok | Unverified | 20.2 | — | 8023.0 |

"Request to input" is blank where nothing needed sending: the window was
already as asked, or the list number resolved before any input.

- **Unrelated window.** In "open the calculator (a terminal opens too)", a
  terminal window was started at the same moment. The launch was verified
  by the calculator's window, not the terminal's. The unit table
  `only_the_opened_kind_of_window_verifies_a_launch` holds the same.
- **"Open files"** with Files already open on Downloads brought that
  window forward: 8 ms, nothing launched.
- **The terminal** is the terminal role, Foot (the package's own). Before
  roles, "start the terminal" chose the system's entry named exactly
  "Terminal" (Ptyxis). That one fails in the isolated session ("Terminal
  (Failed)"), since it needs a session bus the lab does not have.
- **The browser.** Chrome's first window in a fresh profile is its terms
  dialog. "Open the browser" verified on that window. "Open grok" is the
  Grok site (an installed app whose name only contains the word stays a
  candidate). It is Unverified because the page never reached a titled
  window in the fresh profile: Ghost does not claim a page it cannot see.

## Shortcuts on real apps

Lab `real_editor_and_terminal_shortcuts`: GNOME Text Editor, GNOME
Calculator and Foot, in an isolated session. Typing is VERIFY's
`Request::Type`; every shortcut is `Request::Keys`.

| Request | Outcome | Request to input (ms) | Request to verified (ms) | Whole request (ms) |
|---|---|---|---|---|
| open my editor | Verified | 5.5 | 178.1 | 178.2 |
| type a line | Verified | 8.7 | 52.2 | 52.2 |
| save | Verified | 0.3 | 63.1 | 63.2 |
| select the suggested name | Verified | 2.0 | 2.0 | 2.0 |
| type the file name | Verified | 0.3 | 30.6 | 30.6 |
| press enter in the dialog | Verified | 0.3 | 0.3 | 0.3 |
| type more | Verified | 0.3 | 25.3 | 25.3 |
| save again | Verified | 0.3 | 6.5 | 6.5 |
| close the editor | Verified | 0.2 | 12.6 | 12.6 |
| bring it forward | Verified | 0.2 | 0.3 | 0.3 |
| type in it | Verified | 17.1 | 60.1 | 60.1 |
| save it (another home) | Verified | 0.3 | 6.5 | 6.5 |
| open the calculator | Verified | 4.4 | 164.6 | 164.7 |
| save in the calculator | Unverified | 0.4 | — | 1918.5 |
| start my terminal | Verified | 4.7 | 66.6 | 66.7 |
| save in the terminal | Refused | — | — | 0.6 |
| type a command | Verified | 16.8 | 41.6 | 41.7 |
| press enter | Verified | 0.2 | 0.2 | 0.2 |
| open ghost-lab.invalid | Unverified | 4.4 | — | 8009.0 |

- The file on disk held "Ghost real editor check" after the dialog's Enter,
  and "… and more" after the second Save.
- **What each kind shows of unsaved work:**
  - GNOME Text Editor: no mark in its window title. An unsaved document
    is "<first line> (Draft) - Text Editor"; a saved one is "note.txt (~/)
    - Text Editor", which names its file. So Save is proved by that file
    changing on disk (6.6 ms here).
  - gedit: marks with "*".
  - Chromium and Electron apps: no document mark. Save there is a dialog,
    or Unverified.
  - Terminals: no Save; refused as "no shortcut".
  - An app that shows nothing (the calculator): Save stays Unverified,
    never a false Verified.
- The terminal's command ran: the file held "ghost-ok".
- The site with no network stayed Unverified: no browser window showed
  its name.
- **An app under another HOME.** GNOME Text Editor was started with a
  HOME that is not the worker's. Its title "alt.txt (~/Documents)" was
  resolved against that process's own home (its pid comes from WORLD),
  and Save was Verified in 6.5 ms. The file's time is sampled before the
  keys are sent.
- This table is from the code merged with VERIFY's branch, whose typing
  check now verifies the file-name field and the terminal too.

## Last word to input, before and after

The end-to-end rig (`tools/desktop-access/e2e/run.sh`, offline fixture
Jev, recorded speech through Parakeet and the coordinator's seat loop) on
the window and app demonstrations. Before: main at d12d632 with main's
compositor. After: this branch with its compositor. The coordinator is
main's in both, so the difference is the worker and the compositor.

| Run | Demo 1 hands-free | Demo 3 hands-free | Last syllable to input, median / p95 | Last syllable to verified, median |
|---|---:|---:|---:|---:|
| Before (main) | 11 of 14 | 2 of 10 | 1734 / 2014 ms | 1828 ms |
| After, first run | 9 of 14 | 2 of 10 | 1376 / 1544 ms | 1392 ms |
| After, final (`f524f083`'s worker and compositor) | 11 of 14 | 2 of 10 | 1731 / 2019 ms | 1782 ms |

The first "after" run lost two demo 1 steps:

- **Step 14** was mine. A window kept a width wider than its tile, which
  counted as tiled and stayed silent. It is again Unverified with the
  width it kept, as on main.
- **Step 5** never reached the worker: the coordinator asked "Which
  request should I do first?".

The final run has neither. Whole-turn latency moved with the machine's
load (other agents' builds and live runs shared it overnight), not with
this change. The coordinator's share dominates it: its Looks alone have
a median of 92 ms, and it decides before it acts.

The worker's own share, from its log of each request:

| Worker, per request | Before | After, first run | After, final run |
|---|---:|---:|---:|
| Window requests, median / max | 51 / 703 ms | 17 / 41 ms | 37 / 703 ms |
| App launches, median | 1396 ms | 130 ms | 262 ms |

The 703 ms in both is "tile the inspector": a window wider than its tile
waits out its effect before it is reported. A launch is faster because it
is verified by the window list's push, not by polling frames.

Per step, final run:

| Demo | Step | Said | Kind | Outcome | Last syllable to input (ms) | Last syllable to verified (ms) |
|---|---:|---|---|---|---:|---:|
| 01 | 1 | list windows | window | Refused |  |  |
| 01 | 2 | tile this to the left half | window | Verified | 1705 | 1723 |
| 01 | 3 | put the browser on the right | window | Verified | 1505 | 1559 |
| 01 | 4 | move this over to my other monitor | window | Verified | 1583 | 1755 |
| 01 | 5 | put notes and terminal side by side | window | Verified | 2457 | 2528 |
| 01 | 6 | bring the terminal forward | window | Verified | 1832 | 1850 |
| 01 | 7 | pull up the browser | window | Verified | 1798 | 1811 |
| 01 | 8 | make this full screen | tile | Verified | 1098 | 1134 |
| 01 | 9 | bring notes forward close that one | window | Verified | 2019 | 2067 |
| 01 | 10 | snap the browser to the left half | window | Verified | 1756 | 1817 |
| 01 | 11 | dismiss the update dialog | click | Refused |  |  |
| 01 | 12 | send the browser over to the other screen | window | Verified | 1588 | 1623 |
| 01 | 13 | bring the terminal forward | window | Unverified |  | 1808 |
| 01 | 14 | tile the inspector to the left half | window | Unverified | 2007 |  |
| 03 | 1 | read screen | read | Verified |  |  |
| 03 | 2 | open the pull requests page | click | Verified | 1834 | 1941 |
| 03 | 3 | open the calculator | open | Verified | 850 | 1113 |
| 03 | 4 | open the Issue 216 link in a new tab in the brow | click | Refused |  |  |
| 03 | 5 | open my downloads folder | click | Refused |  |  |
| 03 | 6 | launch calculator | open | Verified | 1036 | 1280 |
| 03 | 7 | show me my downloads | click | Refused |  |  |
| 03 | 9 | go to pull requests | click | Refused |  |  |
| 03 | 10 | open Release Notes in a separate tab after it lo | click | Refused |  |  |

Step 9 is two requests from one sentence; its first trace is measured against
the previous sentence, so it is left out of the medians above.

The worker now takes 0.2–25 ms of each window request. Most of what is
left between the last word and the input is the coordinator: hearing the
end of the sentence, deciding, and a Look before acting. A coordinator
that reads `world()` instead of looking for window and app requests saves
that Look.

## Real-app scenarios through the whole loop

HARNESS's real-app and paraphrase scenarios (`t3/loop4-harness`, merged
into a scratch copy of this branch). Recorded speech, the coordinator's
seat loop as on main, offline fixture Jev, an isolated session per
scenario, judged from the compositor's window list by app id.

| Run | Real apps: hands-free of 17 | Paraphrases: hands-free of 8 | Wrong |
|---|---:|---:|---:|
| First (`430c0f39`) | 5 | 2 | 1 |
| After rescanning the catalog on a miss (`2e668114`) | 9 | 2 | 1 |

HARNESS writes each scenario's desktop entries just before it speaks; the
worker's two-second rescan missed them. So "start the terminal" found
nothing, "open the finder" showed the application list, and "open Grok"
went to the grok.com site instead of the staged entry. A name with no
plain answer now rescans before acting.

What still fails, by cause:

- **Routing (INTENT):**
  - "Open the text editor" and "show me my applications" were routed as
    clicks on a label.
  - "Type … and press enter" and "save the document and close it" were
    answered "which request should I do first?". Those are `Keys`
    requests now.
- **The coordinator's own check after an open** said "I couldn't confirm
  its window" for the terminal, the finder and Grok. The next step (tile,
  full screen, close) acted on that very window, so it had opened.
- **The one wrong action** is `paraphrase-02-windows` step 4. "Close the
  window", after the earlier pairing step had been refused, closed the
  focused browser. Main refused that phrase as no window name; the model
  reads it as the focused window, the act-first reading.

## Find marks and the visible list

- **Find marks retire with their content.** In a real Foot window, find
  marked 3 lines. A scroll then left 0 marks on screen when the scroll
  was reported done: the compositor clears an output's highlights in the
  same turn as Ghost's scroll, wheel or drag there, and on any window
  operation. A frame whose damage crosses a highlight, short of the whole
  output, clears them too.
- **The list is visible to the person.** The compositor's own statement
  (`Desktop.list_drawn`) was 16 rows, page 1 of 1, when shown, and none
  after Hide and after opening from it. The `grim` screenshots of the
  person's view agree:

  ![The application list closed after opening from it](2026-12-17-desktop-model/application-list-after-open.png)

  *After "open number 2": the list is gone and only the fixture terminal
  remains.*

## Merged with VERIFY

`t3/loop4-verify` (`39b3081d`) is merged (`5f36394a`):
- VERIFY's scoped looks, budgets, receipts, field flags, overlay ink and
  supervision are kept, alongside the model, Open, Keys and Apps.
- The legacy launch is dropped for Open.
- `world::live::nonempty` reads VERIFY's surrounding-text bits.

The model, shortcuts, real-apps and list labs pass on the merged code.

VERIFY's slow profile (`run.sh --release --slow --clicks 3`, 150 ms per
compositor reply, slow frames from the rig) on `fd79002a`. Times are
milliseconds from the end of speech:

| Request | Outcome | Input delivered | Effect verified |
|---|---|---:|---:|
| "Tile this to the left half of the screen." | Verified | 1213 | 1464 |
| "Move this to the other monitor." | Verified | 687 | 1643 |
| "Open the calculator." | Verified | 713 | 2017 |

A window or launch request names the model's epoch rather than an
export, so slow frames no longer hold it up.

## Still open

- The coordinator still Looks before window and app requests, and routes
  "open my downloads folder", "show me my downloads", "open the text
  editor" and "show me my applications" as clicks on a label. Routed as
  `Launch`, `Open` or `Apps`, all of them open. Shortcuts need routing to
  `Keys`. That is INTENT's to wire.
- A scroll in Foot came back Uncertain in the marks lab (its marks were
  still retired). It was not compared with main.
- `dictation::key_tests::pieces_are_read_at_pauses_while_speaking_and_shown_live`
  failed 1 of 3 runs on the merged code and passed on main. Neither branch
  touches dictation, so it looks like a timing test under load.
- **The browser dependency on Ubuntu** pulls a snap when no browser is
  installed. Ubuntu itself ships its browser that way; the VM rig should
  confirm that an apt install with a browser already present adds nothing.
- **Snap-packaged apps** started inside an isolated session fail without a
  session bus. That is the lab's environment, not the model. A real login
  has the bus.
- The candidate ranking costs about 2 ms per phrase in a debug build
  (it walks the whole catalog). That is fine on a turn but worth an index
  if catalogs grow into the thousands.
