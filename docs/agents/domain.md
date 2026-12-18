# Domain Docs

How engineering skills and agents should consume Ghost's domain documentation when exploring
the codebase.

## Before exploring, read these

- **`CLAUDE.md`** at the repo root: product scope, privacy/safety invariants, repository layout,
  and standard verification commands.
- **`GLOSSARY.md`** at the repo root: canonical terminology used across the app, daemon, tray,
  and docs.
- **`docs/dictation.md`** and **`docs/architecture.md`**: current delivery pipeline, crate
  layout, and desktop shell details.

If additional design notes are not present for a subsystem, **proceed silently** and treat
`CLAUDE.md`, `GLOSSARY.md`, and the source code as the source of truth.

## Use the glossary's vocabulary

When naming a domain concept (in an issue title, PR description, refactor proposal, or test
name), use the term as defined in `GLOSSARY.md` (for example, *Dictation*, *Cleanup*, *Tidy*,
*Per-App Styles*, *Dictionary*, *Snippets*, *History*, *Floating bubble*, *GNOME Shell helper*,
*Protected field*, *Vault*). Avoid drifting to unrelated or deprecated terms.
