#!/usr/bin/env node
/**
 * Post-build verification for heyghost.app:
 * - Everything in public/ is published unchanged at the same path (including oauth/client.json
 *   and og.jpg).
 * - /agents.md matches docs/agent-setup.md byte for byte, and /llms.txt points to it.
 * - The home page carries zero <script> tags, includes the coding-agent prompt from
 *   src/agent-prompt.txt, has no stale links to deleted docs/benchmarks/ or docs/ghost-desktop-*,
 *   names no versioned release file URL (releases/(latest/)?download/...), and every repo doc
 *   link (blob/main/...) resolves to an existing file in this repository.
 *
 * Run by `pnpm --filter @ghost/site site:verify` and `.github/workflows/site.yml`.
 */
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const at = (p) => fileURLToPath(new URL(p, import.meta.url));
const dist = at("../dist/");
const pub = at("../public/");
const repo = at("../../");
const problems = [];
const read = (p) => (existsSync(p) ? readFileSync(p, "utf8") : (problems.push(`${p} is missing (build the site first)`), ""));

// Everything in public/ is published at the same path, unchanged.
const walk = (dir) => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));
for (const src of walk(pub)) {
  const rel = relative(pub, src);
  const out = join(dist, rel);
  if (!existsSync(out)) problems.push(`dist/${rel} is missing: public/${rel} must be published at the same path`);
  else if (!readFileSync(out).equals(readFileSync(src))) problems.push(`dist/${rel} differs from public/${rel}`);
}
if (!existsSync(join(pub, "oauth/client.json"))) problems.push("public/oauth/client.json is missing");
else JSON.parse(readFileSync(join(pub, "oauth/client.json"), "utf8"));

const guide = readFileSync(join(repo, "docs/agent-setup.md"), "utf8");
if (read(`${dist}agents.md`) !== guide) problems.push("dist/agents.md does not match docs/agent-setup.md byte for byte");
const llms = read(`${dist}llms.txt`);
if (!llms.includes("https://heyghost.app/agents.md")) problems.push("dist/llms.txt does not point at https://heyghost.app/agents.md");

const home = read(`${dist}index.html`);
if (/<script\b/i.test(home)) problems.push("the home page carries a <script>: its content must not need one");

const prompt = readFileSync(at("../src/agent-prompt.txt"), "utf8").trim();
if (!home.includes(prompt)) problems.push("the home page does not include the coding-agent prompt from src/agent-prompt.txt");

for (const stale of ["docs/benchmarks/", "docs/ghost-desktop-", "ghost-desktop.mp4", "ghost-desktop.webm", "og-desktop.jpg"]) {
  if (home.includes(stale)) problems.push(`the home page still references stale path ${stale}`);
}

for (const page of [home, llms]) {
  const file = page.match(/releases\/(?:latest\/)?download\/[^"\s)]*/);
  if (file) problems.push(`a link names a versioned release file (${file[0]}): link releases/latest instead`);

  for (const m of page.matchAll(/github\.com\/heka-vault\/ghost\/blob\/main\/([^"#\s)]+)/g)) {
    if (!existsSync(join(repo, m[1]))) problems.push(`broken repository link: ${m[1]} does not exist`);
  }
}

if (problems.length) {
  for (const p of problems) console.error(`site:verify: ${p}`);
  process.exit(1);
}
console.log("site:verify: public/ unchanged, /agents.md and /llms.txt match, zero <script>, all repo doc links valid");
