#!/usr/bin/env node
/**
 * Weight budget check after `site:build`: `pnpm --filter @ghost/site site:budget`
 *
 * Deterministic and failing past its ceiling (gzip level 9 for text; images and fonts as served):
 * - First paint: home HTML + stylesheets + preloaded fonts + local hero images <= 140 KB
 * - Zero <script> tags on the home page
 * - Every referenced local media image exists in dist/ and is lean (<= 80 KB)
 * - Open Graph card /og.jpg exists in dist/ and is <= 80 KB
 */
import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const LIMITS = { firstPaintKB: 140, mediaImageKB: 80, ogImageKB: 80 };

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
const imgs = [...html.matchAll(/<img[^>]+src="(\/[^"]+)"/g)].map((m) => m[1]);
const first = [...new Set(["/", ...css, ...fonts, ...imgs])];
const total = first.reduce((n, u) => n + size(u), 0);

console.log("site:budget");
check(total <= LIMITS.firstPaintKB * 1024, `first paint ${kb(total)} KB of ${LIMITS.firstPaintKB} KB (${first.length} files: ${first.join(", ")})`);
check(!/<script\b/i.test(html), "zero <script> tags on the home page");
check(imgs.length > 0, `hero references ${imgs.length} local image(s)`);
for (const img of new Set(imgs)) {
  const n = size(img);
  check(n <= LIMITS.mediaImageKB * 1024, `${img} ${kb(n)} KB of ${LIMITS.mediaImageKB} KB`);
}
const ogSize = size("/og.jpg");
check(ogSize <= LIMITS.ogImageKB * 1024, `/og.jpg ${kb(ogSize)} KB of ${LIMITS.ogImageKB} KB`);

if (failed) process.exit(1);
