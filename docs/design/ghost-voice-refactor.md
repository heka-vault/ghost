# Ghost voice refactor: implementation plan

This plan turns [Ghost as a voice interface](ghost-voice-interface.md), the operator's direction
of 2026-12-14, into work an engineer can pick up without the conversation behind it. The
decisions are recorded in [ADR 0081](../adr/0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md)
for the product scope. Technical interfaces below are working proposals.
This updates [ADR 0080](../adr/0080-one-ghost.md).
Where this plan disagrees with CLAUDE.md, an older ADR or `docs/original/`, this plan and ADR
0081 apply to the refactor. Update CLAUDE.md and `docs/architecture.md` in the PR that makes
each cutover, not before.

This plan uses three status words:

- **Implemented** means merged to `main` (release 2026.12.4, `83faa22f`).
- **In progress** means uncommitted in the shared checkout on 2026-12-14. CI hasn't run on it,
  and other sessions were still changing it while this plan was written. Check `git status`
  before you trust a line marked this way.
- **Proposed** means nothing is written yet.

## The target, in one paragraph

Ghost is a tray app that listens. When the operator says "write this down", Ghost puts the
words in a private draft. When they say "dictate this", Ghost types into the focused field once
they finish, and only if Ghost can confirm it's still the same field. Ghost handles voice controls and pending
answers locally, then routes ordinary commands to the one linked T3 Code thread. Ghost speaks the reply. When the thread
asks a question, Ghost speaks the question and sends the spoken answer back to the thread. A
harness that wants to speak or ask uses a local stdio MCP server, `ghostd voice serve`. The
only surfaces are the tray, the speech bubble, the draft and settings. Ghost adds no agents
and no approvals, and it writes the clipboard only when the operator presses Copy. The phone,
schedules, watches and outside-client management go away. Their data stays on disk.

**Acceptance test (from the proposal):** a day without typing. Working in an editor, the
operator dictates a paragraph, sends a task to the linked thread, answers its question by
voice and goes back to dictating. The editor keeps focus the whole time, no chat window opens,
and a screenshot on the clipboard is still there at the end.

## Decision matrix

| # | Question | Chosen | Not chosen | Why |
|---|---|---|---|---|
| D1 | Who does spoken work | The linked T3 Code thread, through the `t3` CLI | Ghost's own model and agents; the T3 HTTP or WebSocket API | T3 already has the project, model, tools and context. The CLI is documented, versioned (v0.1.16 checked) and runs as argv. |
| D2 | Which thread | One sticky link (environment, project, thread), stored in Ghost's private local link file and changed only by voice or the tray | The newest thread, focus or recent activity | A command must never go somewhere the operator didn't choose. |
| D3 | Harness-initiated speech and questions | `ghostd voice serve`: a stdio MCP server that forwards to the running daemon over a private Unix socket (owner-only, peer uid checked) | Keeping the HTTP listener and named clients (ADR 0048); posting answers as new T3 turns | The private socket limits access to the local account. A uid check alone cannot distinguish processes within that account. Bind replies to their originating connection and request. |
| D4 | An answer to a harness question | Returned on the same JSON-RPC request that asked | A new T3 turn | Posting it as a new turn would deliver the answer twice and break the request-to-answer binding. |
| D5 | What counts as a command during dictation | Only a standalone finish or cancel phrase | Command words anywhere in the text | "Run the tests" inside a paragraph is text. |
| D6 | Field dictation | Typed once, after an explicit finish, only if the focused field is the one recorded at the start; otherwise the text goes to the draft | Typing while the operator speaks; retrying a failed insertion | A partial insertion can't be undone safely. The keyboard portal can't confirm that an app accepted the text. |
| D7 | F9 | Uses the same focus check as spoken dictation and keeps the chosen tidy setting | Typing into whichever app has focus at finish | Switching fields must preserve the words as a draft. |
| D8 | The clipboard | Ghost never writes it on its own. The draft's Copy is the only write, and it happens in the shell. | Clipboard fallbacks; "Press Ctrl+V" | The operator's screenshot has to survive dictation. |
| D9 | Where the draft lives | Memory in the Tauri shell process, shown in the tray and a small editor window, never on disk | The main window's React state | The draft has to survive closing its editor and work with no main window open. |
| D10 | Approvals | None from Ghost. The harness keeps its own permission behavior. Ghost's gate only validates, runs and audits (ADR 0080). | Ask cards, sticky choices (ADR 0070), settling a change by voice | This is the operator's direction. |
| D11 | Retired features | The code and UI are removed. Their files, tables and tokens are left untouched and never replayed. | Migrating or deleting the data | Rollback and the operator's history both stay possible. |
| D12 | Prior memory | Ghost's stored transcripts and memory stay, readable only when explicitly recalled. Dictation and drafts never enter them. | Copying transcripts into each T3 project | This keeps the harness's context clean. |
| D13 | Visual operation | Later, opt-in, with its own switch, a visible indicator and a spoken stop | Bundling it with dictation's keyboard access | Screen sharing has to stay visibly separate from dictation. |

## Where things stand (evidence)

### Implemented on `main`

| What | Where |
|---|---|
| The dictation key, recording, pieces and cleanup, with typing through a keyboard-only RemoteDesktop session (ASCII only) | `crates/ghostd/src/dictation/` (`mod.rs`, `key.rs`, `desk.rs`, `typing.rs`, `portal.rs`, `cleanup.rs`, `review.rs`), [docs/dictation.md](../dictation.md) |
| The daemon's X11 clipboard owner | `crates/ghostd/src/dictation/clipboard.rs`, `clipboard/` |
| Speech model load: Parakeet and Kokoro in one `Models` load, so recognition depends on synthesis | `crates/ghost-voice/src/pipeline.rs` (the Kokoro load at about line 211) |
| The stdio bridge for outside tools, which forwards to the HTTP listener with a client token | `crates/ghostd/src/mcp.rs`, `crates/ghostd/src/outside.rs`, `crates/ghost-core/src/ghost_app/{outside.rs,outside_tools.rs,clients.rs}` |
| Questions (the `questions` table) and recall over stored turns | `crates/ghost-core/src/questions.rs`, `crates/ghost-core/src/recall.rs` |
| The phone | `crates/ghostd/src/phone/`, `crates/ghostd/src/phone_host.rs`, `crates/ghost-rtc/` (used only by `ghostd`), `apps/mobile/`, [docs/phone-protocol.md](../phone-protocol.md) |
| Schedules and runs | `crates/ghost-core/src/schedules/`, `crates/ghostd/src/schedules.rs`, `crates/ghost-core/src/ghost_app/schedules.rs`. A run due longer than its grace window is recorded as missed, not run (`schedules/jobs.rs`, about line 879). |
| Watches and webhooks | `crates/ghost-core/src/watches.rs`, `crates/ghost-core/src/hooks.rs`, `crates/ghostd/src/hooks_listener.rs`, `crates/ghost-core/src/ghost_app/watches.rs` |
| Listener settings | `GHOST_PHONE_LISTEN`, `GHOST_HOOKS_LISTEN`, `GHOST_MCP_LISTEN` in `crates/ghostd/src/config.rs` (about lines 438 to 440) |
| The store: one SQLite file at `~/.local/share/ghost/ghost.db` | `crates/ghostd/src/config.rs` (about line 208), tables in `crates/ghost-core/src/store.rs`, among them `turns`, `compactions`, `questions`, `proposals`, `operations`, `schedules`, `schedule_runs`, `outside_clients`, `permission_choices` |
| What `ghostd uninstall` lists (ADR 0071) | `crates/ghost-core/src/leftovers.rs` |
| Developer switches, the closed list of environment variables | `ghost_api::developer::SWITCHES` (`crates/ghost-api/src/developer.rs`, about line 113) |

### In progress in the working tree

| What | Where |
|---|---|
| Spoken openings distinguish private notes from field dictation and preserve the first sentence. Reserved audio stays out of wake takes. | `wakeword::dictation_opening`, `Spoken`, `PassiveWake` and `start_spoken` |
| Parakeet and Silero can run wake detection and dictation when Kokoro, espeak-ng or Smart Turn fails. The daemon retries speech in the background. The existing `models_ready` flag still describes the full set. | `crates/ghost-voice/src/pipeline.rs`, `SplitModels` in `crates/ghostd/src/daemon.rs`, `crates/ghostd/tests/recognition.rs` |
| Spoken and key dictation check field identity via AT-SPI. The portal types once when the field matches and the keyboard is ready. | `crates/ghostd/src/dictation/{focus.rs,mod.rs,typing.rs,portal.rs}` |
| A manual trigger is never a note | `a_manual_trigger_with_the_same_words_never_starts_a_voice_note` in `crates/ghostd/src/wake.rs` |
| Standalone finish and cancel phrases | `note_done` and `note_cancel` in `crates/ghostd/src/dictation/mod.rs` |
| Notes, typing failures and recordings started by `ghostd dictate` use `DictationOutcome::Draft`. The daemon's clipboard owner has been removed. | `start_from` and `deliver` in `crates/ghostd/src/dictation/mod.rs` |
| The tray holds one in-memory draft. Edit, Copy and Discard work independently of the main window. Live clipboard behavior still needs a GNOME check. | `apps/desktop/src-tauri/src/draft.rs`, `bridge.rs` and `apps/desktop/src/app/DraftSurface.tsx` |
| Live replies follow the spoken clause. The light bubble stays for about three seconds after playback unless interrupted, hidden or replaced by a dictation. | `apps/desktop/src/floating/{Floating.tsx,reply.ts,watchShell.ts}`, `apps/desktop/test/{reply-bubble,voice-bridge-bubble}.test.ts` |
| The presentation window and its tray action are gone. The larger floating room is still optional. Fresh installs start with only the speech bubble enabled. | `apps/desktop/test/stage-removed.test.ts`, [overlay guide](../floating-room.md) |
| T3 CLI adapter, private link file, command router and explicit Settings picker | `crates/ghostd/src/{t3,commands}/`, `crates/ghost-api/src/thread_link.rs`, `apps/desktop/src/screens/settings/ThreadLink.tsx` |
| Private MCP transport for `say` and `ask` | `crates/ghostd/src/mcp/voice_channel/` |
| Experimental voice routing and playback behind `GHOST_COMMANDS=t3`. A live round trip still needs verification. | `crates/ghostd/src/voice_bridge/`, `crates/ghostd/src/daemon.rs` |
| The Android sources and build targets are removed. The daemon transport remains. | `pnpm-workspace.yaml`, `Makefile`, `tools/version.py` |
| Tray items: Finish dictation, Cancel dictation, Show speech bubble, Dictation settings | `apps/desktop/src-tauri/src/tray.rs` |
| The main window and speech bubble both show "Taking a note" or "Dictating to app" based on the current destination. | `dictationTitle` in `apps/desktop/src/app/dictation.ts` |
| Recovering a saved Escape grant without a dialog | `saved_escape` in `crates/ghostd/src/dictation/desk.rs` |
| The automatic gate: old permission rules are ignored at start and on reload, routes are still read, and the file isn't written | `WriteGate::automatic` in `crates/ghost-core/src/gate.rs`, `AutonomyPolicy::load_runtime` in `crates/ghost-core/src/policy.rs` |
| Removing the agent and policy UI: the rail's agents, `screens/conversations/`, `screens/policy/` and their tests are deleted, the voice picker has moved to Settings, and old addresses redirect | `apps/desktop/src/screens/settings/{VoicePicker.tsx,voices.ts}`, `apps/desktop/src/app/routes.tsx`, `apps/desktop/src/screens/settings/moved.ts` |

### Integration still needed

Verify the end-to-end command router, speech channel and tray controls on
the workstation. The remaining service removals are separate work.

For the balloon, run `pnpm --filter @ghost/desktop exec vitest run test/voice-bridge-bubble.test.ts test/reply-bubble.test.ts`.
The first suite feeds synthetic daemon events through the client, provider
and floating view. The second exercises the timing rules directly. Neither
checks native window placement or sound output. With the larger room off,
verify that the balloon stays at its starting position as the pointer moves,
that the editor retains focus, and that interrupting a reply removes it
without waiting for the three-second timeout. Check sharing with synthetic
text and **Hide Ghost** selected before using private material.

### T3 CLI evidence (v0.1.16)

Checked the installed help, read-only output field names, and the bundled
`apps/server/dist/binCli-*.mjs` and server schema. No test messages were sent.

- `t3 thread list --project <id|path> --json` returns an array, newest first.
  Without a project it uses the working directory. This release lacks
  `t3 project list`. Use an explicit project path or ID for initial discovery.
- `t3 thread show <thread> --messages N --json` returns `{thread, messages, error}`.
  The thread has `activeRunId`, `latestRunId`, `pendingRequestCount` and optional
  `pendingQuestionRequestIds`. Messages have `role`, `runId` and `text`. The latest
  assistant message is context and cannot identify a pending question.
- `t3 thread send <thread> - --wait --json` reads stdin. The bundled
  `cli.thread.finishRun` prints `{threadId, runId, status, reply, error}` with
  optional `output`. A completed run returns 0, a failed run 1. When input is
  needed it returns 2 with `status: "waiting"`, null reply and null error.
  It supplies no question, choices or request ID. A wait result also omits
  queue acknowledgement. Only announce a queue if a separate receipt says so.
- Without `--wait`, an answer receipt contains `threadId`, `requestId` and
  `delivery: "answered"`. The CLI's `answerPendingQuestion` selects the pending
  request itself. If it finds none it sends a new turn. Comparing the receipt
  detects a race too late to prevent delivery. Provide hands-free questions
  through the bound `ask` channel. For unverified CLI questions tell the
  operator input is needed in T3 Code and keep speech out of that turn.
- Thread subcommands take `--base-dir` but no environment flag.

## Interfaces and ownership

### Openings (crate `ghost-voice`, slice A)

`wakeword::dictation_opening` checks the start of a spoken wake for
`Spoken::Note` or `Spoken::Dictate` and returns the rest of the utterance.
Preserve that text as the beginning of the recording. During spoken
dictation, recognize only standalone finish and cancel phrases. All other
words are text. Keep this decision local and deterministic.

A manual trigger (the wake file, tray Wake or `/wake`) cannot start a
spoken note. The passive loop distinguishes `PassiveWake::Session` from
`PassiveWake::Spoken`. Only the latter can send a command to T3 or answer
a pending voice request.

### Command routing (`ghostd::commands`, in progress)

- Construct one `Router` over `T3Transport` and `RouterConfig`. Provide
  known workspace roots explicitly. The installed CLI has no project list.
  A new installation with no roots or link needs an operator-chosen project.
- `Router::hear` parses a complete utterance and returns an `Outcome` with a
  `Kind` and ordered speech. Keep dictation, microphone controls and playback
  interruption ahead of this call. Run the wait for a reply independently
  of the wake loop so a slow thread cannot block dictation or an answer.
- `LinkStore` holds environment, project and thread IDs and a timestamp in
  `t3-link.json` under the daemon data directory. Only an explicit voice
  choice or operator action on the local control API may change the link.
  Resolve titles at runtime. On a switch, invalidate old choices and keep
  outstanding answers and late replies associated with their source.
  Check the link again after inspecting the destination. A switch during
  inspection leaves the instruction unsent until an explicit “send it”.
  Discard a spoken answer to a question on the old thread. The final
  link check and the CLI send are separate operations, so a later change
  can still race with delivery.
- The tray opens Settings to choose a thread. The local control API at
  `/thread-link` supports GET, PUT and DELETE. POST `/thread-link/choices`
  lists candidates for one explicit project. Do not expose message bodies
  or a command-sending endpoint through this picker.
- A definitely unsent instruction stays in memory for “send it” or “never
  mind”. Never retry an uncertain delivery. The router requests a delivery
  receipt and follows the run separately. Announce queueing only when the
  receipt confirms it.
- `Router::ask` returns a question to speak and a receiver for that one
  answer. On cancellation or disconnect drop the receiver and call
  `withdraw_closed`. Never turn a late answer into a new instruction.
- The daemon's voice bridge handles playback. Defer ordinary replies during
  dictation, support “read the rest” and “repeat that”, and let “stop
  speaking” interrupt audio without stopping work. Suppress repeated
  announcements from `say` and a matching final reply for 60 seconds.
  When a reply adds detail, keep the new words.

### T3 adapter (`ghostd::t3`, slice B)

The adapter lives under `crates/ghostd/src/t3/` and uses existing dependencies.
Keep process transport and link persistence independent of speech and UI.

- `T3Transport::new(CliConfig, LinkStore)` runs the CLI directly. Use
  `T3Transport::with_cli` for tests. Message text travels on stdin.
- `list_threads`, `inspect_linked` and `send_to_linked` validate the explicit
  destination. Bound stdout and stderr separately (4 MiB each by default).
  Treat all returned text as data. Never interpret it as a local control.
- After `UncertainDelivery`, reconcile with the thread state. Never resend
  automatically. Tests use a fake CLI and synthetic fixtures. A live check
  can use a disposable thread with permission.

### Voice channel (`ghostd voice serve` and `ghostd::mcp::voice_channel`, in progress)

- **Process.** The harness starts `ghostd voice serve` as a stdio MCP server.
  The daemon binds the voice socket only with `GHOST_COMMANDS=t3`. The server
  offers two tools.
  - `say {text}` accepts up to 2,000 characters and returns an `outcome`
    of `spoken`, `deferred` or `silenced`.
  - `ask {question, choices?}` accepts a question of up to 500 characters and
    up to eight choices of 100 characters each. The same request returns
    `{answer}`, `{choice, index}`, or an `outcome` of `cancelled` or `timed_out`.
    A question expires after ten minutes.
- **Socket.** `$XDG_RUNTIME_DIR/ghost/voice.sock`, mode 0600, in Ghost's 0700 runtime folder.
  The daemon checks `SO_PEERCRED` uid and refuses any other. It shares no route with the control
  API (`api.sock`), so the rule that a model never reaches the control API still holds. The
  daemon assigns the channel on connection. Each JSON line from the client
  (`say`, `ask`, `cancel`) carries a request ID scoped to that connection.
- **Binding.** Each stdio process has its own channel. Keep pending questions
  in memory. Return answers only on the original request and cancel them on
  disconnect. Never replay a stale question after restart.
- **Answering.** Speak one question at a time. Only collect an answer while
  that request is active, after speech playback. A cancellation, a local control
  or the start of dictation takes precedence over answering. Never treat
  unaddressed background speech as the answer. It is matched against the choices with the fixed rules in
  `questions::match_choice`, and otherwise kept verbatim. No model reads or rewrites it.
- **Ghost's side never forwards anything else.** No recall, transcripts, settings, passwords,
  audio or control.

### Draft (Tauri shell, slice D)

- **State.** `apps/desktop/src-tauri/src/draft.rs` holds the text, a revision
  and recent appends in memory. Closing the editor keeps the draft. Quitting
  Ghost loses it. Keep words out of logs, menu labels and notifications.
- **Input.** The shell's event bridge (`bridge.rs`) appends the final text of a dictation whose
  outcome is `Draft`. The main process always connects as the composer (`X-Ghost-Composer: 1`),
  whether or not a window is open. The floating process sends `0`.
- **Editing.** A small window reads and writes through `draft_get` and
  `draft_set {text, base, page}`. Merge notes added during an edit. Reject edits
  older than another editor's write or the retained history.
- **Tray.** Edit draft… opens the compact editor. Discard draft… opens it
  with the text in view and asks before clearing it. Copy and Discard are
  disabled for an empty draft and while dictating. The shell checks the
  revision again for `draft_copy` and `draft_discard` from the editor.
- **Proposed voice actions.** `CopyDraft`, `DiscardDraft` and `ReadDraft` reach the shell as an action on the
  composer connection, never with words.
- **Copy.** Both explicit actions use the shell's GTK clipboard code
  and XWayland when needed. Verify both explicit actions with a screenshot
  on the clipboard. Running `ghostd dictate` must leave the screenshot intact.

### Field insertion (`ghostd::dictation`, in progress, M9)

- **The field.** Record the AT-SPI application bus name and object path of
  the focused editable object. Check identity immediately before typing and
  again afterwards. An application can reuse an object path, and focus can
  change between the check and the keys.
- **Inserting.** The current implementation uses portal keysyms. Evaluate
  `EditableText.insert_text` separately for Unicode and app compatibility.
- **Failures.** A changed field, a check that can't be made, or a failure lands in the draft
  with a spoken sentence. A failure that might be partial says so and never retries.
- **Testing.** Measure GTK, Firefox or Chromium, an Electron app, a terminal and an XWayland app
  separately and record them in this plan before relying on any of them.

## Slices that can start now

Work in the existing checkout so the in-progress changes are available.
Coordinate shared file edits before handoff. These are the initial ownership
boundaries. Later integration work may extend them once the owner finishes.

| Slice | Owns | Must not touch | Done when |
|---|---|---|---|
| **A. Voice capture in `ghostd`** | `crates/ghost-voice/src/{wakeword,stt}.rs`, `crates/ghostd/src/{daemon,wake,wake_takes}.rs` and `crates/ghostd/src/dictation/` | `apps/`, `crates/ghost-api/src/dictation.rs` (the event shape) | Field preview, explicit finish, cancellation and recovery pass. M1 also needs the separate model split and router. |
| **B. Standalone T3 CLI adapter** | `crates/ghostd/src/t3/` and its export in `crates/ghostd/src/lib.rs` | everything else | M2 passes |
| **C. Dormant agent and policy UI** (local removal verified) | `screens/conversations/`, `screens/policy/`, Settings voice picker and their tests | `apps/desktop/src-tauri/`, the daemon | Unreachable screens removed and voice tests pass. M3 still covers shared approval components. |
| **D. Tray-owned draft** | `apps/desktop/src-tauri/src/{tray.rs,bridge.rs,draft.rs,lib.rs}`, `apps/desktop/src/app/draft.tsx`, `screens/session/Composer.tsx`, the new draft window | the daemon's dictation logic | M4 passes |

Use the existing dictation event contract in A and D. Coordinate any
future schema changes across the API, generated client and both consumers.

## Milestones and their checks

Each milestone is one PR, or a few batched by area, with `make ci` green. A check named "on the
workstation" is done by the operator or with their permission (speaker tests only with
permission).

| M | What | Checks |
|---|---|---|
| **M0** | Identify the shared baseline and preserve existing edits. | Review `git status --short`, including untracked files, and record file ownership. Run scoped tests as work lands locally. |
| **M1** (A) | The `Opening` classifier and router with a fake sink. Dictation works without F9, a harness, the network or Kokoro: Parakeet, Silero and the wake load without the speech synthesis models, and a missing Kokoro is a note, not a failure of dictation. | Unit tests for every phrase in the proposal's table, mid-sentence quotes ("…and then run the tests…" stays text), a manual trigger never `Note` or `Field`, and a daemon test (`crates/ghostd/tests/daemon.rs`) with no Kokoro files that takes a spoken note into the draft. On the workstation: a note with F9 off and the network off. |
| **M2** (B) | `ghostd::t3` with fixtures. | Fake-program tests for exit 0, 1 and 2, a timeout, garbage output, oversized output and a cancel (the child is killed and the result is `Uncertain`). Document the exit-2 shape and its evidence. |
| **M3** (C) | No agents, rail roster, policy editor, permission cards or sticky choices in the desktop. Old addresses redirect. | `apps/desktop/test/settings-structure.test.ts` and the redirect tests. `pnpm typecheck`. No `#/agents` link left (grep). |
| **M4** (D) | The tray-owned draft. | Shell unit tests for append, stale `rev` and discard. A daemon test shows that a note with no main window open lands in the draft, not `NoDesktop`. On the workstation: note → close every window → tray Copy pastes the note. A note with no Copy leaves the earlier clipboard intact. |
| **M5** (A+B) | The hands-free round trip behind the developer switch `GHOST_COMMANDS=t3` (added to `SWITCHES`). Linking by voice and from the tray, persisted. | Router tests with the real adapter over the fake program: send → reply spoken, exit 2 → report that input is needed, never infer a question from a transcript, refuse ambiguous or changed requests, a broken link keeps the instruction, `Uncertain` never resends. On the workstation, against a throwaway thread: the acceptance test without the question step. |
| **M6** | `ghostd voice serve` and the socket. | Socket tests: a wrong uid is refused, two channels never get each other's answers, closing a process cancels its question, `say` during a dictation is deferred, dedup against the M5 reply works. On the workstation: a T3 thread whose provider has the server configured asks a question, and the operator answers by voice. **The full acceptance test passes here.** |
| **M7** | Cutover C2 and C3 (below): the outside-client system is retired. | `ghostd mcp serve` with an old config prints the migration line and serves the voice channel. No listener on `127.0.0.1:47824` (`ss -ltn`). `outside_clients` is unchanged (row count before and after). |
| **M8** | Cutover C4: the phone, schedules, watches, the full chat, the large floating room and the stage are removed. | `ghostd check` passes on a copy of the operator's `ghost.db` and folder. Every file and table in the preservation table is unchanged by hash or row count. `ghost_core::leftovers` tests still list every retired file. |
| **M9** | Field identity and "dictate this". F9 gets the same check. Cutover C5: the daemon's clipboard owner is removed. | An AT-SPI matrix recorded here. A focus change during a recording lands in the draft. No call to `clipboard.set` remains in `crates/ghostd` (grep). |
| **M10** | Later: opt-in visual operation. | Its own ADR first. |

## Critical sequencing

1. M0 is a local inventory. No commit, push or pull request is needed to begin.
2. A through D and the independent Android build cleanup can proceed in parallel.
   Start the focus checks from M9 with A. Keep the speech model split and
   command router separate from the capture changes until their files are free.
3. M5 needs M1 and M2. M6 needs M5's router and dedup. M7 needs M6 verified on the workstation.
   Never delete the old path before the new one has done a real round trip (the proposal's
   removal step 3).
4. Check the tray's event stream and compact editor with the main window closed
   before removing the full chat in M8.
5. Move the shared voice settings before any screen they live on is deleted. The voice picker
   has already moved (in progress). Check that Sound, Dictation, Model and General keep every
   setting that dictation, the wake and speaking need.
6. M9 verifies the complete field path. The development build can type when
   AT-SPI identifies the same field and the keyboard grant is ready. Otherwise
   it keeps a draft. Test a fresh installation separately from an upgrade.
   Settings › Sound › Dictation now has a separate **Allow typing** action
   through `POST /dictation/key/typing`. Verify the saved grant survives a
   restart with F9 off. Never open a permission dialog mid-note.

## Cutovers

| Id | From | To | The switch | How to undo |
|---|---|---|---|---|
| C1 | A spoken command opens a Ghost session with Ghost's own model | Commands go to the linked T3 thread | M5 ships `GHOST_COMMANDS=t3` as a developer switch, off. After the operator's acceptance-test day it becomes the default in its own PR. The old path stays until M8. | Set the switch off, or revert the default PR. |
| C2 | `ghostd mcp serve --client <name>` forwards to the HTTP listener | It prints one line to stderr ("Ghost now connects through `ghostd voice serve`; your client token is no longer used") and runs the voice channel | M7 | Reinstall the previous release. Tokens and `outside_clients` are untouched. |
| C3 | The listener on `GHOST_MCP_LISTEN`, `/clients`, Settings › Developer › Outside tools, `ghostd mcp add/list/remove`, `agent_ask`, `events_wait` and the client-made schedules | Removed. A set `GHOST_MCP_LISTEN` is logged once as ignored. `ghostd setup link` (ADR 0068) writes `ghostd voice serve` into Cursor's or Codex's file and shows the command for Claude Code. [docs/connect-ghost.md](../connect-ghost.md) is rewritten to tell an old integration to replace its `mcpServers` entry. | M7, same PR as C2 | Reinstall the previous release. |
| C4 | The phone listener, schedules and runs, watches, webhooks, the full chat, the large floating room, the stage and Today | Removed: `crates/ghostd/src/phone/`, `phone_host.rs`, `crates/ghost-rtc/`, `apps/mobile/`, `crates/ghost-core/src/schedules/`, `crates/ghostd/src/schedules.rs`, `crates/ghost-core/src/{watches.rs,hooks.rs}`, `crates/ghostd/src/hooks_listener.rs`, the `ghost_app` tools for them, their control routes and `openapi.json` entries (`make api-schema`), `apps/desktop/src/app/today.tsx`, `apps/desktop/stage.html`, `apps/desktop/src/floating/stage.tsx`, `screens/session/` except what the draft window reuses, the room scenes of `apps/desktop/src/floating/` (the bubble stays), and Settings › Phone. A set `GHOST_PHONE_LISTEN` or `GHOST_HOOKS_LISTEN` is logged once as ignored. | M8, one PR per area (phone, schedules and watches, desktop surfaces) | Reinstall the previous release (see Rollback). |
| C5 | The daemon writes the clipboard for `ghostd dictate` | `ghostd dictate` finishes into the draft, or is refused with `NoDesktop` when no shell is running. `dictation/clipboard*` is removed. | M9 | Revert the PR. |

## Data preservation

Preserve the operator’s existing data. Store the new thread link separately.
Old tables and files are left exactly as they are, even when no code reads them any more.

| Data | Where | After the refactor |
|---|---|---|
| Transcripts, compactions, memory, notes | `ghost.db` (`turns`, `compactions`, `conversations`), `~/.local/share/ghost/conversations/<slug>/` | Kept. Ghost's own are readable through explicit recall. Other agents' stay inactive (ADR 0080). |
| Ghost's folder | `~/.config/ghost/` (`AGENTS.md`, `apps.json`, `watches.json`, `hooks.json`, `policy.toml`, `skills/`, `out/`, `agents/`) | Not written. `watches.json` and `hooks.json` are no longer read after C4. `policy.toml` is read for routes only while routes exist. |
| Passwords and sign-ins | `passwords.vault` and its keyring key, each app's `oauth.json` | Kept and still used where an app is connected. |
| Schedules and runs | `schedules`, `schedule_runs` | Kept and never run after C4. No code marks them done or deletes them. |
| Outside clients | `outside_clients`, `clients_dir()` token files | Kept and never read after C3. |
| Questions, proposals, audit | `questions`, `proposals`, `operations`, `operation_events`, `permission_choices` | Kept. No pending change is replayed (ADR 0080). Voice channel requests stay in memory. |
| Phone pairing | `~/.local/share/ghost/phone.json`, 0600 (`GhostdSettings::phone_path` in `crates/ghostd/src/config.rs`) | Kept and not read after C4. |
| Wake takes | `wake/takes/` | Kept. Note openings are never kept (in progress). |
| The draft and dictated words | memory only | Never stored. |

`ghost_core::leftovers` keeps listing every retired file and folder, so `ghostd uninstall` still
removes them when the operator asks (ADR 0071).

## Rollback

- Every milestone up to M7 is additive or behind a switch. Turn the switch off, or revert the PR.
- After a removal (M7 and M8), the rollback is reinstalling the previous release
  (`docs/releasing.md`). Because no data was touched, it starts with everything it had.
- **One caveat for M8:** an older release resumes the schedules it finds. A run overdue past its
  grace window is recorded as missed and not run (`schedules/jobs.rs`). An `every` or `cron`
  schedule runs again at its next time. Say this in the M8 release notes, and tell the operator
  that rolling back also resumes their watches and phone.
- `make deploy-rollback` restores the previous workstation build for a `make deploy`.

## Later work, not part of these milestones

- Whether Ghost's own model, connected apps and Ghost's own app (`ghost_core::ghost_app`) stay
  once C1 is the default. They are untouched until M8. Decide at M8 with the operator.
- The realtime voice (ADR 0063) consults Ghost's model stage. Once C1 is the default, decide
  whether a consult goes to the linked thread or the realtime voice is retired.
- Sending the draft to the linked thread ("Ghost, send the draft").
- "Ghost, scratch that" during a note ([dictation recommendations](dictation-2026-12.md)).
- A distinct early chime for the trained detector, before the request is recognized.
- Opt-in visual operation (M10): named accessibility actions first, then on-demand screen
  observation and pointer input through the RemoteDesktop portal with a screen stream. This
  needs a visible indicator distinct from dictation's keyboard access, a voice stop that ends
  desktop control, and an ADR of its own.

## Open questions

1. **Answering a T3 question without a race.** `t3 thread send` answers whatever question is
   pending. A run ID and count alone cannot identify a question. Verify the
   request ID if available. A check followed by a send still has a race. Prefer
   the original MCP request for questions from the voice channel. Never
   convert an unverified answer into a fresh command.
2. **Live contract check.** Verify the bundled CLI behavior above against a
   disposable thread before relying on it in a release.
3. **The thread behind a stdio channel.** It's unknown whether T3 tells an MCP stdio server
   which thread started it. Without that, a `say` is attributed as "from T3 Code" and dedup
   matches on text alone.
4. **Environments.** `thread` subcommands take `--base-dir` but no environment. A link to
   another machine's environment isn't supported in M5. The current default
   identifier is `local`. Bind it to a specific installation before supporting
   multiple environments.
5. **Queued commands.** The wait result omits delivery status. Announce
   queueing only for an explicit `queued` receipt.
6. **AT-SPI coverage.** Electron apps and terminals may expose no editable-text object. The M9
   matrix decides which apps get direct typing and which always use the draft.
