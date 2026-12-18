# Ghost Design System

Visual and interaction contract for Ghost's desktop companion (`apps/desktop`), floating
dictation bubble (`apps/desktop/src/floating/`), shared brand primitives (`packages/ui`), and
public site (`site/`).

## Principles

1. **Dictation first, window second.** Ghost lives quietly in your system tray and surfaces
   only as a click-through floating bubble while you speak. The companion window stays calm,
   compact, and focused on three tabs (`History`, `Words & Snippets`, `Settings`).
2. **Quiet surfaces, clear phase cues.** Neutral surfaces do the layout structure. Color
   signals live dictation phases consistently across the floating bubble, system tray, and
   website: **green** listens, **violet** writes/refines, and **cyan** finishes. Color never
   carries meaning alone.
3. **Hairlines, not nested boxes.** Group with spacing first, then a single hairline `Card`.
4. **Plain words.** Sentence case and explicit labels (e.g., `Dictation bubble: On / Off`,
   `Start at login: On / Off`). Technical identifiers appear only as secondary monospace detail.
5. **Both themes are first-class.** Every color token uses CSS `light-dark(LIGHT, DARK)` under
   `color-scheme: light dark`, following `prefers-color-scheme` with WCAG AA/AAA contrast.

## Files

```text
apps/desktop/src/
  ui/                  Design tokens, base CSS, and accessible UI primitives
    tokens.css         All color, spacing, radius, type, motion, and z-index tokens
    base.css           Reset, focus rings, scrollbars, typography utilities
    components.css     Primitive styles (g- prefix)
    index.ts           Single re-export of all UI primitives
    Brand.tsx          GhostChip, GhostMark, GhostGlyph
    Mascot.tsx         Animated Wisp mascot
    Button.tsx         Button, IconButton
    Choice.tsx         Checkbox, RadioGroup, Switch
    Controls.tsx       Input, Textarea, Select, SegmentedControl, Slider
    Dialog.tsx         Dialog, ConfirmDialog
    Display.tsx        Badge, Notice, EmptyState, Progress, Spinner, Kbd, Disclosure
    Field.tsx          Field (wires label, help, error, and aria-describedby)
    Menu.tsx           Keyboard-complete overflow menu
    Page.tsx           Page, PageHeader, Section, Card, ListRow
    SaveBar.tsx        Floating save/discard bar
    Tabs.tsx           Accessible tab bar with roving tabindex
    Toast.tsx          Transient confirmations
    Tooltip.tsx        Short icon/action tooltips
  screens/
    Companion.tsx      3-tab Flow Companion shell (History, Words & Snippets, Settings)
    HistoryTab.tsx     Searchable text-only History with Copy, inline Re-tidy, Delete
    WordsSnippetsTab.tsx  Personal dictionary (<= 200) and deterministic snippets (<= 200)
    SettingsTab.tsx    Dictation & Delivery, Microphone, Tidy & Per-App Styles, Privacy & App
    Onboarding.tsx     3-step Interactive Sandbox Onboarding
  floating/
    Floating.tsx       Click-through floating dictation bubble
    floating.css       Bubble layout, live mic meter, phase glow, active style pill
```

## Tokens & Contrast

All visual values live in `apps/desktop/src/ui/tokens.css`. Avoid raw hex values in screens.

- **Surfaces**: `--bg-app`, `--bg-canvas`, `--bg-surface`, `--bg-raised`, `--bg-sunken`.
- **Text**: `--text-1` (primary, AAA), `--text-2` (secondary, AAA), `--text-3` (meta/help, AA),
  `--text-disabled`.
- **Accent & Semantic**: `--accent` / `--accent-text` / `--accent-soft`, `--ok`, `--warn`,
  `--danger`, `--info`.
- **Dictation phases**:
  - Listening: `#4dffb8` (dark) / `#0a6b47` (light)
  - Writing / Tidying: `#b9a1ff` (dark) / `#5b3fc4` (light)
  - Done / Accent: `#5fe3ff` (dark) / `#00677f` (light)
- **Typography**: Self-hosted **Inter Variable** (`@fontsource-variable/inter`) for UI and
  **JetBrains Mono Variable** (`@fontsource-variable/jetbrains-mono`) for code, shortcuts,
  and identifiers.
- **Focus**: Consistent `:focus-visible` ring (`--focus-outline`, 3:1+ contrast in both themes).
  Every empty text `Field` includes an example placeholder rather than relying on border edge
  contrast alone.
- **Reduced motion**: `@media (prefers-reduced-motion: reduce)` disables transitions and
  ambient motion.

## The mark

Ghost's mark and live mascot (**Wisp**) share a single geometric source of truth in
`packages/ui/src/figure.ts`, `packages/ui/src/mark.ts`, and `packages/ui/src/wisp.ts`.

- **Silhouette**: Rounded head dome closing in a symmetric three-lobe hem (no side tail), two
  oval eyes cut cleanly against the fill, and subtle oval mitts (right mitt slightly raised at
  rest).
- **Tile**: Lit Wisp on the night ground (`#05060a`), cooling toward cyan (`#5fe3ff`) at the
  hem, with an optional segmented tick ring at larger sizes.
- **Still mark vs. live mascot**: The still mark (`markSvg`, `GhostMark`, favicons, app icons)
  always uses Wisp's calm neutral face (`WISP.rest`, no smile). The live `Mascot` component
  animates gently in the floating bubble and companion window.
- **System tray (3 states)**: `traySvg` renders three crisp tray states (`rest`, `listening` in
  `#4dffb8`, and `writing` in `#a98bff`), exported via `make marks` (`packages/ui/scripts/marks.mjs`).

## The size ladder

Every exported icon size is rendered at its own target pixels (`ladder()` in
`packages/ui/src/mark.ts`) rather than downscaling a single master:

| Size | Detail level |
|---|---|
| `16–24 px` | Plain hem silhouette, larger pixel-snapped eyes, no mitts, no tick ring |
| `32–96 px` | Body + mitts + soft inner bloom (from `48 px`), no tick ring |
| `128–512 px` | Full mark: body, mitts, bloom, horizon streak, and segmented tick ring (`72`–`120` ticks) |

Regenerate desktop icons, tray icons, and brand assets after editing `packages/ui/src/mark.ts`
with `make marks`.
