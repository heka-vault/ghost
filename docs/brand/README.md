# The Brand's Files

Generated from the single geometric drawing in `packages/ui/src/mark.ts`
([docs/design-system.md](../design-system.md#the-mark)) by `make marks`
(`node packages/ui/scripts/marks.mjs desktop` and `site`). Edit the drawing and re-run the
script rather than hand-editing the raster exports.

| File | Purpose |
|---|---|
| `lockup-dark.png`, `lockup-light.png` | README header: Wisp chip and "Ghost" in Inter 800, paired via `<picture>` for GitHub dark and light themes (112 px rendered at 56 px). |
| `avatar-512.png` | GitHub organisation avatar and source mark for the social card: full-bleed 512 px mark with segmented tick ring on `#05060a`. |

Site assets under `site/public/`:

- `favicon.ico` (16, 32, 48 px) and `apple-touch-icon.png` (180 px, full bleed)
- `og.jpg` (1200×630 dark-mode Open Graph card for Ghost local Linux dictation)
- `site/src/pages/favicon.svg.ts` emits the 16 px SVG favicon at build time
