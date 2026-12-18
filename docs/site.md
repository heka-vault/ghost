# The site: heyghost.app

`site/` is Ghost's public website, a zero-JavaScript static Astro page deployed to GitHub Pages
at <https://heyghost.app>. Detailed documentation stays in this repository and the page links to
it.

## Structure

- **`site/src/pages/index.astro`**: Single static landing page for Ghost (100% local dictation
  for Linux) with zero `<script>` tags, self-hosted fonts (`@fontsource-variable/inter` and
  `@fontsource-variable/jetbrains-mono`), and light/dark theming via `prefers-color-scheme`.
- **`site/src/layouts/Base.astro`**: Shared `<head>`, canonical URL, preloaded Inter latin
  subset, SVG/ICO favicons, and Open Graph / Twitter Card metadata pointing to `/og.jpg`.
- **`site/src/components/Wordmark.astro`**: Inlines Ghost's 32 px Wisp chip from `@ghost/ui`
  (`markSvg`) once in the header and references it via `<use>` in the footer.
- **`site/src/pages/agents.md.ts`**: Serves `docs/agent-setup.md` byte-for-byte as Markdown at
  `https://heyghost.app/agents.md`.
- **`site/src/pages/llms.txt.ts`**: Serves a concise plain-text summary at `/llms.txt` pointing
  coding agents and LLMs to `https://heyghost.app/agents.md` and the repo docs.
- **`site/src/pages/favicon.svg.ts`**: Emits Ghost's 16 px SVG mark at build time.
- **`site/src/agent-prompt.txt`**: The copyable coding-agent setup prompt rendered directly on
  the home page under `#install`.
- **`site/public/`**: Static assets copied unchanged into `site/dist/`:
  - `CNAME` (`heyghost.app`), `robots.txt`
  - `favicon.ico`, `apple-touch-icon.png`
  - `og.jpg` (1200×630 dark-mode Open Graph card, < 80 KB)
  - `media/dictation-bubble.webp` (hero screenshot of the floating dictation bubble, copied
    from `docs/screenshots/dictation-bubble.webp`)
  - `oauth/client.json` (published at `https://heyghost.app/oauth/client.json`)

Nothing on the site fetches third-party resources, sets cookies, runs analytics, or ships
client-side scripts. Every release link points to `releases/latest` (never a versioned asset
filename).

## Local Commands

`site` is a member of the pnpm workspace (`@ghost/site`) with its own scripts so root
`pnpm build` / `pnpm test` stay focused on the desktop app:

```bash
pnpm --filter @ghost/site dev          # http://localhost:4321
pnpm --filter @ghost/site site:check   # TypeScript typecheck
pnpm --filter @ghost/site site:build   # builds static output into site/dist/
pnpm --filter @ghost/site site:verify  # checks public/, /agents.md, /llms.txt, zero <script>, and repo links
pnpm --filter @ghost/site site:budget  # enforces first-paint and image weight ceilings
```

## Verification & Budget

- **`site/scripts/verify-agents.mjs`** (`site:verify`): verifies every file in `site/public/`
  ships unchanged in `site/dist/`, `dist/agents.md` equals `docs/agent-setup.md` byte-for-byte,
  `dist/llms.txt` links to `https://heyghost.app/agents.md`, the home page includes
  `site/src/agent-prompt.txt`, carries zero `<script>` tags, has no stale references or
  versioned release download URLs, and every `github.com/heka-vault/ghost/blob/main/...` link
  exists in the repository.
- **`site/scripts/budget.mjs`** (`site:budget`): fails the build if:
  - First paint (HTML + CSS + preloaded font + local hero images, gzip level 9 for text and raw
    bytes for binary assets) exceeds **140 KB**
  - Any `<script>` tag appears on the home page
  - Any local media image or `/og.jpg` is missing or exceeds **80 KB**

## Deploying

`.github/workflows/site.yml` runs `site:check`, `site:build`, `site:verify`, and `site:budget`
on pull requests and pushes to `main` touching `site/`, `packages/ui/`, `docs/screenshots/`, or
`docs/agent-setup.md`. Pushes to `main` (and manual `workflow_dispatch` runs on `main`) deploy
`site/dist` to GitHub Pages via `actions/deploy-pages`.
