# Skydive Linux parity fixture applications

Self-contained offline GTK4 (Python GObject) fixtures for the ten acceptance
scenarios and ten stretch demonstrations in
[`docs/research/skydive-for-linux.md`](../../../../docs/research/skydive-for-linux.md).

Every fixture:
- uses synthetic local data only (no network, no real accounts);
- runs cleanly with accessibility switched off (`GTK_A11Y=none`);
- appends JSON-lines records to `--log <path>` (and optionally writes latest
  state JSON to `--state-out <path>`) so outcomes and forbidden actions are
  checked independently of Ghost;
- supports `--scale <float>`, `--modal`, `--lag-ms <int>`,
  `--duplicate-labels`, and `--auto-quit-ms <int>`.

| Fixture | Scenarios | What it logs |
| --- | --- | --- |
| `mail_drafts.py` | Accept 1, Accept 6, Stretch 6 | Gmail compose opens (stray check), Typefully drafts, reply body, sends |
| `calendar_app.py` | Accept 2, Accept 4, Accept 6 | Month switches, scroll offsets, invite end/URL, unauthorized edits |
| `comment_thread.py` | Accept 3 | Active comment, Thread A replies, refresh, Thread B neighbor edits, duplicates |
| `route_map.py` | Accept 4, Accept 9 | Destination address, parking readout, waypoint order, walking time, reorders |
| `attachment_review.py` | Accept 5 | Two-window attachment transfers, duplicate drops, review result, Sam draft & send |
| `checkout_cart.py` | Accept 7 | Payment method, cookie/water counts, total cents, reloads, purchases |
| `declaration_form.py` | Accept 8 | Test-card field values, declaration checkbox state, submissions |
| `save_launcher.py` | Accept 10, Stretch 1 | Visible save confirmation, saves issued, quit-before-save, dialogue choice, slot |
| `phone_launcher.py` | Stretch 7 | Page switches, long-presses, folder members, outer window resize, uninstalls |
| `canvas_studio.py` | Stretch 4, 5, 8, 9, 10 | Rigs, CAD dims, tutorial pause/circle, dual-view arm/bin + freeze, board + photos |
| `media_timeline.py` | Stretch 2, Stretch 3 | Private/public stream titles, capture running, trims, export & staged upload |
| `spreadsheet_grid.py` | Stretch 6 | Ten weekday cells, live `=SUM(B2:B11)` total, two exported files |

## Headless verification

Launch all twelve fixtures inside a disposable headless Mutter Wayland session
with `GTK_A11Y=none`:

```sh
python3 -B tools/desktop-access/day/fixtures/verify_headless.py
```
