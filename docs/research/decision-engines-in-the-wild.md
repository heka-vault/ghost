# Decision engines in the wild

15 December 2026. A survey for Ghost’s voice-only desktop work
([ADR 0082](../adr/0082-local-desktop-access-by-voice.md),
[the desktop decision note](../design/desktop-decisions.md)).

Ghost’s prototype already decides a click by exact accessible name, in about
0.2 ms for 200 controls, and it keeps a language model off that path. The open
question is where a very fast closed-answer model would change a day of using
GNOME with no keyboard and no mouse. This note is what people are actually
shipping and measuring with that kind of model, and where the measurements
say not to.

## How this was gathered

There is no X API in this session. A fetch of `https://x.com/typesafeai`
returned 403, and that host was not retried. Nothing below is a tweet, a
thread, or a quote from X. If a claim lived only on X, it is absent.

What was opened: TypeSafe’s own docs and launch post, two arXiv papers, the
Cloudflare Clef launch post, the Laya project page, OpenRouter’s Banking77
write-up, Kanta Hayashi’s calibration post, Daily’s Smart Turn v3 post,
Aurelio’s semantic-router benchmarks, and GitHub READMEs and repository
metadata read through the GitHub API on 15 December 2026. Star counts are
that API’s, on that day. The community list
[AnotiaWang/awesome-decision-models](https://github.com/AnotiaWang/awesome-decision-models)
(784 stars, last push 14 December 2026) was used as a map. Entries on it that
this note does not discuss were not opened, and their numbers are not repeated
here.

Vendor benchmarks are labeled as vendor claims. “Inference” marks a conclusion
about Ghost, not a result the source reported.

## The interface everyone copied

On 15 September 2026 Diogo Almeida (TypeSafe, previously on the instruction-
following work behind ChatGPT) posted
[Introducing System One Models & Jev](https://typesafe.ai/blog/introducing-system-one-models-and-jev).
The product is a hosted model that takes a state and a set of questions whose
answers were declared by the caller, and returns a probability for each
allowed answer. It does not write text. The question types are Choice (one of
N), Noul (a yes/no probability), Score (a weighted level on a rubric you
name), and, from Jev 1.14.0 on 14 October 2026, Box (four edges of a
rectangle). Pricing on the
[models page](https://docs.typesafe.ai/models) is $0.042 per million input
tokens, output unmetered. The launch post’s own speed range is 70–500 ms
end to end, measured from laptops on the US West Coast. The same post says
the “193.6× faster, 444.6× cheaper” homepage figures come from workflow
evals scored against the average of two frontier models, on workflows written
by TypeSafe’s own capabilities team, and that those figures are the high end.

The [jaggedness page](https://docs.typesafe.ai/model-jaggedness) is the
vendor’s own failure list, and it is more useful than the launch post:

| Failure | What they tell you to do |
|---|---|
| Literal reading | Write the exact condition. Negation and implication are read at face value. |
| Counting and arithmetic | Count and calculate in code. Ask one yes/no per item if the predicate is semantic, then add the answers yourself. |
| Dates | Extract month, day, and year as choices. Compare them in code. |
| Indirection | One hop. Name the field. |
| Irrelevant state | Filter first. Unrelated detail acts as a distractor. |
| Adversarial text | State is data. An injected instruction can move the answer. |
| Option order | They have seen the first option win. Reorder and check. |
| Generation | Chaining choices to spell text is slow and bad. Extract candidates in code or with a generative model, then let Jev pick. |

[Box](https://docs.typesafe.ai/primitives/box) is marked not ready for
production. A Box question has no “absent” answer: something that is not in
the image still returns four edges. Their own pattern is a Noul in the same
request (“is the mug in this photo?”) and to ignore the box when that
probability is low. A small target in a large image is a miss; they suggest
choosing a tile first, then boxing inside the tile. Confidence thresholds
are explicitly “tune on your own images.” The image path requires a
`TypeSafe-Danger-Zone-Images: true` header.

Inference. Ghost’s design note already requires a presence check and overlap
with one known control before a box can be a click. TypeSafe’s docs agree,
and they add that the box API is still a prototype. A Box result is not a
cursor coordinate.

## What the independent measurements say

Three sources are worth more than the launch post, because they publish the
misses.

**OpenRouter, Banking77, 22 September 2026** (updated 16 October), Kenny
Rogers,
[Is Jev as Accurate as Frontier Models at Classification?](https://openrouter.ai/blog/insights/jev-vs-claude-opus-5-classification/).
All 3,080 Banking77 test utterances, 77 intents, the same one-line criteria
for both models. Jev 1.13: 81.0% accuracy (95% bootstrap interval 79.6–82.3),
macro-F1 80.5, median latency 175 ms, p95 270 ms, p99 353 ms, $0.11 per
1,000 requests, zero malformed responses. Claude Opus 5 with reasoning off
and a strict JSON schema: 84.4% (83.1–85.6), median 2,266 ms, $2.42 per
1,000 with the prompt cached. They agree on 89.3% of utterances. Fine-tuned
encoders on the 10,003 training examples sit in the low 90s, which neither
zero-shot system reaches. Confidence ranks errors (96.3% accuracy where
confidence ≥ 0.99, covering 58% of utterances; 29.6% where confidence < 0.5)
but OpenRouter says it is not a calibrated probability and that their cascade
table was fit on the same 3,080 rows, so it is an upper bound. At a 0.90
cutoff, 76% of traffic stays on Jev and accuracy is 84.0%, within 0.4 points
of Opus, at $0.69 per 1,000.

**Jiawei Li, 1 October 2026**,
[Fast Models, Slow Evidence](https://arxiv.org/abs/2610.02267)
([code](https://github.com/David-DL-Space/sys1-eval), 2 stars; the paper was
opened, the repository only for its existence). Paired Laya vs Jev 1.13 on
11 agent-harness decisions, 7,283 base cases plus 6,640 robustness variants,
byte-identical inputs. Jev is more accurate on 9 of 11 (+10.8 to +46.0
points). The two ties are the interesting ones: zero-shot model routing is
chance for both (Jev answers “cheap” on 99.5% of a balanced set), and RAG
relevance is 61.0% vs 60.5%. Laya changes 30.3% of answers when only the
option order is reversed (1.8% for Jev). At 50 similar tool names Laya is at
31%; on items with one unambiguous tool Jev is at 98.9% and Laya at 61.6%.
Among Laya answers with confidence ≥ 0.9, 26% are wrong. Latency is a
property of the path, not of the model class: Laya p50 is 31 ms on an RTX
2080 Ti and 200 ms on an Apple M4 CPU; Jev p50 is 325 ms from one client
site and 83 ms from another. The first draft of this study claimed a 23.9%
cost saving for a safety pre-screen; after counting the pre-screen’s own
tokens the saving is 4.3%, and a stricter threshold costs more than the
reviewer alone. The durable benefit they keep is latency: 34–41% of
requests released in about 0.3 s. A threshold chosen for 5% misses on one
half of the data has a 95th-percentile miss rate up to 17% on the other half.
Escalating Laya’s unsure answers to Jev saves about 45% of Jev spend and
drops accuracy from 76.7% to 70.7%.

**Lijuan Tang and Yuemeng Zheng, 26 September 2026**,
[Typed Decision Models: An Early Evidence Audit](https://arxiv.org/abs/2609.32160).
They read 28 arXiv papers from the first nine days after Jev’s release. The
abstract’s conclusion, which they repeat as Finding 1: the typed readout has
not shown an independent accuracy advantage over a comparable
label-probability readout. In the five papers that actually compare those
readouts, a dedicated head and an ordinary language-model head land in the
same place, and restricted option-logits match greedy generation whenever
the generated answer is valid. The gain that does show up is latency and
cost, and it moves around with the workload (Finding 3): most single-call
medians they saw sit between 0.15 and 0.45 s, while one edge paper’s cache
shrinks the paired difference to under a millisecond. Finding 4: high
confidence does not remove serious errors (wrong tool calls on BFCL at mean
confidence 0.778 in one study; an empathy task near base rate while highly
confident). Finding 5: the deployment pattern that recurs is a cascade, and
it fails when the expensive model shares the cheap model’s errors (in one
rubric study, LLM judges repeat Jev’s wrong answer on 96% of its most
confident mistakes). They date the review as a snapshot of 25 September, not
a verdict on the model class. Later work in this note (Li, OpenRouter,
Hayashi, WebJev) is outside that window.

**Kanta Hayashi, 20 September 2026**,
[Jev Does Not Play Dice](https://kantahayashiai.github.io/posts/jev-does-not-play-dice/).
Four hundred hidden fair die rolls through Choice. Jev picked face 1 every
time, at a mean reported probability of 82.9% (never below 71%). The hit
rate was 76/400, 19.0%, against a true 16.7%. A coin, a spinner, and a
colored die behaved the same way: chance accuracy, 70–90% reported
probability. Noul was closer on the die (19.2% vs 16.7%) and still high on
a 1-in-20 event (mean 15% vs 5%). On synthetic forecast documents, a stated
30% shortage risk came back from Choice as about 5%, and a step from 45%
stated to 55% stated jumped the reported probability from 6.6% to 95.9%.
Hayashi also says this does not match Archer Hume’s MMLU calibration sample,
and that the die is a test of “the answer cannot be known,” which an exam
does not ask. A follow-up on the same inputs: Liquid 62.2% and OpenAI 47.8%
mean reported probability on the die, Gemini Decision 1 at 18.1%. Those
follow-up figures are his, on his page.

Inference. Ghost should not threshold a click on a raw confidence. The
OpenRouter cascade works as a ranker on a labeled intent task. Hayashi’s die
shows the same number is not a probability of being right when the state
does not determine the answer. A control that is missing, occluded, or
duplicated is closer to the die than to Banking77. Li’s held-out threshold
result says a cutoff tuned on the fixtures will look safer than it is.

## Computer use: the loop that repeated

Four projects, opened, converged on the same shape. A chat model plans or
writes text. A decision model only picks an operation and a target from a
table the program already built. Code checks the effect. Screenshots are not
the decision model’s input.

**Browser Use, Jev Ultrafast**,
[browser-use/jev-ultrafast](https://github.com/browser-use/jev-ultrafast)
(25,069 stars, created 16 September 2026, last push 30 November). The
original experiment is now “ultrafast mode” inside Browser Use. Each
observation is an indexed element table. One TypeSafe request returns the
operation (`CLICK`, `TYPE_TEXT`, `SELECT`, scroll, `WAIT`, `DONE`,
`BLOCKED`) and, speculatively, a target head per operation. Only the head
named by the chosen operation can run, and each head lists only elements
that operation can legally touch. A small language model
(`inception/mercury-2.5`, reasoning off, in the demo config) writes text
only for `TYPE_TEXT`. Model output never becomes a selector, a coordinate,
or JavaScript. The executor rechecks freshness and occlusion. Their recorded
Google Flights run, Zürich to London, is 7,073 ms including model calls,
generated city names, stale decisions, and loading, verified afterwards by
an independent check of the form. Six alternating runs of that one task,
three per version, all passed; median time 9.450 s to 7.092 s. A Wikipedia
article opened in 2.798 s and a local hotel filter in 1.896 s. They say this
is three repeats of one task on one profile, not a reliability benchmark.
Shadow DOM, frames, canvas, uploads, and arbitrary keyboard widgets are
outside the MVP. A `DONE` still needs an outside verifier.

**Yappy**, Mitosis Labs, published 19 September 2026,
[Jev in Yappy](https://yappy.biz/jev/). Closed-source macOS agent. The page
is a vendor write-up of one job application on one Ashby form, 18 September,
same answers, “do not submit”: 1 min 54 s and 22 actions against a
competitor’s 13 min 14 s and about 104 actions. Five Jev decisions took
275–690 ms each and $0.003. The mechanism matches Ultrafast: an accessibility
table (role, label, value, position), one operation question plus one target
question per legal operation, validate before acting, a chat model only when
the step is “type.” Handoff to the full agent when there is no readable
window, confidence is under 0.25, three actions change nothing, or a field
has no known value. The page states that no screenshot is sent to Jev. One
run per column. Treat the 7× wall-clock claim as that one run.

**Third Hand**, Shiv Shanmugam,
[shhivv/third-hand](https://github.com/shhivv/third-hand)
(406 stars, last push 15 December 2026). A macOS assistant. ChatGPT
(`gpt-6-sol`, no reasoning, low reasoning only after a failed step) plans a
list of click, type, press, scroll, and wait steps, naming controls by
on-screen label. Jev is called only when a label is ambiguous or does not
match exactly, and only among controls that fit the step. Apple Vision does
local OCR when accessibility is incomplete. Screenshots are not uploaded.
Background tasks are supposed to leave the pointer and the front app alone.
The README calls it early and experimental, says icon-only interfaces and
custom editors may not work, and publishes no accuracy or latency table.
The split (exact match first, decision model on the residual) is the part
that matches Ghost’s timings.

**typesafe-computer-use**, Andrew Levin,
[awlevin/typesafe-computer-use](https://github.com/awlevin/typesafe-computer-use)
(1,331 stars, last push 29 September 2026). OCR the screen, Jev classifies
the next action, click. Their own table, one decision on the same screenshot
and goal: Jev $0.0002 and 0.13–0.38 s of model time, against Claude Opus 5
on the bare screenshot at $0.032 and 5.2 s. End to end with capture and OCR
they put at about 1.5 s vs about 5.5 s. The caveat is in the README: the
frontier model read event dates off the pixels, and the classifier needed
that date parsing rebuilt as deterministic state. This is the jaggedness
page’s date rule, measured as an engineering cost.

**WebJev**, [lexmount/WebJev](https://github.com/lexmount/WebJev)
(8 stars, created and last pushed 29 September 2026). A Qwen3.5-35B-A3B
fine-tune that speaks the Ultrafast question format. On 125 real-website
tasks graded by deterministic verifiers, in the same Ultrafast agent, WebJev
completes 38.5% and Jev 1.13 completes 16.7%. On 8 public single-step
decision benchmarks the two are close (83.7% vs 84.7%). Six tasks where
WebJev won and Jev lost were re-recorded three times each: WebJev 16 of 18,
Jev 0 of 18. The failure descriptions are specific (loops on a search icon,
re-selects the same visa answer, stops at a cookie dialog). This is the
authors’ benchmark of their own model. The surprising part is the gap
between “almost tied on single-step benches” and “more than twice the task
success in the loop.”

Inference. The desktop analogue of Ultrafast is already sketched in Ghost’s
coordinator: a fresh accessibility scan, a closed set of visible enabled
controls, act once, require an observed effect. A decision model belongs in
the residual the exact matcher misses (a paraphrase, a duplicate, an icon),
choosing only among controls the scan just listed, with the operation and
the target in one call so a second round trip does not land inside the
300 ms recognition-to-feedback budget. WebJev says a general Jev is the wrong
weights for that residual even when it looks fine on Banking77-style items.
Levin’s date caveat says every fact a frontier screenshot model “just sees”
has to be computed and handed over as state, or the decision model will not
have it. Third Hand’s exact-match-first policy is the one that keeps the
common case at Ghost’s 0.2 ms.

## Open weights, and the latency they actually have

**Laya**, Nandakishor Mukkunnoth, ConvAI Innovations. The
[project page](https://laya.convaiinnovations.com/) (updated September 2026)
and [NandhaKishorM/laya](https://github.com/NandhaKishorM/laya) (36,369
stars, created 18 September 2026, last push 14 December). A ModernBERT-large
backbone plus a decision head, 421M parameters, Apache-2.0, Choice / Score /
Noul, no text generation. The page’s own headline is 32.8 ms p50 for one
question on a GPU, 72.3 ms for ten questions batched. It also records the
failures: on Banking77 (77 labels) Laya scores 0.425 against a Jev figure of
0.870, because options share a 192–256 token budget; the advice is to stay
under 20 options or go coarse-to-fine. The 0.766 typed-decisions number is
after fine-tuning on that benchmark’s train split; the base model is about
0.35, near random. On a 51-language sweep the English checkpoint scores 0.000
on Khmer at mean confidence 0.952, and mean confidence never drops below
0.885 in any of the 51 languages. Their router is therefore a Unicode-script
check in pure Python (0.09–0.73 ms), not a confidence gate. Li’s paper,
above, is the independent paired eval and is harsher than this page on order
sensitivity and on using Laya as a safety pre-screen.

**Kev**, Jared Palmer,
[jaredpalmer/kev](https://github.com/jaredpalmer/kev)
(10,803 stars, created 17 September 2026, last push 13 December). Qwen
fine-tunes at 0.8B, 4B, 9B, and 27B with a `/v1/systemone` server. The README’s
held-out “Decision Index” on 14 public datasets none of them trained on:
0.8B 23.3, 4B 38.0, 9B 41.0, 27B 52.3, hosted Jev 54.0. An example Kev-4B
call on an Apple M5, three questions about a short ticket, is 495 ms. A
15-minute H100 fine-tune on 1,050 generated support records moves 4B from
67.7% to 73.6% and from automating 34% of decisions at a 5% error budget to
48%. On 5,219 real consumer-finance complaints, one epoch moves held-out
accuracy from 0.804 to 0.904. With 400 records the gain was inside the noise.
Starting from the base model instead of the released checkpoint, on one
user’s 836 support-tool decisions, scored 0.33 on Kev’s own eval set against
0.84 for the released weights. These are the project’s numbers.

**Clef**, Michelle Chen, Alex Reneau, and Cloudflare,
[blog post, 1 October 2026](https://blog.cloudflare.com/clef-decision-models/).
Apache-2.0 weights, Workers AI. Clef is a frozen Qwen3.8-27B plus a
prefill-only scoring head; Clef-flash is the same idea on Qwen3.5-9B. Their
table, which is their bench: Clef-flash median 38.8 ms and p95 122.4 ms,
Clef 209.3 / 238.6, Jev 524.1 / 536.0, Laya 5.8 / 222.5, Kev-9B 51.4 / 187.9.
BANKING77 macro-F1: Clef 94.20, Clef-flash 90.93, Jev 79.74, Kev 9B 84.83,
Laya 14.29. They also show Jev ahead on When2Call (80.97 vs 72.37 / 65.58)
and on agent-trace observability (71.6 vs 68.5 / 69.8). The post says Jev
“only does text classification today.” TypeSafe’s models page, opened the
same day as this note, says Jev 1.14 (14 October) takes images and Box. The
1 October comparison is already behind that release. Laya’s 5.8 ms median on
Cloudflare’s table is not Laya’s own 32.8 ms and not Li’s 31 ms / 200 ms.
Treat every column of that table as one vendor’s run. The only end-to-end
story in the post is a threat-intel classification of a rendered site at
2.2 s, against 4.7 s for gpt-oss-120b, most of which is fetch and render.

Inference. A 9B or 27B decision model is not a workstation-CPU reflex inside
a 300 ms budget. Laya’s encoder size can be, on a GPU, and Li measured 200 ms
on an M4 CPU, which already fills the budget before the accessibility scan.
Kev-0.8B is the size that might fit and, on Palmer’s held-out index, it is
far from Jev. Fine-tuning helps in distribution and needs more than a few
hundred labels. None of these replace the exact matcher. A local model is a
candidate only for a closed, labeled set of operator phrasings, scored on
held-out phrases from that person, with an abstain.

## What was already fast before September 2026

The September wave did not invent closed-answer models. The pieces that
already fit a voice loop are smaller and older.

**Aurelio semantic-router**,
[aurelio-labs/semantic-router](https://github.com/aurelio-labs/semantic-router)
(4,078 stars, last push 8 December 2026). An indexed router embeds example
utterances and matches the query. Their
[benchmark page](https://docs.aurelio.ai/docs/semantic-router/v1/user-guide/concepts/benchmarks),
timed 15 October 2026 on a quiet 32-core Linux machine, CLINC150 subset
(15 intents, 600 held-out queries): FastEmbed `bge-small-en-v1.5` p50 and
p95 of 3 ms, 978 queries/s, top-1 97.3%, out-of-scope rejection 82.0% against
88.7% for OpenAI embeddings. A `DecisionRouter` that asks Jev is 257 ms p50.
A chain that answers from the local index and calls Jev only on the rest has
a 3 ms p50 and 95.8% end-to-end on that set. GLiNER2.5-Decide, a DeBERTa
classifier with caller-supplied labels, was 211 ms p50 on an M4 Max for the
same 15 routes and 50 ms for two short routes. Latency grows with the number
and length of the labels.

**Pipecat Smart Turn v3**, Marcus, Daily, 11 September 2025,
[announcement](https://www.daily.co/blog/announcing-smart-turn-v3-with-cpu-inference-in-just-12ms/),
[pipecat-ai/smart-turn](https://github.com/pipecat-ai/smart-turn)
(1,720 stars, last push 9 November 2026). An 8M-parameter classifier: the
Whisper Tiny encoder plus a linear head, int8 ONNX, about 8 MB. It runs on
the audio of the current turn after Silero VAD sees a pause, and it decides
whether the turn is finished. CPU times in the post, including about 3 ms of
preprocessing: 12.6 ms on an AWS `c7a.2xlarge`, 15.2 ms on `c8g.2xlarge`,
59.8 ms on a `c8g.medium`. English accuracy on their open test set is 94.31%
(2,846 samples; false positives 2.64%, false negatives 3.06%). Vietnamese is
81.27%. They had not yet published the cross-model accuracy benchmark they
said they were building with Krisp and Ultravox. LiveKit’s later turn
detector (v1, 17 June 2026,
[their post](https://livekit.com/blog/solving-end-of-turn-detection)) is a
hosted audio-plus-semantic model; the local `v1-mini` is the CPU cut. At a
300 ms latency budget they report a 9.9% false-cutoff rate for v1 against
12.9% for Deepgram Flux. Pype AI, 11 September 2025,
[Chasing Latency](https://pypeai.com/blog/Livekit), replaced LiveKit’s text
turn detector (~150–215 ms on their machine) with a SmolLM2-135M ONNX model
at 25–30 ms and still saw 400–500 ms end-of-utterance delay, because STT
finalization, not the classifier, was the variable part.

**Talon, Cursorless, Rango.** People have been driving desktops by voice
without this model class.
[talonhub/community](https://github.com/talonhub/community) (889 stars, last
push 14 December 2026) is a command set for Talon, originally knausj’s. It
recommends Cursorless for programming and text editing, Rango for the
browser, and gaze-ocr where someone has an eye tracker. Speech recognition
is Talon’s Conformer (or Dragon), and the commands are a grammar.
[david-tejada/rango](https://github.com/david-tejada/rango) (223 stars, last
push 14 December 2026) draws letter hints beside elements and uses the
spoken letters to click, hover, copy, or show a link. It scrolls and handles
tabs the same way.
[cursorless-dev/cursorless](https://github.com/cursorless-dev/cursorless)
(1,347 stars, last push 16 November 2026) is the editor layer that community
points at. No decision-model call sits on these paths. The grammar and the
hint are the decision.

**Set-of-mark and OmniParser** are the vision side of the same idea.
[microsoft/OmniParser](https://github.com/microsoft/OmniParser) (25,684
stars, last push 25 November 2026) parses a screen into controls so a later
model can refer to them, instead of pointing at raw pixels. Ghost’s numbered
menu is the accessible-tree version of a mark set. Yappy and Ultrafast never
ask the decision model to invent the marks.

Inference. For a continuous command mode after login, the 12 ms audio turn
detector is the decision engine that fits the machine and the budget. It
answers one question: has this utterance ended? It does not pick a control.
Rango’s letter hints are the working pattern for “the tree has no usable
name”: paint a short spoken label, then match it exactly. A model that
chooses among those labels is a fallback for when two hints are plausible,
not the way the click is normally made. Semantic-router’s 3 ms chain is the
right shape for “is this a desktop command, a dictation, or talk?” before
any hosted call.

## Ten uses, ranked for a voice-only GNOME desktop

Ranked by how much they could change that day, given the evidence above.
The first three are design changes. The last three are restraints.

1. **One call, operation plus legal targets only, a writer only for text.**
   Ultrafast and Yappy. The accessibility scan Ghost already does is the
   element table. Asking “which of these” over that table, in the same
   request as “click, type, read, or stop,” is the use that replaces a
   paraphrase miss without putting a screenshot model on the path. Evidence
   is one verified flight task and one vendor form run, plus WebJev’s 125
   tasks inside that loop. It is not a 24-hour reliability number.

2. **Exact match first, model only on the residual.** Third Hand’s policy,
   and Ghost’s 0.189 ms median. Hosted Jev at 175 ms median (OpenRouter) or
   83–325 ms (Li) spends the entire 300 ms recognition-to-feedback goal on
   the common case, where a string compare already works. The model is for
   the paraphrase, the duplicate, and the icon.

3. **Specialize the decider, or don’t expect task success from a general
   one.** WebJev ties Jev on single-step benches and more than doubles task
   completion in the same loop, on the authors’ 125 sites. A desktop model
   would have to be judged on GNOME tasks with an effect check, not on
   Banking77.

4. **Audio turn detection at about 12 ms, beside VAD, not instead of the
   transcript.** Smart Turn v3. Continuous command mode needs to know the
   person has finished without a long fixed silence. Pype’s write-up is the
   limit: if final transcripts arrive hundreds of milliseconds late, a
   faster classifier does not move the turn.

5. **Paint a spoken hint, then match it.** Rango’s letters, Ghost’s numbers,
   OmniParser’s boxes as names rather than as click points. This is how
   voice desktop control already works when the accessible name is missing.
   A decision model can break a tie between two hints. It should not be the
   thing that invents a coordinate.

6. **A presence question beside every box, then overlap with one accessible
   node.** TypeSafe’s Box page, and Ghost’s design note. Box always returns
   a rectangle, the API is marked not production-ready, and a small target
   in a full monitor image is a known miss. The creative use is the second
   question and the overlap test. A bare box is not a use.

7. **A local embedding route at a few milliseconds, and a hosted decision
   model only on what the route refuses.** Aurelio’s measured chain: 3 ms
   p50, Jev only for the rest, 95.8% end to end on their 15-intent slice.
   For Ghost the routes are closed and boring: stop, click, type, read,
   window, or “this is conversation.” Stop has to stay on the local side of
   that split, which ADR 0082 already requires.

8. **Send the control table, not the screen.** Ultrafast, Yappy, and
   TypeSafe’s own “filter irrelevant state” rule. A full monitor of text is
   a distractor, and it is also the privacy problem. Levin’s project shows
   the cost of the other choice: dates and focus become code you must write,
   because the classifier will not recover them from a paragraph of OCR.

9. **Hand off when confidence is flat or the effect did not happen. Do not
   retry.** Yappy’s three no-effect actions and 0.25 cutoff are a product
   rule, not a calibrated probability. Li shows a 5% miss target fit in
   sample can be 17% held out. Hayashi shows an 83% figure on a question
   the state does not answer. Ghost’s rule (an uncertain activation is never
   retried, a duplicate invalidates the ticket) is the stricter and better
   evidenced version. The decision model’s job on a miss is to offer the
   two or three candidates by the numbers already on screen.

10. **Fine-tune a small local model on this operator’s phrases, and keep
    zero-shot tiny models off the click path.** Palmer’s 0.8B index is 23
    against Jev’s 54. Laya’s own page says the base model is near random
    until it is fine-tuned, and that 77-way choice collapses. A fine-tune
    that moves finance complaints from 0.80 to 0.90 is real and in
    distribution. It is worth doing only with held-out utterances from the
    person, an abstain, and a latency measurement on this CPU. Until those
    exist, the exact matcher is the engine.

## Five projects worth following

1. **TypeSafe’s docs, especially jaggedness, Box, and the fan-out pattern
   Ultrafast cites.** The interface is what Cloudflare, Palmer, Laya’s
   later API, and Browser Use all implemented. The failure page is the part
   that will stay true if the weights change. Their X account was not
   readable from here.

2. **Browser Use’s ultrafast loop**
   ([jev-ultrafast](https://github.com/browser-use/jev-ultrafast), now a
   mode of Browser Use). It is the only opened project that publishes a
   trace, a verifier, and an explicit non-claim about general reliability.
   Watch whether `mode='ultrafast'` grows an effect check that survives
   more than one site.

3. **Pipecat Smart Turn**
   ([smart-turn](https://github.com/pipecat-ai/smart-turn), weights and test
   audio open). It is the decision engine whose size and latency match a
   GNOME workstation, and whose question (end of turn) Ghost’s command mode
   actually has. LiveKit’s v1 write-up is the comparison point for false
   cutoffs.

4. **Talon’s community set, Rango, and Cursorless.** Still pushed in
   November and December 2026. They are the existence proof that a voice
   desktop is a grammar plus hints plus accessibility, maintained by the
   people who use it every day. A decision-model experiment that cannot
   beat letter hints on a browser, or exact names on a labeled button, is
   not earning its latency.

5. **The two audits and the die.** Li’s
   [sys1-eval](https://arxiv.org/abs/2610.02267), Tang and Zheng’s
   [checklist](https://arxiv.org/abs/2609.32160), and Hayashi’s
   [calibration post](https://kantahayashiai.github.io/posts/jev-does-not-play-dice/).
   [awesome-decision-models](https://github.com/AnotiaWang/awesome-decision-models)
   is the index of everything else, including a lot of hosted APIs this note
   did not open. New model names are arriving faster than paired evals.
   These three are the habit of checking the claim against a case the model
   cannot bluff.

## Where the idea fails

Decision engines are a good serving interface for a closed question. They
are a poor substitute for a rule that already decides, and a poor substitute
for a large model when the question is not closed.

**Accuracy is not the new thing.** Tang and Zheng’s first-week audit found
no independent accuracy gain for the typed readout over label probabilities.
OpenRouter found Jev 3.3 points behind Opus on 77-way intent, at 13× lower
median latency. Li found both systems at chance on zero-shot routing. The
product is speed, a parse that cannot fail, and a score you can rank. It is
not a smarter judge.

**The score is not a probability you can ship.** Hayashi’s die, Li’s
in-sample thresholds, Laya’s 0.95 confidence on a script it cannot read, and
OpenRouter’s explicit “not calibrated” note are the same warning. TypeSafe’s
jaggedness page tells you to reorder options because the first one can win.
A click policy of the form “if confidence > 0.8, click” is not supported by
these measurements.

**Large label sets and similar labels are where they break.** Laya’s own
Banking77 number, Li’s 50-neighbor tool list, Aurelio’s GLiNER timing growing
with the number of routes. A GNOME window can expose far more than 20
controls, many of them named “button.” Offering the whole tree as one Choice
is the failure case the successful loops avoid by filtering to legal targets
first.

**Gates save less than the demo.** Li’s pre-screen saved 4.3% of cost once
its own tokens were counted, and at a tighter threshold cost more. RAG
skip-gates were unsafe because both models recognized under 40% of “no
answer in this context.” The latency win (a third of requests done in 0.3 s)
is real. A cost story that ignores the decision call is not.

**People who run computers by voice did not move to this.** Talon’s grammar,
Rango’s letters, and Cursorless are still the maintained path, with commits
in the last month. They fail in a way the person can see: the hint is
missing, or the command is not in the grammar. A confident wrong click fails
in a way a person who cannot use a mouse cannot undo. ADR 0082’s “never
replay an uncertain write” is the constraint a decision engine has to sit
inside.

**Small local models are not the hosted model.** Kev-0.8B’s held-out index,
Laya’s near-random base checkpoint, and a 495 ms Kev-4B example on an M5.
“Run it on the workstation so it is fast” is false for the accurate sizes
and under-measured for the small ones. Cloudflare’s 39 ms Clef-flash figure
is a hosted 9B on their GPUs, on their bench.

**Some questions are the wrong shape.** Counting, dates, “which face of a
fair die,” and “is this retrieval relevant enough to skip the model” are all
documented misses. Generation through chained choices is a miss the vendor
states outright. A desktop command that needs a sentence typed, a date
compared, or a count of selected files has to keep that part in code or in
a generative model.

**Cascades fail when the errors match.** Tang and Zheng’s rubric result: the
expensive judge repeats the cheap judge’s confident mistakes. Escalating
“Jev was unsure” helps only if the next model is right on those items.
Ghost’s next model, if it sees the same filtered control list, might. If it
sees a screenshot and guesses a coordinate, it is a different and riskier
system, which is the one Levin had to bolt date parsing back onto.

Inference, overall. Keep the exact name, the number, and the letter hint as
the action. Use a decision engine where those three disagree or come up
empty, on a list the scan just built, with an effect check that can cancel
the click, and with a latency measurement on this machine before it is
allowed onto the common path. The September 2026 wave made that call cheap
and typed. It did not make it safe to skip the check.
