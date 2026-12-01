# 0079: The interface is the conversation

- **Status:** accepted
- **Date:** 2026-12-01
- **Amends:** ADR 0029 (what needs you is said in Ghost's conversation, not on a page of its
  own), ADR 0047 (schedules and runs have no screen; they are made, read and changed by asking),
  ADR 0059 as amended (a session that doesn't float is seen on Ghost's conversation, not on
  Today's live strip), ADR 0073 (the rail has Apps and Settings; Today and On its own are gone)
- **Builds on:** ADR 0013, ADR 0014 (Ghost is conversation zero), ADR 0017, ADR 0045, ADR 0051,
  ADR 0052 (agents reach everything the operator can do through Ghost's own app)

The desktop had grown pages that each did one job: Today, a briefing with a headline, the
instruments and a timeline of the day; and On its own, a list of every schedule, watch and
webhook with forms to set them up by hand. Every page like that is something the person has to
learn, visit and keep up with, and something Ghost does not take part in. The owner's direction
(2026-12-01): Ghost is something you talk to. What it can do belongs in the system, as Ghost's
own tools, and reaches the person as communication, in words or in voice, not as a page.

## Decision

**The interface is the conversation.** Functionality is built into Ghost, as tools its agents
use through the gate (ADR 0045, ADR 0052), and surfaced by Ghost saying it: a message in its
conversation, a spoken sentence, a notification, the phone. A page earns its place only where
talking would be worse: connecting an app and signing in, settings and permissions (which no
model may set), an agent's identity (its look, its voice, its persona in the operator's own
words), and the tools a developer uses to look inside Ghost. A new feature starts as a tool and a
sentence; it gets a page only when that is shown not to be enough.

**Ghost's conversation is home.** `#/` is the conversation with Ghost (conversation zero, where
every wake lands). Today and On its own are removed; their addresses (`#/session`,
`#/on-its-own`, `#/watching`, `#/departments/…`, `#/waiting`) lead there.

**What waits for the operator arrives as messages.** Every open item on the waiting list (a
change set aside for a yes, a question an agent, a run or an outside tool asked, a watch's
finding, Ghost's own notes) is a message in Ghost's conversation from whoever sent it, oldest
first so the newest sits right above the composer, and leaves once it is settled; what was
decided is in the record (the audit, the transcript). The session's own change stays in the dock
and the session's questions in the transcript, so nothing shows twice. The rail counts what
waits on Ghost's mark. Until each can be settled by replying in words, the messages keep their
buttons: Confirm and Cancel, a choice or an answer, Decline, Got it, Later, Open.

**What Ghost does on its own is asked for, not set up on a page.** Agents already make, change
and stop schedules and watches through the gate (`ghost_schedule_manage`, `ghost_watch_manage`,
ADR 0047, ADR 0052). The forms to set them up by hand are removed, and so are the schedule and
watch details on an agent's page. The agents at work right now stay in sight, above the
composer, each with Stop: a running job is never one step away.

**A dictation that doesn't float is seen on Ghost's conversation** (it was on Today's talk bar,
ADR 0077 as amended).

## What does not change

Every line the gate, the confirmation and the privacy rules draw holds. A Confirm click in the
operator's own desktop session is evidence (ADR 0013); an answer is the operator's own (ADR
0051); a model never sets a permission; app text is data. Saying "yes" to a message in words is
not built here: when it is, the evidence is the operator's own words in the session's transcript
judged by the confirmation classifier (ADR 0017), confirming the waiting change by its id through
the gate, never a model's reading of what they meant, and never anything in a run.

## Still to build

- **A daily brief by conversation**, replacing Today's headline: Ghost says, or sends as a
  message, what happened and what needs the operator, from the same records, when asked and at a
  time the operator chose (a schedule).
- **Settling a waiting item by replying in words**: approving or refusing a set-aside change,
  answering a question, putting news off, in the conversation by text or voice, under the
  evidence rule above. Then the buttons on the messages can go.
- **Asking about what runs on its own**: "what do you do on your own?", "stop the morning check",
  answered from `ghost_schedules_list` and the watches, with the change through the gate.
- **Problems with schedules and Ghost's folder said as messages** (a schedule that can't run, a
  `watches.json` that doesn't read), which On its own showed at its top. Today they are Ghost's
  own notes on the waiting list where the daemon raises them, leading to Ghost's folder.

## Consequences

- The desk is the rail, Ghost's conversation, the agents' conversations and pages, Apps and
  Settings. How much an agent read and what it did today are on its page; how fast replies start
  is Settings › Model's Test. The day across every agent is something to ask Ghost for.
- The shell no longer reads the schedules or the model's last check for a page; the waiting list,
  the day's runs and reach are still read once by the shell (`app/today.tsx`) for the
  conversation, the rail and the agents' pages.
- `WaitingPlace::Watching`, the daemon's place for a note about schedules, watches or Ghost's
  folder, leads to Ghost's folder under All agents until those notes are said in words.
