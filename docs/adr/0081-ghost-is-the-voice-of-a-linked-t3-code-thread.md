# 0081. Ghost is the voice of a linked T3 Code thread

- **Status:** The operator selected the product direction on 2026-12-14
  ([Ghost as a voice interface](../design/ghost-voice-interface.md)) and authorized implementation. Technical details below remain proposals until verified.
- **Date:** 2026-12-14
- [ADR 0082](0082-local-desktop-access-by-voice.md) supersedes §10 for
  hands-free desktop access on this workstation.
- **Supersedes, where they disagree:** ADR 0016 and 0020 (the phone), ADR 0047 (schedules and
  runs), ADR 0027, 0028 and 0029's watches, ADR 0048 (outside tools as named clients), ADR 0051's
  phone and run routes, ADR 0059's large floating room and stage, ADR 0061, ADR 0070 (sticky
  permission choices), ADR 0079 (the conversation as the interface).
- **Amends:** ADR 0014 and 0080 (one Ghost; no agents shown and no work handed to them), ADR 0077
  (where dictated words go, and no clipboard writes by Ghost).
- **Keeps:** ADR 0010 and 0057 (idle audio stays local; the listening switch), ADR 0036 (the
  vault), ADR 0065 (kept wake takes, minus note openings), ADR 0066, 0067, 0071 (releases,
  reports, removal), ADR 0072 (the room gate).

The implementation plan is [docs/design/ghost-voice-refactor.md](../design/ghost-voice-refactor.md).

## Decision

1. **Commands go to one linked T3 Code thread.** Ghost doesn't run a tool-using agent of its
   own for spoken commands. The link names an environment, a project and a thread. It persists
   across restarts and changes only when the operator chooses by voice ("Ghost, switch to the
   documentation thread") or from the tray. Focus, the newest thread and recent activity never
   choose it. If the link breaks, Ghost keeps the unsent instruction and offers choices by voice.
2. **The round trip is hands-free.** Ghost sends the operator's words as they were transcribed,
   speaks the reply, speaks any question the thread asks with its choices, and sends the
   operator's spoken answer to that same thread, after checking the same question is still
   waiting.
3. **Harness speech and questions use a local stdio channel.** `ghostd voice serve` is an
   MCP server on stdin and stdout that a harness starts. It forwards to the running daemon over a
   private Unix socket, owner-only, with the peer's uid checked. It offers `say` and `ask`. An
   answer returns on the same request that asked. It is never posted as a new T3 turn. This
   channel replaces the general outside-client system of ADR 0048: the HTTP listener, the client
   registry and tokens, their management screens and `agent_ask`.
4. **Dictation has two destinations, and neither is a command.** "Dictate this" types into the
   focused editable field. Ghost types once, after an explicit finish (the stop phrase, the
   dictation key or the tray's Finish), and only if the same field still has focus. "Write this
   down" finishes into a private in-memory draft. Every failure or uncertainty lands in the
   draft. Inside a dictation, every word is text except a standalone finish or cancel phrase.
5. **Ghost never writes the clipboard on its own.** The operator's own Copy on the draft is the
   only write.
6. **The product is the tray, the speech bubble, the draft and settings.** The full chat,
   the large floating room, the stage, the agents' pages and rail, the approval cards and the
   permissions screens are removed. Dictation and spoken replies share one
   click-through bubble. Keep it by the text cursor or pointer, follow the
   voice as it plays and leave the last words visible briefly. A fresh install
   starts with the bubble alone. Preserve saved visibility choices.
7. **Ghost adds no approval layer.** The harness keeps its own sign-in and permission behavior.
   Ghost's gate stays only to validate, run and audit Ghost's own changes (ADR 0080).
8. **The phone, schedules, watches and outside-client management are removed from the
   product.** Their data stays where it is. No retired job is replayed.
9. **Ghost keeps the operator's data, memory and sign-ins.** Nothing is dropped or rewritten:
   the database, transcripts, memory, Ghost's folder, `policy.toml`, `apps.json`, the vault,
   app tokens and phone pairing. Prior memory is available for explicit recall only. Dictation
   and unsent drafts never enter memory.
10. **Visual operation of other apps comes later and is opt-in.** It needs its own switch, is
    visibly distinct from dictation, and a spoken stop ends it.

## Consequences

- Ghost's work is speech: capture, wake, dictation, routing, speaking and listening for answers.
  T3 Code supplies the project, model, tools and context.
- Settling a waiting change in words, as ADR 0079 planned, is no longer built.
- An integration that used `GHOST_MCP_LISTEN`, a client token or `ghostd mcp serve --client`
  has to be reconnected through `ghostd voice serve`. The plan documents that path.
- Rolling back to a release from before the cutovers runs the old features again on the
  preserved data. That includes schedules whose runs are still inside their grace window.

## Amendment, 2026-12-17. Ghost Desktop (ADR 0082)

In a Ghost Desktop session every spoken word is for Ghost, with no wake word, and a bounded
segment of speech may go to the chosen decision provider before Ghost knows whom it was for
([ADR 0082](0082-local-desktop-access-by-voice.md), amended the same day). §9 holds there
too: dictation and unsent drafts never enter memory. The operator's trial trace is a
separate local store and is not memory. The linked coding thread receives only an intended
instruction or answer, never an aside.
