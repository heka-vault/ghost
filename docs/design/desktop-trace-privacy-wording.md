# Desktop trace: proposed privacy wording

Status: proposed, for the operator to read before anything merges. Nothing here
changes `CLAUDE.md` or an ADR yet. Each block is the exact text to add, and where.

The trace this wording covers is `ghostd desktop-trace` (`crates/ghostd/src/desktop/trial/`):
one record per spoken request in the Ghost Desktop session, with pictures of the screen,
kept on this computer while the operator's switch is on.

## CLAUDE.md, rule "Idle audio stays on the machine"

Insert after the sentence that ends "... and never give a tool, a run or an outside tool the
switch." (the end of the debug-mode passage), before "When the operator has turned listening
off":

> One more exception, after the wake only: Ghost Desktop's trial trace, off by default and
> turned on only by the operator's own `ghostd desktop-trace on` (a file, never a setting, a
> route of the control API, a tool, a run, an outside client, the phone, an app's text or a
> model). While it is on, until the operator turns it off or the Ghost Desktop session ends
> (a new session starts with it off), each spoken request the desktop session takes is kept
> in `$XDG_STATE_HOME/ghost-desktop/trace/` (folders 0700, files 0600, bounded, oldest
> requests dropped first, removed by `ghostd desktop-trace clear` and listed by `ghostd
> uninstall`): the words as heard, dictated and literal words included, where the desktop
> stood, each question to the decision engine and its answer, what Ghost read on screen and
> the plain frames it read them from, each request to the seat and its result, and what Ghost
> showed or said, every string redacted against the vault first. It keeps no audio and
> nothing the passive listener heard. While a protected field has the keyboard (a password
> or PIN, text marked hidden or sensitive, or a field that takes only digits or a number,
> since no app marks a one-time code), no frame is kept and the request's words are replaced,
> with a note saying why. The top bar shows "Trace on" while it is on. The trace is its own
> store: nothing in it reaches the log, the journal, the audit, the event bus, the database,
> a transcript, `latency.jsonl`, an error or diagnostic report, the phone, an outside client,
> a tool, a model or the network, and it is read only by `ghostd desktop-trace show` on this
> computer. "Ghost, that was wrong" (and "mark that") flags the request before it, only while
> the trace is on. Keep `spoken_words_reach_only_the_trace_folder`,
> `the_trace_code_reaches_no_log_event_audit_store_or_network` and
> `the_trace_is_reached_by_no_tool_route_or_client` as privacy checks; with the trace off,
> `dictated_words_reach_only_the_composer` and
> `dictation_never_reaches_the_wake_or_a_kept_take` hold unchanged, and with it on the trace
> folder is the only new place words may appear.

In the same rule, in the sentence "Never send dictated words to the store, shared event bus,
audit, logs, debug audio, reports, phone, outside clients or tools.", add at its end:

> (The operator's own desktop trace, while they keep it on, is the one place on this
> computer that keeps them besides the composer.)

## ADR 0077 (dictation), section "Ghost keeps nothing, and the words go nowhere but the clipboard"

Append to that paragraph:

> Amended 2026-12-17: in a Ghost Desktop session with the operator's desktop trace on
> (`ghostd desktop-trace on`, off by default, off again at the session's end), a request
> that carried dictated or literal words is kept, words included, in the trace's own 0600
> folder on this computer, redacted against the vault, and nowhere else. Live text's
> passage steps are recorded by kind and count only. Words typed while a protected field
> has the keyboard are replaced. The trace does not widen anything above: the store, the
> event bus, the audit, the logs, debug audio, reports, the phone, outside clients, tools
> and models still never receive dictated words.

## ADR 0081 (Ghost is the voice of a linked T3 Code thread), Decision item 9

After "Dictation and unsent drafts never enter memory.", add:

> The desktop trace (`ghostd desktop-trace`) is not memory: it is a local record the
> operator turns on for a trial of Ghost Desktop, read only by `ghostd desktop-trace show`,
> never recalled, searched or summarized by Ghost, and removed by `ghostd desktop-trace
> clear` or `ghostd uninstall`.
