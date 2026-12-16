#!/usr/bin/env node
/**
 * The page's weight, after `site:build`: pnpm --dir site site:budget
 *
 * Deterministic and failing past its ceiling (gzip level 9 for text; images, fonts and video as
 * they are):
 * - the first paint: the home page's HTML, its stylesheets, the preloaded font and the poster;
 * - each encoding of the recording, which loads only when the visitor presses play
 *   (`preload="none"`, checked here).
 */
import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const LIMITS = { firstPaintKB: 140, videoKB: 600 };

let failed = 0;
const check = (ok, what) => {
  console.log(`  ${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failed++;
};
const kb = (n) => (n / 1024).toFixed(1);
const file = (url) => join(dist, url.replace(/^\//, "").replace(/(^|\/)$/, "$1index.html"));
const binary = /\.(webp|png|jpe?g|woff2?|ico|webm|mp4)$/;
const size = (url) => {
  const f = file(url);
  if (!existsSync(f)) throw new Error(`missing in dist: ${url}`);
  return binary.test(f) ? statSync(f).size : gzipSync(readFileSync(f), { level: 9 }).length;
};

const html = readFileSync(file("/"), "utf8");
const css = [...html.matchAll(/<link[^>]+rel="stylesheet"[^>]+href="([^"]+)"/g)].map((m) => m[1]);
const fonts = [...html.matchAll(/<link[^>]+rel="preload"[^>]+href="([^"]+)"/g)].map((m) => m[1]);
const poster = html.match(/poster="([^"]+)"/)?.[1];
const first = ["/", ...css, ...fonts, ...(poster ? [poster] : [])];
const total = first.reduce((n, u) => n + size(u), 0);
console.log("site:budget");
check(total <= LIMITS.firstPaintKB * 1024, `first paint ${kb(total)} KB of ${LIMITS.firstPaintKB} KB (${first.length} files)`);
check(!/<script\b/i.test(html), "no script on the home page");
check(/<video[^>]*preload="none"/.test(html), "the recording loads only when played");
for (const m of html.matchAll(/<source src="([^"]+)"/g)) {
  const n = size(m[1]);
  check(n <= LIMITS.videoKB * 1024, `${m[1]} ${kb(n)} KB of ${LIMITS.videoKB} KB`);
}
if (failed) process.exit(1);
