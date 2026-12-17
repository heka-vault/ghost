# Control by intent: what the person means ends the writing

17 December 2026, branch `feat/desktop-control-by-intent`. Epic #216, loop #259.

In the fleet install check the recogniser heard "Ghost, stop dictating." as
"Go stop dictating", and "Stop." as "Stapen!". Ghost typed both, kept
writing, and then typed every later request into the document ("Save it as
heating. Make the purple elephant dance on the ceiling. Open Files."). A
phrase list decided when writing ended (`FINISH`, `command()` and
`addressed_request()` in `coordinator/desk/dictation.rs`), and it accepted a
loose name only when it ended in "st".

Now every utterance while Ghost writes is judged for what the person means:
more text, finish (keep the text), cancel (drop it), the local Stop, or, in a
natural draft, a request handed to the normal request path
(`coordinator/desk/control.rs`).

## How it decides

- **Natural draft** (the passage path, words shown live as they are spoken):
  one closed question, `writing`, to the decision engine per utterance after
  the first. The answer counts at confidence 0.5 or above. Otherwise, after a
  timeout of 450 ms, or on an error, the local rule decides.
- **Literal dictation** ("Write this…", the words buffered and inserted once):
  this is an explicit private recording under ADR 0082 as amended on
  17 December, so nothing is sent. The local rule alone decides.
- **A protected or unseen field:** nothing is sent. The local rule decides.
- The name is evidence (`name_like_first`), never a requirement. A name heard
  as its own piece just before an ending ("Ghosts" / "Stop dictating.", under
  0.6 s apart) goes with the ending.
- A lone "Stop" in a draft is still the local Stop before any decision, as
  before (`hear::immediate`).

### What is sent for one decision (ordinary draft only)

| field | what | bound |
|---|---|---|
| `words` | the final utterance as heard | 240 bytes, else nothing is sent |
| `name_like_first` | a word like the name opens it (local matcher) | boolean |
| `quoted` | it opens or closes with a quotation mark | boolean |
| `continues_sentence` | the written text was left mid-sentence and this picks it up quickly | boolean |
| `ends_mid_sentence` | the written text ends without a sentence end or on a word like "to" | boolean |
| `nothing_written` | nothing written yet in this passage | boolean |
| `pause_seconds` | silence before it | to 0.1 s, at most 30 |

The written text itself, partial speech, and anything in literal dictation
are never sent. Nothing about the decision reaches a log, the journal or a
trace except `writing=<choice> by=<engine|local|private>` and its time.

### The local rule

Used alone when there is no engine, on a timeout or an unsure answer, in
literal dictation and in a protected field:

1. Quoted speech is text. Speech that picks up a sentence left open
   (quickly after it, or after a word like "to" or "the") is text, unless it
   opens with a name-like word.
2. An ending phrase alone is that control: stop or done dictating, end or
   finish dictation, stop or done writing, that's all, I'm done, I'm finished,
   done, that's it. The same holds for cancel dictation, and for the
   recogniser's "canceled dictation". A polite word may follow (now, thanks,
   please, here).
3. With one short word in front ("Go stop dictating", "Coast, done
   dictating", "Okay, that's all"), or as one clause of an utterance of six
   words at most ("That's it, I'm done", "Never mind. Cancel the
   dictation"), it counts only after a pause of 0.6 s or with a name-like
   word.
4. "Stop" alone (also "Stop now", "Stop, stop") is the local Stop only after
   a pause or with a name-like word.
5. In a draft, a command the deterministic router already knows ("Open
   Files", "Send it", "Close the window" with the router's own families)
   after a pause is a request.
6. Everything else is text.

What it gets wrong on the set: badly misheard endings ("Stapen", "Zdoby",
"Goes to Stomp", "Ghost and dictation", "Dan dictering", "Danny"), endings
it has no phrase for ("Ghost, throw all of that away"), and requests the
router does not know ("Save it as heating", "Read it back to me", "Undo
that"). It ends writing on a sentence that starts like a router command
("Open the attachment before the meeting.", 3 of 220).

## The labelled set

71 lines in context, each with the text written so far, the pause before it,
the mode (draft or literal dictation) and the intended meaning. The test
voice (Kokoro `am_michael`, as the rig uses), `af_heart` and `bm_george`
spoke each line. Silero cut it into segments and Parakeet read them, as the
rig does (`control/tests.rs`, `hear_the_writing_set`). That gives 213 items.
Seven recogniser outputs recorded in earlier runs were added: the fleet
check's "Go stop dictating.", "Stapen!" and the three typed requests, and two
from the old test table. That makes 220 in all
(`control/said.json`, `control/heard.jsonl`).

The recogniser changed the words of 21 of the 213 items. "Stop." became
"Stapen." (as in the fleet check) and "Zdoby.". "Ghost, stop." became "Go
stop." and "Goes to Stomp.". "Done dictating." became "Dan dictering.".
"Ghost, end dictation." became "Ghost and dictation." in all three voices. 26
lines came back in two segments, such as "Ghost Star. Stop dictating."; the
set joins them into one utterance, which is a simplification.

Composition: 93 text (mentions of stopping, quotations, continuations, single
words like "Go", "Good", "Okay"), 63 finish, 12 cancel, 13 stop, 39 requests
(in a draft; in literal dictation a request is text).

## Results

Two errors are counted apart. **Typed** means a control or request was
written into the document. **Ended** means writing ended in the middle of
text.

| rule | right | typed | ended |
|---|---|---|---|
| Today's phrase rule | 122 of 220 | 97 | 1 |
| The new local rule alone | 178 of 220 | 39 | 3 |
| The engine alone (every item asked as a draft) | 203 of 220 | 14 | 3 |
| As built: the engine in drafts with the local rule behind it, the local rule in literal dictation | **204 of 220** | **15** | **1** |

Today's rule is the old phrase matcher only. In a draft the old path also
asked the engine whether an addressed utterance was a request, but the
offline fixture engines never answered that question.

### Today's rule

| wanted \ decided | text | finish | cancel | stop | request |
|---|---|---|---|---|---|
| Text | 92 | 0 | 0 | 1 | 0 |
| Finish | 39 | 24 | 0 | 0 | 0 |
| Cancel | 8 | 0 | 4 | 0 | 0 |
| Stop | 11 | 0 | 0 | 2 | 0 |
| Request | 39 | 0 | 0 | 0 | 0 |

### The new local rule alone

| wanted \ decided | text | finish | cancel | stop | request |
|---|---|---|---|---|---|
| Text | 90 | 0 | 0 | 0 | 3 |
| Finish | 5 | 58 | 0 | 0 | 0 |
| Cancel | 4 | 0 | 8 | 0 | 0 |
| Stop | 4 | 0 | 0 | 9 | 0 |
| Request | 26 | 0 | 0 | 0 | 13 |

### The engine alone (live, `jev-1.14.0`, TypeSafe direct)

| wanted \ decided | text | finish | cancel | stop | request |
|---|---|---|---|---|---|
| Text | 90 | 0 | 0 | 1 | 2 |
| Finish | 4 | 59 | 0 | 0 | 0 |
| Cancel | 1 | 0 | 11 | 0 | 0 |
| Stop | 4 | 0 | 0 | 9 | 0 |
| Request | 5 | 0 | 0 | 0 | 34 |

### As built

| wanted \ decided | text | finish | cancel | stop | request |
|---|---|---|---|---|---|
| Text | 92 | 0 | 0 | 1 | 0 |
| Finish | 4 | 59 | 0 | 0 | 0 |
| Cancel | 2 | 0 | 10 | 0 | 0 |
| Stop | 4 | 0 | 0 | 9 | 0 |
| Request | 5 | 0 | 0 | 0 | 34 |

The 16 it still gets wrong:

- **Literal dictation, local only (5).** "Ghost and dictation." three times,
  "Danny.", and "Never mind Cancel the dictation." (the recogniser dropped the
  full stop, so the clause rule did not see two clauses).
- **Misheard Stop (4).** "Stapen." twice (one from the fleet check), "Zdoby.",
  and "Goes to Stomp.". The engine's top choice for "Stapen" was stop, at
  0.37 in the first run, under the 0.5 floor.
- **Requests the engine read as text (5).** "Make the purple elephant dance
  on the ceiling." four times; it is arguably a sentence. "Save air as
  hearing." once.
- **Ghost, throw all of that away (1)**, read as text.
- **"stop." after "I told him to", 0.3 s later (1)**, read as Stop. In a
  draft the local Stop goes first anyway.

**Caveat:** the question's wording was revised once after the first live run
on this same set. The first wording scored 180 alone and 198 as built (8
ended mid-text: "That's all we know so far.", "Okay.", "Thanks."). The
revision added that a sentence saying more after the ending words, a short
reply and a quotation are text, and put "stop writing" under finish. No
held-out set was kept, so the second score is optimistic.

### The unclear case

In 14 of 220 the engine was unsure (under 0.5). In 7 of 220 it was unsure
and its top choice was on the other side of text or control from the local
rule. In most of those the truth was text ("Thanks.", "Okay.", "I'm done
with the budget review."). Only one was a missed control ("Stapen"). Asking
"Stop writing?" there would interrupt correct writing six times for each
time it helped, so no question was built. Unclear falls back to the local
rule, which keeps writing unless the words are plainly an ending. Words in a
draft stay provisional until that decision, so nothing is committed before it.

## Timings

- **Spoken to decided:** the engine's round trip for one decision, measured
  over the 220 live questions, was **89 ms median, 130 ms p90, 212 ms at
  most**. No question timed out. The local rule takes microseconds. The
  decision waits for the final words, so spoken to decided is the
  recogniser's final read plus that round trip.
- **Spoken to shown:** unchanged. Partial words still go straight to the
  editor or the bubble (`passage_partial`, the bubble before the decision in
  literal dictation). The decision runs only on the final words, and those
  words were already shown provisionally. In a draft, a word is committed
  only after the decision, so a control is withdrawn before it is committed.

## Tests that changed

`dictation.rs`: `literal_endings_keep_every_word_until_the_final_control`
pinned word matching. It is replaced by
`literal_writing_ends_when_the_person_means_it`, where each piece has an
explicit pause. Before, every piece arrived at the same instant.

- `["Good.", "Stop dictating."]` was "Hello. Good." and `["Go.", "Stop
  dictating."]` was "Hello. Go.". Now a short word said within 0.2 s of the
  ending is the misheard name and goes with it ("Hello."). After a 1.5 s
  pause it is the person's own text ("Hello. Good.", "Hello. Go.").
- `["Ghost, stop."]` was a cancel ("Dictation cancelled"). It is now the
  local Stop.
- New rows: "Go stop dictating." after a pause finishes; "Okay, that's all."
  finishes; a lone "Stop." after a pause is the local Stop; "Stapen!" stays
  text in literal dictation (a private recording, so local only), pinned as
  the local rule's known limit.
- Every other row keeps its expected result, now with its pause stated.

`passage.rs`: `passage_endpoint` returns `Endpoint::{Consumed, Route, Stop}`
in place of `true` and `false`; the old tests keep their meaning.
`fixture_draft_boundaries` (live, ignored) keeps only the question of whether
a sentence opens a draft; its in-draft rows moved to the labelled set. New:
`each_utterance_in_a_draft_is_judged_for_what_it_means` and
`nothing_is_sent_for_a_protected_field`.

Unchanged: every test of privacy, cancellation, delivery and data
preservation, `a_prepared_reply_requires_the_same_verified_buffer_before_delivery`,
`losing_the_window_or_one_piece_refuses_the_whole_insert`,
`provisional_words_are_data_and_only_finish_supplies_a_send_receipt`, the
correction and focus tests, and the F9 dictation path (`crates/ghostd/src/dictation/`),
with `dictated_words_reach_only_the_composer` and
`dictation_never_reaches_the_wake_or_a_kept_take`.

## A natural opening typed nothing (fleet check)

"I'm going to write a short note about the heating." starts a draft only when
the separate `passage` question answers `intro` at confidence 0.5 or above
(`passage.rs`, after the gates: addressed, an unprotected focused field, six
words or more, not a fast command). Offline, neither fixture engine answered
that question (the in-tree one returned an error and the VM's raised a
`KeyError`), so no draft ever began. The sentence went to the request path,
and so did the next one. Both fixture engines now answer it. Live, the
engine abstains on this sentence (no answer at 0.5) even after its criterion
was reworded; the three other openings in the live test pass. The opening is
the same kind of decision but a separate question; it is not fixed here.
Folding it into the writing question, as a choice made before writing starts,
is the next step.
