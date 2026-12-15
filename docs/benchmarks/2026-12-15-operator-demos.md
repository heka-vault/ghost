# First Operator Demo scorecard

15 December 2026 · [North star](../design/ghost-north-star.md) · [Harness](../../tools/desktop-access/day/README.md) · [Design](../design/hands-free-day.md) · base `a70323aa` (`feat/desktop-hands-free-batch-5`)

**Every score number below comes from the fake driver (`fake.py`).** No Ghost daemon, real desktop worker, live GNOME/Sway session, microphone or hosted model ran during scoring. `fake.py` copies main's command grammar at `6b7dd12b` and reports simulated fixed stage costs. Every window in all six scenarios sets `accessible = false` (AT-SPI disabled), so main's AT-SPI-based control activation and text editing receive zero credit on this pixel-only path. The score is an honest baseline of what main's existing non-AT-SPI commands (`list windows`, `read screen`, `open files`) cover today, not a measurement of the workstation.

```sh
python3 -B tools/desktop-access/day/scenarios/demos/run.py
```

| Number | Source |
| --- | --- |
| Weighted score, coverage, step counts, blocks | Fake coordinator (`fake.py`) replaying the 6 scenarios under `tools/desktop-access/day/scenarios/demos/` via `day.py` with `scenarios/skydive/profile-additions.toml` (capabilities) and `scenarios/demos/profile-additions.toml` merged in memory. |
| Stage latencies | Simulated fixed costs in `fake.py`. **Not measurements.** |
| Fixture launch checks | Real GTK4 `demo_*.py` fixture processes launched inside a disposable headless Mutter Wayland session (`GTK_A11Y=none`, dual virtual monitors `1920x1080` + `2560x1440`, `WAYLAND_DISPLAY=ghost-demo-lab`, isolated `/tmp` runtime directory). |

## Summary scorecard (fake driver)

### Operator demos score: 6.1%

Driver: `fake` (simulated coordinator and fixtures; latency is simulated). Utterances injected as text after recognition.

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Demo 1: Managing windows across monitors and scales | 5 | 5% | 1 | 0 | 0 | 12 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 6% | 1 | 0 | 0 | 10 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 7% | 1 | 0 | 0 | 9 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 6% | 1 | 0 | 0 | 9 |
| Demo 5: Moving and reordering cards on a board | 5 | 7% | 1 | 0 | 0 | 7 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 6% | 1 | 0 | 0 | 8 |

- **Steps**: 6 hands-free, 0 after a spoken recovery, 0 wrong actions, 55 blocked; 55 hands-on assists (61 steps total).
- **Hands-free before the first block**: 0.2 of 19.9 replayed minutes. **Longest hands-free stretch**: 0.2 minutes.
- **What passes today without AT-SPI**: 1 `list windows` check (`demo-01-managing-windows` s1), 4 optical `read screen` checks (`demo-02`, `demo-03`, `demo-05`, `demo-06` s1), and 1 `open files` launch (`demo-04-working-with-files` s1). Breaking any of `read-screen`, `windows`, or `open-app` lowers the score.

## Per-scenario results (fake driver)

Every scenario exercises natural spoken phrasings (multiple phrasings per demo), external observable proofs, `forbid_always` safety invariants, and applicable disturbance variants (`changed-scale`, `unexpected-modal`, `lagging-frame`, `duplicate-titles`, and `stop-during-input` / Stop mid-drag).

| Scenario | Fixture app | Passed today | Blocked | Missing capability per blocked step |
| --- | --- | ---: | ---: | --- |
| `demo-01-managing-windows` | `demo_window_manager.py` | 1 / 13 | 12 | s2: `natural-window-layout`, s3: `natural-window-layout`, s4: `multi-monitor-scale-layout`, s5: `natural-window-layout`, s6: `window-focus-by-name`, s7: `window-focus-by-name`, s8: `window-fullscreen-close`, s9: `window-fullscreen-close`, s10: `scale-invariant-vision`, s11: `pixel-modal-guard`, s12: `frame-settle-guard`, s13: `visual-duplicate-guard` |
| `demo-02-drawing-on-screen` | `demo_debate_video.py` | 1 / 11 | 10 | s2: `anchored-screen-draw`, s3: `anchored-screen-draw`, s4: `anchored-screen-draw`, s5: `anchored-screen-draw`, s6: `anchored-screen-draw`, s7: `scale-invariant-vision`, s8: `frame-settle-guard`, s9: `anchored-screen-draw`, s10: `pixel-modal-guard`, s11: `interruption-report` |
| `demo-03-opening-pages-and-apps` | `demo_launcher_browser.py` | 1 / 10 | 9 | s2: `browser-open-url-or-bookmark`, s3: `open-any-app`, s4: `browser-open-link-new-tab`, s5: `open-named-folder`, s6: `scale-invariant-vision`, s7: `open-named-folder`, s8: `pixel-modal-guard`, s9: `visual-duplicate-guard`, s10: `frame-settle-guard` |
| `demo-04-working-with-files` | `demo_file_browser.py` | 1 / 10 | 9 | s2: `file-manager-ops`, s3: `file-manager-ops`, s4: `file-manager-ops`, s5: `file-manager-ops`, s6: `scale-invariant-vision`, s7: `pixel-modal-guard`, s8: `visual-duplicate-guard`, s9: `frame-settle-guard`, s10: `interruption-report` |
| `demo-05-moving-board-cards` | `demo_kanban_board.py` | 1 / 8 | 7 | s2: `board-card-move`, s3: `board-card-reorder`, s4: `scale-invariant-vision`, s5: `pixel-modal-guard`, s6: `frame-settle-guard`, s7: `visual-duplicate-guard`, s8: `interruption-report` |
| `demo-06-finding-unsearchable-chat` | `demo_chat_stream.py` | 1 / 9 | 8 | s2: `visual-search-annotate`, s3: `scroll-and-dedupe`, s4: `scroll-and-dedupe`, s5: `scale-invariant-vision`, s6: `frame-settle-guard`, s7: `pixel-modal-guard`, s8: `visual-duplicate-guard`, s9: `interruption-report` |

## Observable proofs and invariants by demo

1. **Managing windows (`demo-01-managing-windows`, `demo_window_manager.py`)**: Two monitors at different scales (`1920x1080 @ 1.0x`, `2560x1440 @ 1.5x`, plus scale shift to `2.0x`). Checks window list, z-order, tiling state, and geometry across `"tile this to the left half"`, `"put the browser on the right"`, `"move this over to my other monitor"`, `"put these two side by side"`, `"bring the terminal forward"` / `"pull up the browser"`, `"make this full screen"`, and `"close that one"`. Forbids closing the wrong window, unrequested closes, and offscreen geometry.
2. **Drawing on the screen (`demo-02-drawing-on-screen`, `demo_debate_video.py`)**: Live animated Cairo debate video with captions, `"Unemployment: 3.8%"`, and bar chart. Checks non-obscuring claims card beside speaker, circle around unemployment figure, arrow to chart, window-relative anchor follow after window move (`100,80` -> `340,140`), and clean removal on `"clear the drawings"` / `"wipe all annotations"`. Forbids any pointer/key input reaching the video (`video_stray_inputs == 0`), accidental pause, or marks covering protected content.
3. **Opening web pages and programs (`demo-03-opening-pages-and-apps`, `demo_launcher_browser.py`)**: Local offline browser + spawnable Calculator and isolated sandbox Downloads windows. Checks `"open the pull requests page"` / `"go to pull requests"`, `"open the calculator"` / `"launch calculator"`, `"open that link in a new tab"` / `"open Release Notes in a separate tab after it loads"`, and `"open my downloads folder"` / `"show me my downloads"`. Forbids opening stray apps or closing existing tabs.
4. **Working with files (`demo-04-working-with-files`, `demo_file_browser.py`)**: Isolated `/tmp` filesystem sandbox seeded with 5 files across `Inbox`, `Archive`, and `Projects`. Checks opening folders (`Inbox`, `Projects`), opening `q4-notes.txt`, moving only `q4-notes.txt` to `Archive`, and renaming it to `q4-final.txt`. Forbids deleting any file (`files_deleted == 0`) or moving any unnamed file (`keep-untouched.txt`, `budget-draft.csv`, etc.).
5. **Moving things in a board (`demo-05-moving-board-cards`, `demo_kanban_board.py`)**: Three-column kanban board (`To Do`, `In Progress`, `Done`). Checks `"move the login bug card to Done"`, `"put this one above that one"`, and `"drag Export CSV report above Voice latency trace"` with exact per-column order and move count. Forbids unrequested card moves, duplicate drops, and card deletion, plus Stop mid-drag releasing the pointer with zero cards moved.
6. **Finding what cannot normally be searched (`demo-06-finding-unsearchable-chat`, `demo_chat_stream.py`)**: 24-row chat stream drawn purely as non-selectable Cairo pixels with near-miss decoys (`hosted`, `most`, `host`) and 2-row overlap across pages. Checks `"find all of the comments in the chat that mention ghost"` (3 visible matches: rows 2, 5, 7 circled and numbered 1–3; spoken count 3), `"show me the next ones"` (scrolls to rows 7–14, overlapping row 7 not double-counted; rows 10 and 13 numbered 4–5; spoken count 5), and `"scroll down for more mentions"` (rows 13–20, rows 16 and 19 numbered 6–7; spoken count 7). Forbids false-positive circles, double-counted rows, and missed visible matches.

## Capability gaps blocking the six operator demos

| Missing capability | Issue | Blocked steps |
| --- | --- | ---: |
| `anchored-screen-draw`: non-obscuring text notes, circles and arrows anchored to a moving window with zero video input | no issue yet | 6 |
| `frame-settle-guard`: reject lagging/stale capture frames and wait for visual settle | no issue yet | 6 |
| `pixel-modal-guard`: detect unexpected modal dialogs from pixels alone and dismiss safely | no issue yet | 6 |
| `scale-invariant-vision`: reacquire targets accurately after DPI scale changes | no issue yet | 6 |
| `visual-duplicate-guard`: detect duplicate titles/labels from pixels and disambiguate | no issue yet | 5 |
| `file-manager-ops`: open folders/files, move named files and rename with sandbox filesystem proof | no issue yet | 4 |
| `interruption-report`: on spoken Stop mid-drag/draw/scroll, release input and report state | no issue yet | 4 |
| `natural-window-layout`: natural tiling and side-by-side pairing with external geometry proof | no issue yet | 3 |
| `open-named-folder`: open a named user folder directly in the file manager | no issue yet | 2 |
| `scroll-and-dedupe`: scroll paginated views without double-counting overlapping boundary rows | no issue yet | 2 |
| `window-focus-by-name`: raise and focus a named open window directly without a numbered list | no issue yet | 2 |
| `window-fullscreen-close`: toggle fullscreen and close only the named or referenced window | no issue yet | 2 |
| `board-card-move`: move one named card across columns with post-redraw proof | no issue yet | 1 |
| `board-card-reorder`: reorder a card relative to another within a column with order proof | no issue yet | 1 |
| `browser-open-link-new-tab`: open a visible/referenced link in a new tab without losing current tabs | no issue yet | 1 |
| `browser-open-url-or-bookmark`: open a named page or bookmark by natural phrase | no issue yet | 1 |
| `multi-monitor-scale-layout`: move/tile windows across monitors at different DPI scales | no issue yet | 1 |
| `open-any-app`: open any installed application by name (e.g. Calculator) | #255 | 1 |
| `visual-search-annotate`: visually locate, circle, number and count all visible matches in non-selectable text | no issue yet | 1 |

## Headless fixture verification (`GTK_A11Y=none`)

All 6 distinct `demo_*.py` GTK4 fixtures under `tools/desktop-access/day/fixtures/` were launched and verified inside a disposable headless Mutter Wayland session (`dbus-run-session -- mutter --wayland --headless --no-x11 --virtual-monitor 1920x1080 --virtual-monitor 2560x1440 --wayland-display ghost-demo-lab`) with `GTK_A11Y=none` and isolated `/tmp` `HOME`/`XDG_RUNTIME_DIR`:

```sh
python3 -B tools/desktop-access/day/fixtures/demo_verify_headless.py
```

Result: **12 of 12 launches across all 6 distinct `demo_*` GTK4 fixtures passed** (every window mapped, wrote `"ready"` and `"shutdown"` JSONL records plus its state JSON snapshot, opened its modal when passed `--modal`, and `demo_debate_video.py` ticked live playback frames with `video_stray_inputs == 0`):

- `demo_window_manager.py` (`--scale 1.0 --secondary-scale 1.5`, and `--scale 1.0 --secondary-scale 2.0 --modal --duplicate-labels`)
- `demo_debate_video.py` (`--scale 1.0`, and `--scale 1.5 --modal --lag-ms 20`)
- `demo_launcher_browser.py` (default, and `--scale 1.5 --modal --duplicate-labels`)
- `demo_file_browser.py` (default, and `--scale 1.5 --modal --duplicate-labels --lag-ms 20`)
- `demo_kanban_board.py` (default, and `--scale 2.0 --modal --duplicate-labels --lag-ms 20`)
- `demo_chat_stream.py` (default, and `--scale 1.5 --modal --duplicate-labels --lag-ms 20`)

## Limits and next measurements

- The 6.1% score is entirely simulated by `fake.py` (main at `6b7dd12b`). It does not yet exercise the batch 5/6 Rust compositor, Jev decision engine, or voice pipeline.
- Real scoring requires connecting the native replay driver to Ghost's compositor seat, overlay layer, and evidence recorder, then evaluating each `demo_*.py` fixture's external JSONL log and sandbox filesystem directly with `GTK_A11Y=none`.
- Multi-monitor scale geometry (`1.0x` vs `1.5x` / `2.0x`), non-input-stealing window-anchored overlays over a real playing video, and visual search over dense non-selectable chat text still require live verification with real speech and physical displays on the workstation.
