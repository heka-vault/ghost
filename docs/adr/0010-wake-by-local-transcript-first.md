# 0010: Wake by local transcript matching before training a wake model

- **Status:** accepted; amended by ADR 0032 (Ghost may start a session), ADR 0065 (wake attempts are kept) and ADR 0082 as amended 2026-12-17 (a Ghost Desktop session listens without a wake)
- **Date:** 2026-10-17

ADR 0005 planned a trained ONNX wake model for "Ghost". Training and measuring one is a spike of its own, and the desktop loop needed a hands-free start now. While passive, `ghostd` runs the same local VAD and Parakeet models the session uses and matches the transcript against a short list of phrases ("hey ghost", "ghost you there", ...). Transcripts without a phrase are discarded at the matcher; nothing is logged, stored, or sent. Words after the phrase become the first turn.

## Consequences

- The passive state now transcribes locally. The privacy rule in CLAUDE.md is restated as "frames go only to local models" rather than "nothing is transcribed". Audio still never leaves the machine.
- Costs continuous CPU for VAD and STT. If idle load or false wakes against music are unacceptable, the ONNX detector from ADR 0005 replaces this; the `WakeDetector` interface is unchanged.
- Phrases are plain word sequences, no fuzzy matching. Mis-hearings of "ghost" need a phrase variant, not code.

## Amendment, 2026-11-13: wake attempts are kept (ADR 0065)

"Transcripts without a phrase are discarded; nothing is logged, stored, or sent" now has one
exception. Each decided hit of the trained detector (ADR 0025), whether Ghost woke or
Parakeet's check turned it down, is kept on this computer unless the operator turned keeping
off: its audio (from 12 s before an accepted wake or 4 s before a refused hit to 1.5 s
after, from the stream the detector hears and the array's own), the detector's score curve
over it and what Parakeet read for it. On by default, said where a person sees it, capped,
deletable, never sent anywhere and never offered to the phone, an outside tool or a model
([ADR 0065](0065-ghost-keeps-its-wake-attempts-to-learn-the-operators-voice.md)). Passive
audio the detector did not score as a hit, and every transcript-wake transcript without a
phrase, are still dropped as before.

## Amendment, 2026-12-17: a Ghost Desktop session listens without a wake (ADR 0082)

A chosen, unlocked Ghost Desktop session is active from the visible start of listening until
pause, exit, lock or microphone closure, including during silence. The passive wake matcher
and its recording of wake attempts are suspended there. A name can help identify a request.
Neither a name nor a fixed opening is required. The active Desktop rule in
[ADR 0082](0082-local-desktop-access-by-voice.md) governs what may leave the machine. Hold
suspends active processing and checks for resume locally. Discard the entire resume
utterance locally. Only fresh speech after the return to Listening is eligible for a hosted
decision. On exit to ordinary Ghost the passive wake rule applies again. Lock and microphone
off do not start a new listener.

Outside a Ghost Desktop session nothing changes: the wake is checked locally and a passive
transcript without one is dropped.
