# 0080. One Ghost with continuous memory and automatic tool execution

Accepted 2026-12-14. Amends ADRs 0014, 0034, 0035, 0047, 0048, 0052, 0061, 0070, 0073 and 0079.

[ADR 0081](0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md) updates the
product scope. The phone, schedules, watches and general client service
described here are transitional. Automatic execution applies while they remain
available. Preserve their data when removing them.

## Decision

Ghost is the only assistant. The tray, desktop and phone open Ghost. The message
box shows the current session, unanswered questions and an unsent draft. Ending
a session clears its display. Ghost still loads its existing summary, pinned
notes and recent turns, and can search prior conversations. Dictating into the
box leaves a draft until the operator sends or copies it.

Keep the existing Ghost identity and file paths. Leave other profiles and their
transcripts inactive. Do not import their memory, transfer to them or run their
jobs as Ghost. Old desktop bookmarks lead to Ghost or General. Connected clients
can request written work with `agent_ask`, which defaults to Ghost.

## Execution and trust

Run every available tool without Ghost approval prompts, including from
scheduled runs, watches and authenticated clients. Ignore all old permission
rules at startup and reload. Preserve the operator's policy file and continue
to read and edit notification routes. Never replay a pending change on upgrade.

An authenticated client can request work that changes real data while the
operator is away. Connect only trusted clients and accounts. Removing a client
revokes its access. Audit, caller identity, input validation, credential
protection and microphone controls remain independent. Ghost can still ask
questions when it needs information.
