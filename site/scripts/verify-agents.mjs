#!/usr/bin/env node
/**
 * After a build: the site says what the repository says and keeps what others depend on.
 * - /oauth/client.json is public/oauth/client.json byte for byte, at the same address: Ghost's
 *   OAuth client metadata document (signin_clients.rs reads the same file), which connected apps
 *   fetch from https://heyghost.app/oauth/client.json. Everything else in public/ ships too.
 * - /agents.md is docs/agent-setup.md byte for byte and /llms.txt points at it
 *   (tools/tests/test_agent_setup.py holds the README's copy of the prompt to src/agent-prompt.txt).
 * - The home page works without script: it has no <script>, a status section with its three
 *   parts, a text description of the recording, and every benchmark it cites exists.
 * - No link names a release's file: a file's address carries a version and breaks at every release.
 * Run by `pnpm --dir site site:verify` and by the site workflow after the build.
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

// Everything in public/ is published at the same path, unchanged (oauth/client.json above all).
const walk = (dir) => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));
for (const src of walk(pub)) {
  const rel = relative(pub, src);
  const out = join(dist, rel);
  if (!existsSync(out)) problems.push(`dist/${rel} is missing: public/${rel} must be published at the same path`);
  else if (!readFileSync(out).equals(readFileSync(src))) problems.push(`dist/${rel} differs from public/${rel}`);
}
if (!existsSync(join(pub, "oauth/client.json"))) problems.push("public/oauth/client.json is gone: connected apps depend on it");
else JSON.parse(readFileSync(join(pub, "oauth/client.json"), "utf8"));

const guide = readFileSync(join(repo, "docs/agent-setup.md"), "utf8");
if (read(`${dist}agents.md`) !== guide) problems.push("dist/agents.md is not docs/agent-setup.md");
const llms = read(`${dist}llms.txt`);
if (!llms.includes("https://heyghost.app/agents.md")) problems.push("dist/llms.txt does not point at /agents.md");

const home = read(`${dist}index.html`);
if (/<script\b/i.test(home)) problems.push("the home page carries a <script>: its content must not need one");
for (const part of ["Works today", "In progress", "Planned"]) {
  if (!home.includes(part)) problems.push(`the status section has no "${part}" part`);
}
if (!home.includes("<track") || !home.includes("What happens in the recording")) problems.push("the recording lost its captions or its text description");
for (const m of home.matchAll(/blob\/main\/(docs\/benchmarks\/[^"#]+\.md)/g)) {
  if (!existsSync(join(repo, m[1]))) problems.push(`the home page cites ${m[1]}, which does not exist`);
}
for (const page of [home, llms]) {
  const file = page.match(/releases\/(?:latest\/)?download\/[^"\s)]*/);
  if (file) problems.push(`a link names a release's file (${file[0]}): link the latest release's page instead`);
}

if (problems.length) {
  for (const p of problems) console.error(`site:verify: ${p}`);
  process.exit(1);
}
console.log("site:verify: public/ published unchanged (oauth/client.json included), /agents.md and /llms.txt match, the page needs no script");
