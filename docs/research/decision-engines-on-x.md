# Decision engines on X

15 December 2026 · Field notes for [Ghost’s voice-only GNOME session](../adr/0082-local-desktop-access-by-voice.md)

**The best place to try Jev first is while the operator is still talking.** Caretta reports useful information on screen before a question ends. FlowPilot shows how to turn controls into a finite choice. An OCR practitioner reports that two extra questions saved zoom retries. Together they suggest an experiment on “move the second draft to … no, the other window.”

Start reading accessible controls as soon as “move” becomes stable. While the destination is still missing, prepare both plausible windows, ask which row owns the selection and check whether the visible title agrees with the accessible name. A correction should discard the old destination without throwing away the source. Only after the utterance settles should the single action owner recheck both identities, send real input and verify where the draft landed. If either identity is missing, ask for that one detail. This sequence is my proposal. No source here tested the combination.

Compare against exact matching alone and against starting the same work after speech ends. On disposable fixtures record p50 and p95 from last syllable to verified effect, wrong inputs, early cuts, stale proposals discarded, words repeated and tasks finished without help. Include disappearing dialogs, reordered rows, a paused app name, an interrupted drag and a literal command inside dictation. A faster preview earns no credit for a wrong click. The [earlier measurements](decision-engines.md) put exact selection over 200 controls at 0.275 ms p95 and changed-card OCR at 106.85 ms p95 in a separate pilot. There is more time to save in preparing evidence than in replacing exact matching.

## Reading the evidence

I used X API v2 archive and recent search, conversation and author searches, and post lookups including quoted posts and X article text. Archive access worked. The cited posts span September–December 2026. This is a selected sample of first pages. Some exact author searches returned zero even when a lookup found a post. Empty results say little about adoption, especially for Talon and Cursorless. I followed promising links to public code, papers, benchmarks and demos with ordinary GETs. Search and follow-up coverage remained partial when the monthly spend cap stopped collection.

Each X citation gives the API author, UTC date, likes and reposts at retrieval. Replies have their own counts. Figures are the authors’ reports. I inspected linked material without running software, replaying embedded X videos or verifying transactions. An attached clip indicates what the post offers. A paper shared by a feed is attributed to its researchers where known. The last paragraph of each entry is my inference for Ghost. See also the [earlier survey outside X](decision-engines-in-the-wild.md).

## While the operator is speaking

### 1. Prepare a card mid-question

[@omarelamin_](https://x.com/omarelamin_/status/2127862604148228515) · 2026-12-01 · 4 likes · 0 reposts<br>
[@omarelamin_](https://x.com/omarelamin_/status/2127862592345423893) · 2026-12-01 · 40 likes · 8 reposts<br>
[@omarelamin_](https://x.com/omarelamin_/status/2127862614722232350) · 2026-12-01 · 4 likes · 0 reposts

Caretta runs Jev on evolving transcripts. Its team reports question detection fell from 700 to 72 ms and the first useful card appeared 0.6 s before speech ended. Large requests took ~290 ms.

**Evidence** — Product timings and attached clips. The [site](https://caretta.so) describes live assistance. No distribution or independent timing.

**Ghost inference** — On “move this window to…” prepare the workspace list. Discard it on a correction or workspace change. Measure time from final syllable to a usable choice.

### 2. Generate text only when the checklist changes

[@omarelamin_](https://x.com/omarelamin_/status/2127862609428758879) · 2026-12-01 · 3 likes · 0 reposts<br>
[@omarelamin_](https://x.com/omarelamin_/status/2127862611341365619) · 2026-12-01 · 4 likes · 0 reposts<br>
[@omarelamin_](https://x.com/omarelamin_/status/2127862602155892884) · 2026-12-01 · 4 likes · 0 reposts

Caretta checks each checklist item in 200 ms and invokes GPT on about one update in six. Nine parallel yes/no decisions select tool groups in 0.29 s. Separate checks ask whether a suggestion is supported, new and responsive.

**Evidence** — Team reports correct updates rose from 44% to 68% and live hallucinations fell from 16% to 3%. Different measures, no ablation.

**Ghost inference** — Keep an unresolved slot list across turns. Generate a spoken prompt only when a slot changes or the operator needs help.

### 3. Ask who was addressed

[@WalidBou07](https://x.com/WalidBou07/status/2132636600739778992) · 2026-12-15 · 9232 likes · 778 reposts

Freefall feeds partial speech and timestamped, change-triggered screens to separate models. A decision backend handles address, completeness, risk and stale plans. A planner emits commands.

**Evidence** — [macOS project](https://github.com/walidboulanouar/freefall) and [Jev adapter](https://raw.githubusercontent.com/walidboulanouar/freefall/main/src/freefall/decide/jev.py). Jev is optional. The post claims early action. The README says it starts when the request is complete. No timing trace.

**Ghost inference** — Let a partial utterance start observation. Keep side conversation and words being dictated out of the command queue. Recheck the final verb before sending input.

### 4. Use the previous question to hear a short answer

[@livekit](https://x.com/livekit/status/2125280281183883744) · 2026-11-24 · 80 likes · 8 reposts<br>
[@livekit](https://x.com/livekit/status/2125280363325084016) · 2026-11-24 · 2 likes · 0 reposts<br>
[@livekit](https://x.com/livekit/status/2125280598042558603) · 2026-11-24 · 0 likes · 0 reposts

LiveKit v1.1 adds the agent’s last text to user audio. A one-word answer can complete one exchange and leave another unfinished.

**Evidence** — [Results](https://livekit.com/blog/turn-detector-v1-1) and [benchmark](https://github.com/livekit/eot-bench). At 5% cutoffs on 1,088 short English turns, delay fell from 1,427 to 1,096 ms. The CPU mini took 1,237 ms.

**Ghost inference** — Compare “two” after a numbered menu with “two” inside an address. Give the detector only prompts actually delivered. Measure early cuts alongside delay.

### 5. Finish one sentence inside a longer turn

[@SteelmanLabs](https://x.com/SteelmanLabs/status/2132855278462984613) · 2026-12-15 · 139 likes · 10 reposts<br>
[@SteelmanLabs](https://x.com/SteelmanLabs/status/2132855280736096502) · 2026-12-15 · 9 likes · 0 reposts

OpenSkydive combines Parakeet, a planner and Dexter. Its endpoint code recognizes punctuation, unfinished endings and corrections such as “no wait”.

**Evidence** — [Source](https://raw.githubusercontent.com/Steelman-Labs/open-skydive/main/src/open_skydive/voice/endpoint.py) and [demo project](https://github.com/Steelman-Labs/open-skydive). English and Russian rules. The authors needed 640 ms of lookahead in one Russian backend to retain a paused app name. Default listening uses a key.

**Ghost inference** — Start reversible preparation at a sentence boundary. Test “open… Files” and “open Files. No, Firefox” separately. Supply a spoken way to start and stop.

### 6. Classify the audio itself

[@cdexsta](https://x.com/cdexsta/status/2131619336305668596) · 2026-12-12 · 3 likes · 1 repost

Qwen-Audio-Jev takes audio, a question and choices. Tiny supports a causal decision every 160 ms. This is a separate project from TypeSafe Jev.

**Evidence** — @cdexsta relays the [paper](https://arxiv.org/abs/2610.21614) and [code](https://github.com/QwenAudio/Qwen-Audio-Jev). Update interval differs from full-clip compute time.

**Ghost inference** — While Ghost speaks, test a local interruption detector on overlapping audio. Duck playback on suspicion and wait for words before changing the desktop.

### 7. Personal sounds for continuous control

[@samwhoo](https://x.com/samwhoo/status/2132058266205102139) · 2026-12-13 · 39 likes · 0 reposts<br>
[@samwhoo](https://x.com/samwhoo/status/2132058268704891356) · 2026-12-13 · 5 likes · 0 reposts<br>
[@samwhoo](https://x.com/samwhoo/status/2132058271322177787) · 2026-12-13 · 1 like · 0 reposts

A developer who cannot use a mouse trained five sounds. Hiss and shh scroll in opposite directions, tut moves focus to gaze, pop clicks and a snap repeats.

**Evidence** — First-person use with [Talon](https://talonvoice.com) and [parrot.py](https://github.com/chaosparrot/parrot.py). Eye tracker and finger snap make the full setup ineligible for a voice-only trial.

**Ghost inference** — Try optional voiced scroll controls with silence to stop, a time limit and spoken alternatives. Never require gaze or a snap. Measure false starts during ordinary dictation.

### 8. Name a structure once

[@christidis](https://x.com/christidis/status/2132682666738872492) · 2026-12-15 · 0 likes · 0 reposts

A developer credits Cursorless with keeping them working after surgery and describes the learning curve. The editor decorates tokens so speech can address structure.

**Evidence** — First-person report and [implementation](https://github.com/cursorless-dev/cursorless) linked through the [project](https://www.cursorless.org/). No comparative speed measurements.

**Ghost inference** — Offer temporary pronounceable labels only where ordinary descriptions collide. Keep the selected object available for “its parent” and “the next one”.

### 9. Give exact transformations a grammar

[@scottkeckwarren](https://x.com/scottkeckwarren/status/2124217302170173872) · 2026-11-21 · 1 like · 0 reposts<br>
[@scottkeckwarren](https://x.com/scottkeckwarren/status/2126028979253469217) · 2026-11-26 · 2 likes · 0 reposts

Scott Keck-Warren shows Zach Watkins using Talon to turn the same words into $dataModel or data_model and describes a ClickUp shortcut sequence with fuzzy matching.

**Evidence** — Attached demo clips. The ClickUp command is described as work in progress.

**Ghost inference** — Keep spelling and case transforms deterministic. Use fuzzy matching to preview a task name, then check the focused editor before typing.

## What to put between a screenshot and a click

### 10. Let Jev select a control ID

[@Rohit_115](https://x.com/Rohit_115/status/2130939224782471311) · 2026-12-10 · 3 likes · 0 reposts<br>
[@Rohit_115](https://x.com/Rohit_115/status/2132725183157035441) · 2026-12-15 · 0 likes · 0 reposts

FlowPilot combines Windows UI Automation and OCR into a numbered menu. Jev picks one ID from it.

**Evidence** — [Repository](https://github.com/rohitrppatil9188/FlowPilot) and demo post. No error rate for duplicate labels or stale menus.

**Ghost inference** — Fuse AT-SPI and OCR by window and bounds. Offer “neither”. Resolve the ID against the live window immediately before real input.

### 11. Discover verbs in the running app

[@mhadifilms](https://x.com/mhadifilms/status/2131896921455468849) · 2026-12-12 · 18 likes · 0 reposts<br>
[@mhadifilms](https://x.com/mhadifilms/status/2131897020252324025) · 2026-12-12 · 0 likes · 0 reposts

Onebar accepts vague operations across apps. Its examples include finding the menu command behind a shortcut and browsing available actions in the current window.

**Evidence** — [Source and examples](https://github.com/mhadifilms/onebar). The post calls it Jev + Cua. The README documents accessible menus and optional ranking. No evidence of universal coverage.

**Ghost inference** — Answer “what can I do here?” using enabled actions. Attach a repeatable spoken alias to a menu path and verify it still exists on reuse.

### 12. Make stale targets observable

[@EthanLinAI](https://x.com/EthanLinAI/status/2122992590048088202) · 2026-11-18 · 5 likes · 0 reposts

Agent-desktop maps dense applications with `snapshot --skeleton`, then expands one subtree with `--root`. Stale or ambiguous references require a fresh observation.

**Evidence** — [CLI](https://github.com/vercel-labs/agent-desktop) documents Linux AT-SPI, explicit errors and the separate `--headed` option for physical input. The post is a walkthrough by a third party.

**Ghost inference** — After a dialog appears, retire the old menu. If the same label has two new owners, ask which window before moving the pointer.

### 13. Give a small executor peripheral and central vision

[@SteelmanLabs](https://x.com/SteelmanLabs/status/2131104415264457023) · 2026-12-10 · 60 likes · 1 repost<br>
[@SteelmanLabs](https://x.com/SteelmanLabs/status/2131104413146087512) · 2026-12-10 · 48 likes · 0 reposts<br>
[@SteelmanLabs](https://x.com/SteelmanLabs/status/2131104411103502607) · 2026-12-10 · 78 likes · 1 repost<br>
[@SteelmanLabs](https://x.com/SteelmanLabs/status/2131104407936815426) · 2026-12-10 · 3654 likes · 302 reposts

Dexter-1 0.8B combines a reduced screen, a magnified cursor crop and two seconds of mouse history. It predicts mouse actions and completion. A larger planner handles recovery.

**Evidence** — [Architecture](https://steelmanlabs.com/blog/dexter-1-08b), [weights](https://huggingface.co/SteelmanLabs/Dexter-1-0.8B), [code](https://github.com/Steelman-Labs/dexter). Team reports 98.9% on ComponentBench at 9.1 s per task. It flags unreliable stopping and prompt sensitivity. [MLX round trips](https://github.com/Steelman-Labs/open-skydive) of 700+ ms break gestures.

**Ghost inference** — For a slider, keep the track visible while magnifying the thumb. Bound the gesture, guarantee release on cancellation and read back the value independently.

### 14. Budget a tap separately from the plan

[@iamhenryyuan](https://x.com/iamhenryyuan/status/2131264527887147009) · 2026-12-11 · 20 likes · 1 repost<br>
[@iamhenryyuan](https://x.com/iamhenryyuan/status/2128102788848644197) · 2026-12-02 · 0 likes · 0 reposts<br>
[@iamhenryyuan](https://x.com/iamhenryyuan/status/2131041843051655523) · 2026-12-10 · 472 likes · 43 reposts

Manina pairs an LLM planner with a small vision executor and describes handing uncertain actions back. Short output helps keep the tap decision small.

**Evidence** — Author reports ~80 ms on an unspecified good GPU excluding network. [CLI](https://manina.ai/cli) and [source](https://github.com/Manina-AI/manina) document real phones. No measured handoff accuracy.

**Ghost inference** — Time capture, transport, prediction, injection and visible effect separately. If the scene changes during a handoff, invalidate the action.

### 15. Learn which OCR doubts deserve another look

[@thienepachon](https://x.com/thienepachon/status/2128239459464327569) · 2026-12-02 · 11 likes · 0 reposts<br>
[@dbreunig](https://x.com/dbreunig/status/2127796615297613967) · 2026-12-01 · 492 likes · 30 reposts<br>
[@dbreunig](https://x.com/dbreunig/status/2132348222396154207) · 2026-12-14 · 2 likes · 0 reposts

A Jev 1.14 OCR user reports L1 selection kept two of seven auxiliary questions per numeric span and none for names. SideQuestions fits a weighted combination on the same input.

**Evidence** — Small held-out audit, size unstated. Reported accuracy 64.1% → 90.6%, false alerts down 74%, zoom retries down 19%, zero observed false accepts. [Method](https://www.cmpnd.ai/blog/optimizing-decision-models-side-questions.html) and [optimizer](https://github.com/cmpnd-ai/dspy-side-questions) are public. The OCR set is not.

**Ghost inference** — Test “does the decimal belong here?” and “is this the selected row?” on amounts. Request a fresh crop only on disagreement. Split evaluation by app.

### 16. Check the binding between facts

[@SciFi](https://x.com/SciFi/status/2130812869306368365) · 2026-12-09 · 0 likes · 0 reposts

Ma, Meng and Bhardwaj vary visual relationships while holding other conditions fixed. An apparent repair can leave another prerequisite unmet.

**Evidence** — @SciFi links the [paper](https://arxiv.org/abs/2612.10068) and its [benchmark](https://github.com/StartLuxLabs/DecisionPivot) covers 576 held-out pairs. Jev 1.14 approved after a sufficient repair in 7 of 12 selected groups. In 5 of those 7 it also approved an insufficient repair.

**Ghost inference** — Make paired fixtures with identical labels and a changed owner, selection or modal. Enforce the conjunction of verified identities in code.

### 17. Measure how someone gets unstuck

[@SciFi](https://x.com/SciFi/status/2130538558788165810) · 2026-12-09 · 0 likes · 0 reposts

Kodandaram and colleagues collect real commands through OLLA and inspect steps left unfinished by computer-use agents.

**Evidence** — @SciFi links a [three-week study](https://arxiv.org/abs/2612.07780) with eight blind screen-reader users, 1,258 commands and 12 apps. Best of five agents completed 52.5%. Partial attempts by that agent averaged 68.3% of steps.

**Ghost inference** — After a partial action, say what changed and what remains. Count a recovery only when the operator finishes by voice. Screen-reader use and voice-only access are distinct populations.

## Inside the loop

### 18. Ask whether the user requested this exact call

[@mathfax](https://x.com/mathfax/status/2132684076725207475) · 2026-12-15 · 15 likes · 0 reposts<br>
[@mathfax](https://x.com/mathfax/status/2132684080814731322) · 2026-12-15 · 0 likes · 0 reposts<br>
[@typesafeai](https://x.com/typesafeai/status/2132685391199158734) · 2026-12-15 · 39 likes · 3 reposts

A LangChain middleware check compares the proposed operation with the customer’s request. Omitting the account sent a wrong-ID cancellation to review at 1.00. Including it produced refusal at 0.87.

**Evidence** — [Cookbook](https://docs.typesafe.ai/cookbooks/langchain_safety_gate), [code](https://github.com/typesafe-ai/typesafe-public-examples/blob/pub-20261213-6fca9e/integrations/langchain/safety_gate/langchain_safety_gate.py) and [cases](https://github.com/typesafe-ai/typesafe-public-examples/blob/pub-20261213-6fca9e/integrations/langchain/safety_gate/requests.json). TypeSafe reports ~0.1 s. The two scores concern different outcomes.

**Ghost inference** — Bind the spoken request to a specific account, document and recipient. A missing identity blocks the action even when a classifier sounds sure.

### 19. Prefetch skill descriptions

[@dosco](https://x.com/dosco/status/2132894175414870175) · 2026-12-15 · 0 likes · 0 reposts<br>
[@nonameblitz](https://x.com/nonameblitz/status/2131742952766542009) · 2026-12-12 · 1 like · 0 reposts

Ax uses Jev to prefetch memories, tool namespaces and skills. A separate builder fine-tuned Laya for skill choice over six runs.

**Evidence** — Ax use is claim only. The Laya post reports >98% before human testing, with no denominator or split. [Laya](https://github.com/NandhaKishorM/laya) is available.

**Ghost inference** — While the operator names an app, fetch candidate skills and their prerequisites. Keep the full list reachable when routing misses.

### 20. Read a short header first

[@nonameblitz](https://x.com/nonameblitz/status/2132575371878887727) · 2026-12-14 · 0 likes · 0 reposts<br>
[@nonameblitz](https://x.com/nonameblitz/status/2132555873444569389) · 2026-12-14 · 0 likes · 0 reposts

Subagents deposit full output in a shared store. An asynchronous scorer orders it so the parent can retrieve selected bodies.

**Evidence** — Author reports ~35 ms per item on a 2060. Checkpoint ambiguous, no traces.

**Ghost inference** — Rank changed regions by small local summaries. Fetch full crops on demand. Never filter out focus changes or modal events.

### 21. Ask eight questions over one state

[@sgl_project](https://x.com/sgl_project/status/2132886471925522472) · 2026-12-15 · 18 likes · 4 reposts<br>
[@sgl_project](https://x.com/sgl_project/status/2132886474765095125) · 2026-12-15 · 1 like · 0 reposts

SGLang packs questions sharing a prefix for NVIDIA Nemotron 3.5 Decision. The prefill produces scores without generated tokens.

**Evidence** — [Cookbook](https://docs.sglang.io/cookbook/autoregressive/NVIDIA/Nemotron3.5-Decision). BF16, 4K shared context, eight four-choice questions, one H100, concurrency one. Team reports 3.01 → 19.40 questions/s. This is throughput.

**Ghost inference** — Group independent checks on one immutable observation. Compare wall time against one compact question and discard the whole group if focus changes.

### 22. Grade only evidence that code can locate

[@JudgmentLabs](https://x.com/JudgmentLabs/status/2125314313971970245) · 2026-11-24 · 324 likes · 26 reposts<br>
[@typesafeai](https://x.com/typesafeai/status/2125362000893280730) · 2026-11-24 · 162 likes · 12 reposts

Judgment Labs extracts relevant events before Jev evaluates a run. TypeSafe suggests indexing the verdicts for later search.

**Evidence** — The X article reports 256 SWE-chat traces and six retained rubrics. Median input fell from ~117K to under 500 tokens. Agreement with Opus labels was 82.5% versus 79.8% for full-context Luna at ~600× lower model cost. Rubrics with missing evidence were dropped.

**Ghost inference** — On disposable trials, index repairs by event sequence such as “menu delivered, focus moved, command repeated”. Check adjacent events before assigning blame.

### 23. Keep a checklist across rooms

[@elise_ai](https://x.com/elise_ai/status/2127813126535958698) · 2026-12-01 · 85 likes · 6 reposts<br>
[@typesafeai](https://x.com/typesafeai/status/2127989771251425465) · 2026-12-02 · 57 likes · 2 reposts

EliseAI transcribes apartment tours and uses Jev for scoring. TypeSafe gives examples such as whether a parking concern got answered.

**Evidence** — Launch clip and vendor description. No accuracy under crosstalk.

**Ghost inference** — Track which parts of a multi-app request remain open. After an interruption resume at the first unsatisfied step, with a live check of already completed work.

### 24. Train a smaller local specialist

[@forever7943](https://x.com/forever7943/status/2130615817645720047) · 2026-12-09 · 1 like · 0 reposts<br>
[@forever7943](https://x.com/forever7943/status/2130518850676654354) · 2026-12-09 · 2 likes · 0 reposts

A builder used Kev-4B as a teacher for CPU domain classifiers, including a fastText filter.

**Evidence** — Reports 431 items per minute for one classifier and thousands of domains per second for the filter. No quality figures. [Kev](https://github.com/jaredpalmer/kev) is public.

**Ghost inference** — Label synthetic app-specific phrases offline. Test a tiny local command-versus-dictation filter on unseen phrasing, especially literal commands inside prose.

### 25. Test whether a prior helps

[@nishzsche](https://x.com/nishzsche/status/2124862662735802735) · 2026-11-23 · 0 likes · 0 reposts<br>
[@nishzsche](https://x.com/nishzsche/status/2124862504522441183) · 2026-11-23 · 0 likes · 0 reposts<br>
[@nishzsche](https://x.com/nishzsche/status/2124862946476216765) · 2026-11-23 · 0 likes · 0 reposts

Adding the default rate to credit cases cut Kev-4B’s reported error from 27 to 3 points but raised Kev-0.8B’s from 9 to 27. Laya showed no clear gain.

**Evidence** — [Write-up](https://nishzsche.github.io/2026/11/23/can-ai-know-when-its-wrong/), [methods](https://github.com/nishzsche/can-ai-know-when-its-wrong/blob/main/writeup/deep_dive.md) and [predictions](https://github.com/nishzsche/can-ai-know-when-its-wrong) for 2,000 test customers. The supplied rate came from the test set itself.

**Ghost inference** — Test whether “usually chooses the left pane” helps per model. Reverse the usual layout and measure confidently wrong choices before enabling personalization.

### 26. Escalate the uncertain slice

[@PotoRuthege](https://x.com/PotoRuthege/status/2131730188732092897) · 2026-12-12 · 0 likes · 0 reposts<br>
[@omarelamin_](https://x.com/omarelamin_/status/2127862599333380448) · 2026-12-01 · 4 likes · 0 reposts

A local gate used multilingual Laya when saihai failed to load. Its one miss scored urgency one level high with confidence 0.15. Caretta separately escalates 12% of fact checks.

**Evidence** — [Six warm CPU tests](https://ai-living-lab.pages.dev/articles/gatekeeper-decision-models-clef2-vs-laya-saihai-20261212), 5/6 correct at 49–80 ms. Clef 2 escalation is proposed. Caretta reports equal accuracy at $0.10 versus $2.40 per thousand facts.

**Ghost inference** — Use low confidence to request better evidence. If the missing fact is the operator’s intent, ask them instead of paying for a larger guess.

### 27. Calibrate each direction separately

[@SciFi](https://x.com/SciFi/status/2130402296483762453) · 2026-12-08 · 0 likes · 0 reposts

Karakadioglu and Ozcan route about a fifth of moderation prompts from Jev to Qwen3Guard strict.

**Evidence** — @SciFi links the [paper](https://arxiv.org/abs/2612.07408). Prompt cascade gained 1.8 F1 points over strict. The response cascade did not reproduce the gain.

**Ghost inference** — Fit separate tests for incoming intent and outgoing action verification. A threshold learned on commands has no demonstrated validity on screen results.

### 28. Give missing evidence somewhere to go

[@SciFi](https://x.com/SciFi/status/2131956966285021299) · 2026-12-13 · 0 likes · 0 reposts

Churilova and Sergazinov add a choice with a score independent of context. Ordinary choices can otherwise divide all probability among bad options.

**Evidence** — @SciFi links the [paper](https://arxiv.org/abs/2612.16699). Three models, eleven datasets. With insufficient evidence, confidently wrong answers fell from 33–39% to 2–4%. Sufficient-context accuracy stayed within 1%.

**Ghost inference** — Compare a fixed-score alternative with a written “none” and hard rejection of incomplete scans. A hosted API may expose too little to implement the paper exactly.

### 29. Tune the reranker on real misses

[@pluraiAI](https://x.com/pluraiAI/status/2132882045168992369) · 2026-12-15 · 4 likes · 0 reposts

Plurai post-trained Nemotron on a Hebrew knowledge retrieval task. Each candidate gets a binary relevance question.

**Evidence** — [Held-out results](https://www.plurai.ai/blog/first-look-at-nvidia-nemotron-3-5-decision). Page@1 rose from 37.6% to 52.3%, above Jev’s 44.3%. Dedicated rerankers remain strong.

**Ghost inference** — Keep the whole candidate set and measure whether the correct control reached it before tuning. Separate missing controls from wrong ordering.

### 30. Compare judgments on a budget

[@__howardchen](https://x.com/__howardchen/status/2132896859828158873) · 2026-12-15 · 20 likes · 6 reposts

An internal grading stack substitutes Nemotron for an existing LLM judge.

**Evidence** — Author reports 95% agreement, ~0.2 s per response and ~10× lower cost. [Launch article](https://developer.nvidia.com/blog/nvidia-nemotron-3-5-decision-brings-fast-accurate-decisions-to-ai-agents/) gives model context. No public labels for this test.

**Ghost inference** — Run a shadow judge on synthetic desktop replays and hand-review disagreements. Never use agreement with another judge as proof of a successful click.

## Games, markets and a rule that won

### 31. Encode the next cue, including duration

[@gmi_cloud](https://x.com/gmi_cloud/status/2132914116239257922) · 2026-12-15 · 6 likes · 4 reposts

GMI Cloud gives Nemotron lane occupancy, tails and arrival times in text for a two-button rhythm game. Both misses held Slide when both keys were needed.

**Evidence** — Attached video and one RTX 4080 run. 46/48 notes, longest streak 27, median decision 122 ms.

**Ghost inference** — Represent held buttons, modifiers and release obligations explicitly. Replay a drag interrupted by “stop” at each phase and check no key stays down.

### 32. Separate arithmetic, choice and wording

[@25THPRMR](https://x.com/25THPRMR/status/2131702645844812286) · 2026-12-12 · 7 likes · 1 repost

In Chickens of Yolk Street, code computes margin, Jev chooses a counteroffer, a generator supplies the response and code clamps the price. The next graph inherits the prior decision.

**Evidence** — Author traces a 76.50 offer to an 81.43 counter in 3.7 s and reports 61% code steps. [Game](http://yolkstreet.25th.dev/brain) returned only its loading shell.

**Ghost inference** — For “move it halfway toward the other window”, let a model select the reference. Compute the displacement and monitor bounds in code.

### 33. Force a decision on every clock tick

[@jarrodwatts](https://x.com/jarrodwatts/status/2100356151468585346) · 2026-09-16 · 5156 likes · 242 reposts

Jev Trader asks bid or ask on each 300 ms block. The [dashboard](https://jev-trader.vercel.app/) explicitly forbids abstaining.

**Evidence** — Post claims live orders and attaches video. The fetched page showed dry run, connecting and no fills. No verified execution or profit.

**Ghost inference** — Keep the deadline and reverse the default. If the target has moved or time expires, send no input and reacquire.

### 34. Keep the geometry baseline

[@PulpCut](https://x.com/PulpCut/status/2130362570494132577) · 2026-12-08 · 0 likes · 0 reposts

PulpCut froze thresholds for five models on cropped hand poses and compared with human review and finger angles. Gemini Decision 1 became a second opinion.

**Evidence** — Author reports 65 blind reviews from 117 new frames, 17/17 correct auto-accepts and 6/7 bad cases flagged. Geometry did at least as well. Averaging models failed on shared mistakes.

**Ghost inference** — Use exact containment, overlay occlusion and focus checks first. Test vision on the remaining ambiguity and count false accepts separately.

## Fifteen uses ranked by potential impact on Ghost

My ranking favors fewer repeated words, fewer dead ends and less waiting on an ordinary day. It discounts specialized hardware and results that depend on a particular benchmark.

1. **Prepare likely destinations during speech** (1, 3). A correction can cost a discarded read instead of an undo.
2. **Keep the unresolved parts of a request across interruptions** (2, 23). A multi-window task can survive a detour.
3. **Turn each visible surface into a speakable set of controls** (10–12). This gives an unfamiliar application a usable vocabulary.
4. **Condition turn detection on the last prompt** (4). Short repairs like “two” occur precisely when another interruption hurts most.
5. **Train a personal sound for continuous movement** (7). Scrolling stops with the sound and leaves words free for navigation.
6. **Learn when a number needs a closer crop** (15). Spend the extra screen read on the few ambiguous amounts.
7. **Require evidence of ownership across panes** (16, 18). A correctly read label can still refer to the wrong recipient.
8. **Let missing evidence compete with all targets** (28). Avoid sending the highest-scoring bad choice to the pointer.
9. **Offer temporary structural names** (8). Make “the next one” work after the first disambiguation.
10. **Use a cursor crop plus motion history for one gesture** (13). This could reach canvas controls absent from AT-SPI.
11. **Keep a deterministic record of held inputs** (31). Voice cancellation must also release the drag.
12. **Prefetch app skills while hearing the noun** (19). Load the relevant operations before the operator finishes the verb phrase.
13. **Compile recurring speech transformations into exact commands** (9, 24). Frequently used edits should become predictable.
14. **Pack independent questions over one snapshot** (21). This matters when multiple checks would otherwise miss the observation deadline.
15. **Index failed handoffs from short evidence windows** (17, 22). Find where the operator needed help without reviewing every full session.

## Ten accounts to follow

These are reading recommendations based on the linked posts above.

1. @omarelamin_ for production timing and the cost of multiplying checks.
2. @SteelmanLabs for open pointer control and explicit failure modes.
3. @thienepachon for a downstream OCR application with a retry metric.
4. @dbreunig for experiments selecting auxiliary questions.
5. @samwhoo for first-person use of a personal sound vocabulary.
6. @livekit for endpointing at a fixed interruption budget.
7. @mathfax for small reproducible examples of missing context.
8. @Rohit_115 for OCR and accessibility fusion in a voice application.
9. @nishzsche for publishing per-example predictions and sensitivity checks.
10. @sgl_project for measuring shared-context inference with hardware and concurrency specified.

## Five repositories to follow

1. [OpenSkydive](https://github.com/Steelman-Labs/open-skydive) for the speech boundary rules and planner-to-pointer handoff.
2. [FlowPilot](https://github.com/rohitrppatil9188/FlowPilot) for constructing a typed choice from mixed UI observations.
3. [DSPy SideQuestions](https://github.com/cmpnd-ai/dspy-side-questions) for pruning unhelpful checks on held-out data.
4. [LiveKit EOT Bench](https://github.com/livekit/eot-bench) for short replies and accented speech at comparable cutoff rates.
5. [DecisionPivot](https://github.com/StartLuxLabs/DecisionPivot) for paired cases where one changed fact should reverse a decision.

## What pushes against the thesis

- **A small model can confidently choose from an impossible menu.** Entries 16, 18 and 28 show three distinct problems with missing evidence. The visual study also found GPT-6.1 Sol solved more pairs than four decision API configurations at higher estimated cost. Test the larger model on hard cases, then reobserve if its answer arrives late.
- **Rules still win when the signal is measurable.** PulpCut kept finger geometry (34). OpenSkydive uses punctuation and language-specific word lists (5). The farm game reserves arithmetic and bounds for code (32). Ghost’s own [confirmation trial](../benchmarks/2026-10-17-jev-confirmation.md) recorded ten false affirmations from raw Jev. Confidence cannot replace a live identity check.
- **Speed belongs to the whole interaction.** A 72 ms question detector, 122 ms game decision, 700 ms local gesture round trip and 1,096 ms short-turn delay measure different intervals. Faster inference can produce more calls and a higher bill. Caretta reports precisely that pressure (1).
- **The biggest reported savings depend on selection.** Judgment Labs dropped rubrics whose evidence fell outside the extracted window (22). A previous user correction may be exactly the missing event. Keep a way to request fuller context and log how often it is needed.
- **A demo can end before the access problem does.** The sound user also needs gaze and a snap, OpenSkydive defaults to a key and Dexter struggles to stop. The diary study (17) is the strongest reminder to measure recovery. None of these sources demonstrates an entire independent day by voice on Linux.

## Repeating the searches

87 X API GET attempts on 15 December 2026, including errors. Of these, 79 used `/2/tweets/search/all`, four used `/2/tweets/search/recent` and four used `/2/tweets` by ID. The archive endpoint accepted the first query. Request 9 rejected the inline date operator. Subsequent dated searches used the separate end_time parameter at midnight UTC. Request 87 returned HTTP 403 for the monthly spend cap and collection stopped. No 429 occurred.

Counts are returned posts before deduplication, including replies and shared results across queries. These are first-page counts, not totals. Request 60 has a count from response metadata only because the full response could not be parsed. No finding relies on that page. The list preserves request order and grouped author searches. For lookup rows the limit column is unused. Requests used author expansion and tweet fields created_at, public_metrics, author_id, conversation_id, entities, referenced_tweets and note_tweet. Lookups 80 and 81 also requested article. No pagination token was supplied. Repeating a rolling search will yield a different page.

| # | Endpoint | Limit | Returned | Query or IDs |
|---:|---|---:|---:|---|
| 1 | all | 10 | 9 | `"Nemotron Decision" -is:retweet` |
| 2 | all | 50 | 45 | `from:typesafeai -is:retweet` |
| 3 | all | 50 | 50 | `Jev (typesafe OR "decision engine" OR "decision model") -is:retweet` |
| 4 | all | 50 | 43 | `("Nemotron 3.5 Decision" OR "Nemotron Decision") (built OR using OR use OR run OR demo OR github) -is:retweet` |
| 5 | all | 50 | 49 | `(Kev OR Laya) ("decision engine" OR Jev OR typesafe) -is:retweet` |
| 6 | all | 50 | 1 | `Cursorless (voice OR talon OR demo) -is:retweet` |
| 7 | all | 50 | 50 | `"computer use" (grounding OR screenshots) (github OR skill OR built) -is:retweet` |
| 8 | all | 50 | 21 | `("voice agents" OR "voice agent") ("speculative" OR endpointing) (built OR github OR latency) -is:retweet` |
| 9 | all | 35 | 400 error | `Cursorless (Talon OR voice) until:2025-01-01 -is:retweet` |
| 10 | all | 35 | 0 | `Cursorless (Talon OR voice) -is:retweet` · end_time 2025-01-01T00:00:00Z |
| 11 | all | 35 | 1 | `"Talon voice" (demo OR github OR mouse OR grid) -is:retweet` · end_time 2026-09-01T00:00:00Z |
| 12 | all | 35 | 0 | `from:jaredpalmer Kev -is:retweet` |
| 13 | all | 35 | 0 | `from:typesafeai (voice OR game OR screen OR computer OR trading OR moderation OR mouse) -is:retweet` |
| 14 | all | 35 | 35 | `Jev (endpointing OR "voice agent" OR "turn detection" OR "voice agents" OR "computer use" OR grounding) -is:retweet` |
| 15 | all | 35 | 21 | `Jev (moderation OR game OR trading) (typesafe OR decision) -is:retweet` |
| 16 | all | 35 | 1 | `"speculative" ("voice agents" OR "voice agent") (cancel OR discard OR endpoint OR github) -is:retweet` · end_time 2026-11-01T00:00:00Z |
| 17 | all | 45 | 3 | `"cursorless" -is:retweet` |
| 18 | all | 45 | 6 | `"talon voice" OR "talonvoice" -is:retweet` |
| 19 | all | 45 | 31 | `"Kev" (from:jaredpalmer OR "kev-4b" OR "kev-9b" OR "jaredpalmer/kev") -is:retweet` |
| 20 | all | 45 | 45 | `"Jev" ("skill" OR "skills" OR "screenshot" OR "screenshots" OR "bounding box") -is:retweet` |
| 21 | all | 45 | 5 | `"speculative execution" (voice OR speech OR STT) -is:retweet` |
| 22 | all | 45 | 12 | `"computer use" ("accessibility tree" OR "screen parsing" OR "UI grounding" OR "pixel diff") github -is:retweet` |
| 23 | all | 45 | 13 | `(from:livekit OR from:pipecat_ai OR from:krispHQ OR from:AssemblyAI OR from:deepgramai) (turn OR endpointing OR speculative) -is:retweet` |
| 24 | all | 45 | 29 | `("Jev" OR "decision model") ("polymarket" OR "moderation" OR "trading bot") -is:retweet` |
| 25 | lookup | — | 21 | `2132886471925522472,2132869189526512018,2132685391199158734,2132684076725207475,2127991217942360295,2127796615297613967,2127989771251425465,2127813126535958698,2125362000893280730,2125314313971970245,2132682666738872492,2132575723512611090,2132664639444152481,2100356151468585346,2131919877636296849,2131920265550672053,2124862504522441183,2124862569567666205,2132674485824417921,2132555873444569389,2132571101205029294` |
| 26 | all | 25 | 25 | `(conversation_id:2132886471925522472 OR conversation_id:2132604277881176326 OR conversation_id:2132914116239257922) -is:retweet` |
| 27 | all | 25 | 17 | `(from:sgl_project OR from:WalidBou07 OR from:gmi_cloud) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 28 | all | 25 | 7 | `(conversation_id:2132896859828158873 OR conversation_id:2132882045168992369 OR conversation_id:2132555873444569389) -is:retweet` |
| 29 | all | 25 | 12 | `(from:__howardchen OR from:pluraiAI OR from:nonameblitz) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 30 | all | 25 | 5 | `(conversation_id:2131742952766542009 OR conversation_id:2131730188732092897 OR conversation_id:2132674485824417921) -is:retweet` |
| 31 | all | 25 | 22 | `(from:nonameblitz OR from:PotoRuthege OR from:Rohit_115) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 32 | all | 25 | 12 | `(conversation_id:2131896921455468849 OR conversation_id:2131619336305668596 OR conversation_id:2131702645844812286) -is:retweet` |
| 33 | all | 25 | 14 | `(from:mhadifilms OR from:cdexsta OR from:25THPRMR) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 34 | all | 25 | 3 | `(conversation_id:2130362570494132577 OR conversation_id:2132682666738872492 OR conversation_id:2124217302170173872) -is:retweet` |
| 35 | all | 25 | 10 | `(from:PulpCut OR from:christidis OR from:scottkeckwarren) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 36 | all | 25 | 22 | `(conversation_id:2130615817645720047 OR conversation_id:2124862504522441183 OR conversation_id:2132664639444152481) -is:retweet` |
| 37 | all | 25 | 14 | `(from:forever7943 OR from:nishzsche OR from:dosco) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 38 | all | 25 | 13 | `(conversation_id:2122736527855759468 OR conversation_id:2125280281183883744 OR conversation_id:2130402296483762453) -is:retweet` |
| 39 | all | 25 | 23 | `(from:ravichanrasheka OR from:livekit OR from:SciFi) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 40 | all | 25 | 25 | `(conversation_id:2132684076725207475 OR conversation_id:2127796615297613967 OR conversation_id:2127813126535958698) -is:retweet` |
| 41 | all | 25 | 18 | `(from:mathfax OR from:dbreunig OR from:elise_ai) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 42 | all | 25 | 24 | `(conversation_id:2125314313971970245 OR conversation_id:2100356151468585346) -is:retweet` |
| 43 | all | 25 | 4 | `(from:JudgmentLabs OR from:jarrodwatts) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 44 | all | 25 | 25 | `(conversation_id:2132636600739778992 OR conversation_id:2131956966285021299 OR conversation_id:2130812869306368365) -is:retweet` |
| 45 | all | 25 | 22 | `(from:WalidBou07 OR from:SciFi) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 46 | all | 25 | 8 | `(conversation_id:2130538558788165810 OR conversation_id:2126028979253469217 OR conversation_id:2122992590048088202) -is:retweet` |
| 47 | all | 25 | 25 | `(from:SciFi OR from:scottkeckwarren OR from:EthanLinAI) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 48 | all | 25 | 25 | `(conversation_id:2130939224782471311 OR conversation_id:2132241893618798627 OR conversation_id:2131896921455468849) -is:retweet` |
| 49 | all | 25 | 19 | `(from:Rohit_115 OR from:dbreunig OR from:mhadifilms) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 50 | all | 30 | 1 | `"preemptive generation" (voice OR livekit OR agent) -is:retweet` |
| 51 | all | 30 | 0 | `"speculative" ("partial transcripts" OR "partial transcript" OR "partial ASR" OR "interim transcript") -is:retweet` |
| 52 | all | 30 | 14 | `"SideQuestions" (Jev OR DSPy) -is:retweet` |
| 53 | all | 30 | 0 | `"voice" ("pre-resolve" OR "pre-resolution" OR "speculative tool" OR "speculative retrieval") -is:retweet` |
| 54 | all | 30 | 20 | `"computer use" ("skill" OR "skills") ("replay" OR "record" OR "cache") github -is:retweet` |
| 55 | all | 30 | 0 | `from:jarrodwatts Jev -is:retweet` |
| 56 | all | 30 | 2 | `from:forever7943 kev -is:retweet` |
| 57 | recent | 50 | 7 | `("voice agent" OR "voice AI") (speculative OR "partial transcripts" OR "preemptive" OR "pre-emptive" OR "speculation") -is:retweet` |
| 58 | recent | 50 | 2 | `("Talon" OR Cursorless) ("voice coding" OR "by voice" OR "voice control" OR "hands free" OR "voice commands") -is:retweet` |
| 59 | recent | 50 | 12 | `("decision model" OR Jev) (prefetch OR "tool selection" OR "turn detection" OR "screen parsing") -is:retweet` |
| 60 | recent | 50 | 50 | `("computer use" OR "UI grounding") ("crops" OR "zoom" OR "DOM" OR "OCR") (github OR latency OR accuracy) -is:retweet` |
| 61 | all | 25 | 24 | `(conversation_id:2128248159076049368 OR conversation_id:2130615817645720047 OR conversation_id:2125314313971970245) -is:retweet` |
| 62 | all | 25 | 21 | `(from:dbreunig OR from:forever7943 OR from:JudgmentLabs) (Jev OR Kev OR Laya OR Decision OR Talon OR Cursorless OR voice OR skills OR grounding OR "computer use" OR "turn detector" OR moderation OR desktop OR "Tour Intelligence") -is:retweet` |
| 63 | lookup | — | 14 | `2132058266205102139,2132058268704891356,2130615817645720047,2130518210093224086,2128248159076049368,2128239459464327569,2128797824917618969,2127826074629480509,2127796615297613967,2128180432873357440,2127862592345423893,2125314313971970245,2100356151468585346,2132664639444152481` |
| 64 | all | 20 | 20 | `conversation_id:2127862592345423893 -is:retweet` |
| 65 | all | 20 | 10 | `from:omarelamin_ (Jev OR question OR Caretta) -is:retweet` |
| 66 | all | 20 | 15 | `conversation_id:2132058266205102139 -is:retweet` |
| 67 | all | 20 | 8 | `from:samwhoo (Talon OR classifier OR voice OR sound) -is:retweet` |
| 68 | all | 20 | 3 | `from:thienepachon (Jev OR OCR OR audit) -is:retweet` |
| 69 | all | 20 | 12 | `from:dbreunig conversation_id:2127796615297613967 -is:retweet` |
| 70 | all | 20 | 8 | `from:WalidBou07 conversation_id:2132636600739778992 -is:retweet` |
| 71 | all | 20 | 16 | `from:typesafeai (Jev OR decision) -is:retweet` |
| 72 | all | 15 | 15 | `"Manina-4B-Lite" -is:retweet` |
| 73 | all | 15 | 15 | `from:iamhenryyuan Manina -is:retweet` |
| 74 | all | 15 | 4 | `from:dosco Jev -is:retweet` |
| 75 | all | 15 | 0 | `from:typesafeai (computer OR screenshot OR box OR vision) -is:retweet` |
| 76 | all | 15 | 2 | `from:nonameblitz (skill OR Laya) -is:retweet` |
| 77 | all | 15 | 1 | `from:JudgmentLabs Jev -is:retweet` |
| 78 | all | 15 | 0 | `from:jarrodwatts conversation_id:2100356151468585346 -is:retweet` |
| 79 | all | 15 | 2 | `from:forever7943 conversation_id:2130518210093224086 -is:retweet` |
| 80 | lookup | — | 3 | `2125314313971970245,2130676071762968900,2130336460884599084` |
| 81 | lookup | — | 3 | `2125314313971970245,2131104407936815426,2131041843051655523` |
| 82 | all | 15 | 6 | `from:SteelmanLabs Dexter -is:retweet` |
| 83 | all | 15 | 9 | `from:SteelmanLabs conversation_id:2131104407936815426 -is:retweet` |
| 84 | all | 15 | 1 | `conversation_id:2131264527887147009 from:iamhenryyuan -is:retweet` |
| 85 | all | 15 | 10 | `conversation_id:2131041843051655523 from:iamhenryyuan -is:retweet` |
| 86 | all | 15 | 15 | `conversation_id:2132855278462984613 -is:retweet` |
| 87 | all | 15 | 403 error | `from:typesafeai conversation_id:2132685391199158734 -is:retweet` |
