# Ghost's folder

Ghost reads its settings, memory, skills and connected apps from `~/.config/ghost/`.
The path `agents/ghost/` is retained so existing memory remains available.

```
~/.config/ghost/
├── AGENTS.md          # standing instructions for Ghost, as the operator wrote them
├── apps.json          # the apps connected to Ghost (ADR 0034)
├── watches.json       # what Ghost watches (ADR 0028)
├── hooks.json         # the webhooks it takes (ADR 0027); fixtures in hooks/<name>/
├── skills/<name>/SKILL.md
├── skills/.skill-lock.json  # where the skills installed from GitHub came from (skills.md)
├── out/               # what Ghost makes (ADR 0033)
├── agents/ghost/      # agent.json, persona.md, memory.md, notes.md
└── policy.toml, settings.env   # settings.env holds no secret; passwords are in Ghost's vault (ADR 0036)
```

Ghost uses dedicated writers for its files. Changes run immediately and appear
in the audit log. Notification routes still live in `policy.toml`. Approval and
block rules in older files are ignored.

Files from before ADR 0035 are not read and not migrated: `ghostd check` names a
`department.json` at the root (move its `watches` and `hooks` into `watches.json` and
`hooks.json` by hand), a `memory.md` or `docs/` at the root, and anything under
`departments/`.

## Rules

Ghost includes `AGENTS.md` in its prompt. “Add a rule, always say the currency”
appends the operator’s own words through `rules.add`. Edits made by hand apply
from the next session.

## Memory

Ghost uses its existing profile, voice, persona, rolling summary, pinned notes
and SQLite transcript. Only current turns appear in the desktop message box.
Other agent folders and transcripts stay separate and inactive. A schedule or
watch that names another agent cannot start a run. Use `ghostd check` to find
these entries.

## Watches

A watch polls an app’s read-only tool on a schedule. Ghost reads the declarations
from `watches.json` and uses `ghost_watch_manage` to edit its own entries.
It validates the file and preserves entries written by the operator. Set
`"paused": true` to suspend a watch.

```json
{
  "ci": {
    "app": "github",
    "read": "list_workflow_runs",
    "args": {"owner": "heka-vault", "repo": "ghost", "status": "failure"},
    "every": 60,
    "items": "workflow_runs",
    "fields": {
      "id": {"at": "id", "type": "int"},
      "branch": {"at": "head_branch", "pattern": "^[\\w./-]+$"},
      "name": {"at": "name", "max": 120},
      "url": {"at": "html_url", "pattern": "^https://github\\.com/.*"}
    },
    "when": [{"field": "branch", "op": "==", "value": "main"}],
    "key": "{id}",
    "title": "CI failed on {branch}: {name}",
    "link": "{url}",
    "response": "tell"
  }
}
```

- **`app` and `read`**: a connected app and one of its read-only tools. The
  result is not cut to the model's budget, but is capped. An app whose connection died is
  opened again first. (`server` is the older word; it still reads.)
- **`fields`**: what to keep from each result (`items` is the path to the list), each a
  dotted path with a `type` (`str`, `int`, `float`, `bool`) and optionally a `pattern`, a
  `max` length or an `enum`. A result whose field breaks its constraint, or that lacks a
  field the `key` or `title` names, is dropped whole; everything else the app sent is
  never kept. A result with no list at `items` is a failed read, not an empty one.
- **`when`**: checks over the fields (`==`, `!=`, `in`, `not_in`, `>`, `>=`, `<`, `<=`,
  `exists`), all of which must hold; `for_minutes` waits until a result has held that long
  before it becomes an item. An item already open stays open while it matches, so a
  restart (which starts the wait again) doesn't resolve it and tell you again later.
- **`key`, `title`, `link`**: `{field}` templates, nothing else. Ghost puts the watch's
  name in front of the key (`{id}` is `ci:123`). The key makes one failure one item
  however often it is seen; a key that is gone next time is resolved. A look
  that dropped results (one broke a constraint, or there were more than 100) resolves
  nothing, since a dropped result may be the open one; a failed read resolves nothing.
- **`response`**: `tell` puts the item on the waiting list, `record` keeps it without
  alerting, `act` has an agent look into it (below). `urgency` (`digest`, `notify`,
  `call`) is for the route policy (ADR 0031).
- **`act`** (optional, ADR 0047): each new item starts a run of an agent, with nobody
  there, on an instruction the operator wrote:

  ```json
  "response": "act",
  "act": {"agent": "ghost", "instruction": "Read the failed run's log and say what broke."}
  ```

  The run is given the item's typed fields as data (the watch's name, the item's key,
  title and link, and the fields the watch keeps), never anything else the app sent. Its
  answer goes to the waiting list under the agent, as loud as the watch's `urgency`. With
  `"response": "act"` the item itself is only kept, so the answer is the one thing told;
  `"response": "tell"` with an `act` block does both. `agent` is a slug (`ghost` when left
  out), `skills` names up to eight skills the run starts with. A watch acts once per item
  (`"once_per_item": false` lets an item that resolved and came back start another) and
  twelve times an hour at the most (`per_hour`, 1 to 60); past either, the item is still
  kept or told and no run starts. Changes run immediately and are audited. The operator declares `act`; no Jev or model step can choose it.
- **`jev` and `model`** (optional): where the check can't decide, a typed question:

  ```json
  "jev": {
    "question": "Is this the known flaky end-to-end test, or a new failure?",
    "fields": ["name"],
    "choices": {"tell": "a new failure", "record": "the known flaky test"},
    "default": "tell"
  }
  ```

  `fields` is what may leave the machine for it; `choices` are two or more of `tell`,
  `record` and `drop`; the `default` applies when Jev is off, late, unsure, or answers
  anything else. `model` takes the same shape and is asked only when Jev isn't declared or
  couldn't say. An answer is remembered while the item's fields stay the same. When a
  question that could be asked isn't answered (Jev fails, or the poll's ten questions are
  spent), an item already open keeps the response it has rather than taking the default.

An app whose connection died is started again before the next look, backing off while it
fails; so does a look that breaks for any other reason, with the error on the watch.
`ghostd check` lists the watches, `GET /watches` and Ghost, asked, say each
one's last look, error and open items, and a watch that doesn't read is a problem and stays
off. A watch's items are keyed `<watch>:<key>` (`ci:123`), and `[routes.urgency]` names it
bare (`ci = "call"`). A watch that acts through an agent Ghost doesn't have, or one that is
retired, is a problem too: `ghostd check` and the waiting list name it.

## Schedules

A schedule gives Ghost a task to repeat, such as “Check the build every morning at
nine and tell me if it is red.” Ghost stores schedules in SQLite. Ask Ghost to add,
pause or remove one, or use `/schedules` on the control API. `ghostd check` lists them.

A schedule has a name, the agent that does it, an instruction, and when, which is exactly
one of:

| Kind | Written as | Runs |
|---|---|---|
| `at` | `2026-11-12T09:00` in the schedule's time zone, a time with an offset, or a delay (`20m`) | once; it is removed after it has run |
| `every` | `30m`, `2h`, `1d` | every interval, counted from when it was made |
| `cron` | five fields, `0 9 * * 1-5` | when the expression matches, in a named time zone (the machine's when left out) |

It may also have active hours (`08:00` to `18:00`; a run outside them moves to the next one
inside), how loud its answer may get (`digest`, `notify`, `call`), skills to start with,
and a **check**: one of a connected app's read-only tools that is called first, with no
model. The agent runs only when what the check returned has changed since last time, and is
told what changed.

A **run** is one execution: the agent's own prompt written for reading rather than
speaking, its memory and notes, the same tools through the same gate, no microphone and no
speaker. It ends when the agent stops calling tools, after 30 model calls, or after ten
minutes. Its answer goes to the waiting list under `agent:<slug>` and into the agent's
transcript, marked `[scheduled run: <name>]`, so the agent has it when you ask later. An
answer of exactly `[SILENT]` tells you nothing. Changes run immediately.

When Ghost was not running at a schedule's time, it runs once when Ghost is back if that is
within two hours (the grace window), however many times were missed, and not at all after
that. A run that was going when Ghost stopped is not run again; Ghost says it was cut short.

## Webhooks

Ghost can take webhooks (ADR 0027): `hooks.json`, keyed by name. The daemon serves
`POST /hooks/<name>` on `GHOST_HOOKS_LISTEN` (off when empty; its own
addresses, nothing else on them). Every step before an item is deterministic and tested:

```json
{
  "ci": {
    "verify": "github",
    "secret": "${GITHUB_HOOK_SECRET}",
    "events": {
      "workflow_run": {
        "fields": {
          "action": {"at": "action"},
          "conclusion": {"at": "workflow_run.conclusion"},
          "id": {"at": "workflow_run.id", "type": "int"},
          "repo": {"at": "repository.full_name", "pattern": "^[\\w.-]+/[\\w.-]+$"}
        },
        "when": [{"field": "conclusion", "op": "==", "value": "failure"}],
        "resolve": [{"field": "conclusion", "op": "==", "value": "success"}],
        "key": "{repo}",
        "title": "CI failed on {repo}",
        "check": {
          "app": "github", "read": "get_workflow_run",
          "args": {"owner": "heka-vault", "repo": "ghost", "run_id": "{id}"},
          "fields": {"conclusion": {"at": "conclusion"}},
          "when": [{"field": "conclusion", "op": "==", "value": "failure"}]
        }
      }
    }
  }
}
```

- **`verify`**: `github` checks `X-Hub-Signature-256` over the raw body and refuses a
  repeated `X-GitHub-Delivery`. GitHub signs only the body, not the delivery id, so a body
  seen before is refused too, whatever id it carries (its hash is kept beside the
  delivery, never the body). `hmac` is Ghost's own scheme for local senders:
  `X-Ghost-Signature: sha256=` HMAC of `<X-Ghost-Timestamp>.<X-Ghost-Delivery>.<body>`, a
  five-minute window, and `X-Ghost-Event` names the event. The secret is `${NAME}`, a
  password in Ghost's vault (ADR 0036); a hook whose secret isn't set stays off, and an empty one verifies
  nothing.
- **`events`**: only declared events count; anything else is ignored. Each event needs
  `when` or `resolve` (or both): they say which deliveries count, and an event with
  neither turns the whole hook off. `when` checks open the item, `resolve` checks close
  it, and a delivery that matches neither is ignored. Fields are typed, constrained
  paths, as a watch's are; one that breaks its constraint refuses the whole delivery, as
  does a missing field the `key` or `title` names, and everything not declared is
  dropped.
- **`check`**: the reference is read again through one of the app's read-only tools, and that read is believed, for a resolve as much as
  for an item: an item counts only when the check's `when` holds, and a resolve only when
  it no longer does (so an event with `resolve` and `check` must give `check` a `when`).
  A read that doesn't agree, fails or is blocked refuses the delivery but doesn't use up
  its delivery id, so the sender's retry (GitHub's Redeliver, after an API that lagged its
  webhook) is heard; a retry is read again and passes only if the source agrees then.
  Without `check` the item says unchecked, and a resolve is taken as sent. A hook closes
  only its own items, never a watch's under the same key.
- **Fixtures**: recorded deliveries in `hooks/<name>/*.json` beside `hooks.json`, each
  with `headers`, `body`, an `expect` (`item` with its `key`/`title`/`fields`, `resolved`,
  `ignored`, or `rejected` with a `reason`), and optionally `sign` (`bad`, `none`),
  `age_secs`, `replay`, and `readback` (what the source's read returns; `{"refuse": true}`
  for a read that is refused). They are signed with a fixture secret, never a real one. A
  hook with no fixtures, or with one that fails, stays off; `ghostd check` runs them.

What is kept is the parsed fields, the delivery id and the outcome, never a body. The
listener answers 404 for a hook that isn't declared (or is off) before it reads the body,
and accepted or refused otherwise, nothing more; `GET /watches` shows each hook's
counts. A local sender signs with `ghostd push <hook> <event> '<json>'`.

## Outputs

What Ghost makes (ADR 0033), a page, a summary, a table, a small script, lands in
`~/.config/ghost/out/`. `outputs.write` creates a file and `outputs.replace` replaces one,
each through the gate with an audit row. A name is a plain file name ending in a text
kind: `.html`, `.htm`, `.css`, `.js`, `.mjs`, `.md`, `.txt`, `.rst`, `.tex`, `.csv`, `.tsv`,
`.json`, `.xml`, `.yaml`, `.yml`, `.toml`, `.ics`, `.svg`, `.sql`, `.py` or `.sh`; nothing
goes through a link; a file is at most 1 MB (ADR 0052; it was 256 KB) and is never made
executable. Ghost never runs what it makes. The model sees the list with `list_outputs`,
reads one with `ghost_output_read` (a part at a time) and deletes one with
`ghost_output_delete`.

## Scripts: run only through the gate

A skill's scripts never run from its text. They run through `ghost-scripts`, an app Ghost
ships, connected in `apps.json` like any app that runs on this computer, with the skills
folder it may run from (`--skills`) and the folders a script may work in (`--root`).
The `run` tool executes immediately. Connect only trusted scripts and limit the
folders they can reach.

A run gets a minimal environment (no secret unless the app's `env` names it), its
skill's folder as the working directory, a 60 s timeout and a 20,000-character output cap;
the audit row keeps the arguments and the outcome.
