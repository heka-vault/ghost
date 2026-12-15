# Ghost's own tools

Ghost calls read tools directly. It validates, runs and audits changes immediately,
including during unattended work (ADR 0080). A quiet change reports its result
without a separate announcement. The model sees core tools on every turn and can
find the rest with `ghost_tools_search`.

An outside tool you connected to Ghost (Claude Code, Cursor) sees a narrower set: see
[connect-ghost.md](connect-ghost.md). The last column says which of these it is offered.

## Reaching the operator

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `notify` **core** | change | quiet | An item for you on the waiting list; your routes bring it to you | yes |
| `resolve` **core** | change | quiet | Clears an item the agent put there | yes |
| `ask` **core** | change | quiet | Asks you something you may answer later, anywhere | yes |
| `answer` **core** | change | quiet | Records your answer, in the words you just said | no |
| `question`, `questions_list` | read | | A question asked, its state and your answer | yes |
| `question_cancel` | change | quiet | Takes back a question still open | yes |
| `waiting_ack` **core** | change | quiet | Marks items as heard | yes |
| `waiting_snooze` | change | quiet | Keeps quiet about items for a while | yes |

## Looking Ghost up

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `docs_search` **core** | read | | Searches this documentation | yes |
| `docs_read` | read | | Reads one section of it | yes |
| `status` **core** | read | | Version, phase, the session, whether Ghost is listening (ADR 0057; no tool turns it on or off), the apps, what is waiting | yes |
| `audit_recent` | read | | What was changed lately, by which agent | yes |
| `tools_search` **core** | read | | Finds a tool not in the list, an app's or Ghost's own | no |

## Tools to remember what was said

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `recall` **core** | read | | Searches what was said before in Ghost’s conversations | its own runs |
| `transcript_read` | read | | Pages back through recent turns | its own runs |
| `memory_read` | read | | Ghost’s memory, notes and persona | no |

A transcript is what was said in a session or a run. What Ghost hears while it waits for
its name is never stored, so nothing here can find it.

## Working on a schedule

"Check the build every morning and tell me if it is red" is a schedule: an instruction Ghost
carries out on its own at a time, with nobody there, its answer on your waiting list.

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `schedule_manage` **core** | change | quiet | Sets up, changes, pauses, resumes, removes or runs a schedule now | yes, its own |
| `schedules_list` | read | | The schedules, when each runs next, what the last runs said | yes |

## Watches

A watch polls one of an app's read-only tools on an interval, with no model, and tells
you, records, or has Ghost act on what it finds ([folder.md](folder.md#watches)).

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `watches_list` | read | | The watches, their last check and item counts, who made each | yes |
| `watch_manage` | change | quiet | Writes `watches.json`, keeping your entries; refused whole when it would not pass `ghostd check` | no |

An agent manages the watches it made, Ghost any agent's; yours are yours alone. Webhooks
(`hooks.json`) are never written by an agent.

## Apps

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `apps_list` | read | | The connected apps and their state | yes |
| `app_tools` | read | | One app's tools | no |
| `apps_catalog_search` | read | | Finds an app in Ghost's copy of the catalog | no |
| `app_connect` | change | quiet | Connects an app; one that needs your sign-in or a key is left on your waiting list for you | no |
| `app_disconnect` | change | quiet | Disconnects an app | no |

## How Ghost reaches you, and quiet

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `routes_read` | read | | The routes that are on, quiet hours, do-not-disturb | yes |
| `quiet_until` | change | quiet | Do not disturb until a time or for a while, as "nothing until two" does | no |
| `quiet_off` | change | quiet | Ends do-not-disturb | no |

Which routes are on, and their order, stay yours: Settings › General › How Ghost reaches you, and Developer › Notification routes.

## Why Ghost asked before closing an issue

Earlier versions used permission rules to ask for approval or block calls.
Ghost now runs tools immediately. It can still ask which issue you mean or
request other missing information. Check the audit log to see what changed.

## Settings

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `settings_read` | read | | The settings that are not passwords, and the model in use | no |

## What Ghost made

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `output_read` | read | | Reads a file in `~/.config/ghost/out/`, a part at a time | no |
| `output_delete` | change | quiet | Deletes one | no |

Writing one is `outputs.write` and `outputs.replace` ([folder.md](folder.md#outputs)).

## Skills

| Tool | Kind | Default | What it does | Outside |
|---|---|---|---|---|
| `skill_write` | change | quiet | Writes a skill (a `SKILL.md` page, never a script) from what Ghost learned | no |

## Conversation tools

Ghost can end or hold a session, remember or forget a note, compact its own memory,
adjust its voice and persona, and save the operator’s standing instructions.
There is one assistant. The message box shows only the active session. A draft
becomes a conversation turn only when sent.
