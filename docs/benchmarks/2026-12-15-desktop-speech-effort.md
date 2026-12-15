# Paired desktop speech effort replay

The short script took **53 operator words**, down from **58** in the
long script, a saving of **5 words (8.6%)**. Each script scored 17
hands-free steps and one successful spoken recovery, with zero wrong
actions, blocks or hands-on assists. Each had one intended navigation
transition and zero unintended transitions in the observable fixture state.

| Decision | Original words | Short words | Saved |
| --- | ---: | ---: | ---: |
| P5 Short cues | 20 | 18 | 2 |
| P16 The other one | 9 | 12 | −3 |
| P17 Distinguishing question | 3 | 2 | 1 |
| P9 Five likely choices | 8 | 4 | 4 |
| P18 Spoken handles | 9 | 9 | 0 |
| P22 Back to it | 9 | 8 | 1 |
| **Total** | **58** | **53** | **5** |

Run `python3 -B tools/desktop-access/day/scenarios/effort/effort-replay.py
--trace` from the checkout. The entry point compiles the actual Rust decisions
with standalone `rustc` in a temporary directory and runs the existing
`day.load_scenario` and `day.run_step` on both files. It checks that events,
expectations and forbidden transitions match across the pair. The fixtures
live in a subdirectory so the regular profile and fake replay continue to
use their original grammar and activity weights.

The counts include the spoken `ghost` address, mode entry, two scripted
background/literal attempts, and all attempts and recoveries the harness
ran. The cough fixture passes an empty transcript, which contributes zero
words. There is no dictation payload. Baseline routes and observations are
synthetic. Fixture events stand in for prior delivery, acoustic evidence
and live revision checks. The probe models previews and navigation, and has
no app-action dispatcher. The replay therefore measures these scripts and
their modeled transitions. It supplies no estimate for words per hour,
acoustic recognition accuracy, accidental real-world actions, menu listening
time, or completion over a working day. In this pair “the other one” cost
more than explicit highlighting and refresh, and handles broke even.

## Closed decisions

| Question | Inputs | Allowed answers | On wrong or uncertain evidence |
| --- | --- | --- | --- |
| Which one-word cue is available? | Final addressed command evidence, explicit active mode, adopted bindings, current navigation/reading availability | Windows, choices, read, next, back, or none | Use the full grammar. Literal and unverified input cannot enable or use these cues. |
| What does “the other one” exclude? | Exact repair phrase, last delivered view, live view, unconsumed flag, IDs and highlighted ID | Preview one alternative, offer the remaining subset, refresh, or none | Refresh or inspect. A preview cannot submit a second effect even if the previous outcome is uncertain. |
| Which question costs the least to answer? | Full set of same-name candidates, verified pane/row/side/role, original numbers, local word and recognition costs | Typed pane, row, side, role or number question, or none | Use the ordinary numbered menu. A stale or out-of-set answer yields no target. |
| Which five choices should be read first? | Full eligible set, original slot numbers, relevance and roles, explicit full-list request | Ordered slots and omitted count, or ordinary full menu | Say the omitted count and offer “all”. Full-view eligibility and duplicate checks still apply. |
| Which handles can be spoken distinctly? | View, IDs, fixed alphabet, local directional confusion predicate and any frozen assignment | Stable assignment or ordinary numbers | A conflict or unknown calibration uses numbers. A stale handle yields no target. |
| Where does “back to it” resume? | Bounded interruption stack, verified live revision for its top location and pending-question state | Navigate to bookmark, choose current place/revision, or none | Offer current choices when revision differs or is uncertain. A missing location yields none. |

The question scorer assumes equal prior probability for each candidate. It
minimizes expected remaining candidates plus the sum of caller-supplied
word-equivalent speaking costs for each group label. It omits dimensions
with missing metadata, no split, or unavailable costs. Shortlist role
diversity breaks ties between equally probable candidates before stable
number order. Scores and handles are local and bound to the delivered view.

## Coordinator integration

- Add `mod effort;` alongside the other desktop modules in
  `crates/ghostd/src/desktop/mod.rs`. The effort code has no dependencies
  beyond the standard library.
- At `coordinator.rs::receive`, preserve raw leading address evidence
  before `action` strips it. Keep local Stop and quiet handling,
  playback/onset rejection, Pause/Exit/Off and literal routing ahead of
  effort. Carry a normalized command core and trusted final command
  evidence to the listening branch. Call
  `effort::parse(&str, Input, Option<Cues>, Cues) -> Option<Command>`
  there, before legacy short aliases. Use `Input::Unverified` when the
  input path has only a transcript and lacks reliable directed speech
  evidence. An address in the transcript is insufficient to distinguish
  room speech or noise. Keep the new short path disabled until that
  evidence is available. Existing bare “read”, “next” and “back” currently
  route through the legacy grammar. Gate those spellings in the same
  branch if enabling the explicit-mode guarantee, retaining “read text”,
  “next choices” and “previous choices”.
- On `EnableCues`, speak the active bindings and enable them only after
  complete delivery. Read adopted bindings per current application.
  Clear the active mode on app change, Stop, Pause, Exit or entry to
  literal dictation. Route `Cue::Windows` to the existing list-window
  action, `Choices` to `Action::Show`, `Read` to the existing “read
  text” action, and `Next` / `Back` to current-menu paging only.
- Keep effort alongside `listen`'s delivered `menu`, publishing it only
  inside the successful delivery branch. Mint a fresh `View` whenever
  the eligible set, order, modal, focus, generation or delivery changes.
  Invalidate the view on Stop, interruption, worker loss and any attempted
  dispatch, including one with an uncertain receipt. Call
  `choices::other(Option<Command>, View, View, bool, &[Candidate],
  Option<Id>) -> Other`. Show `Highlight` / `Offer` through
  presentation. Use fresh observation for `Refresh`. For an unparsed
  repair, keep ordinary Help/inspection available.
- Before menu delivery, call `choices::shortlist(&[Candidate], bool) ->
  Option<Shortlist>` with the full eligible set. Speak `disclosure()`
  alongside the ranked slots. Route `Command::All` in the live shortlist
  context to the full current numbered view. During duplicate resolution,
  call `choices::question(View, &[Candidate], impl Fn(Answer) ->
  Option<u16>) -> Option<Question>`, speak `Question::phrase()` and
  route `Command::SplitAnswer` through `Question::resolve(View, Answer)
  -> Option<&[Id]>` only when that question was delivered. Keep the
  original eligible identities and slots as the source of truth.
- Before delivery, call `handles::assign(View, &[Id], Option<&Handles>,
  impl Fn(Handle, Handle) -> bool) -> Option<Handles>`. Only route
  `Command::Handle` through a delivered `Handles::resolve(View, Handle)
  -> Option<Id>`. Announce “handle” before the spoken word. Treat both
  split answers and handles as preview/refinement. Require the existing
  target revalidation and deliberate action route to dispatch.
- On a verified interruption, push a `resume::Bookmark` onto the stack
  and keep at most `resume::MAX_BOOKMARKS` entries with newest last.
  Route `Command::Resume` to `resume::decide(&[Bookmark], bool,
  impl FnOnce(Location) -> Live) -> Resume` using fresh identity and
  revision evidence. On `Navigate`, use the existing navigation-only
  route, recheck before dispatch and pop after verified arrival. On
  `Choose`, offer current revision/location choices through presentation.
  Bookmarks carry no replayable actions.
- Implement `effort::memory::EffortMemory` over the desktop memory
  store (#256). Its methods are `load_adoption(app)`,
  `save_adoption(app, &Adoption)`, `load_resume_stack()` and
  `save_resume_stack(&[Bookmark])`. Map app, alias and bookmark IDs to
  durable opaque identities. The adapter owns persistence and validation;
  call it outside the speech decision. Persist adopted cues and alias IDs
  per app and save the stack on verified changes. Restore a stack only
  through fresh revision checks. Mode activation still requires a spoken
  opt-in. Storage or validation failure leaves the full grammar available.
