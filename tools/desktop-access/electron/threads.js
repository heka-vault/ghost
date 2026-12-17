"use strict";
// The page half of the T3 stand-in. Every event goes to the launcher's log
// as one "lab:" console line, so the proof checks outcomes in the fixture's
// own log: edits by kind of input, sends, receipts, sidebar and threads.

const composer = document.getElementById("composer");
const status = document.getElementById("receipt");
const title = document.getElementById("title");
const sidebar = document.getElementById("sidebar");
const drafts = { login: "", voice: "", notes: "" };
const projects = { login: "Default", voice: "Default", notes: "Default" };
const titles = { login: "Fix login", voice: "Voice refactor", notes: "Release notes" };
const sent = new Set();
let current = "login";
let revision = 1;
let receipts = 0;
let newThreads = 0;
let inserts = 0;
let enterKeys = 0;
let sends = 0;
let emptySends = 0;
let duplicateSends = 0;
let lastSentText = "";
let lastSentVia = "";
let lastSentThread = "";
let composerFocused = false;
let ready = false;
const draftHistory = [];
let liveGrowthSteps = 0;
let liveCommittedOnce = true;
let livePreedit = "";

function normWords(text) {
  return (text || "")
    .toLowerCase()
    .replace(/[^a-z0-9']+/g, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
}

function hasDuplicatePassage(text) {
  if (!text || !text.trim()) return false;
  const sentences = text
    .split(/[.!?\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  const seenSentences = new Set();
  for (const sent of sentences) {
    const sw = normWords(sent);
    if (sw.length >= 3) {
      const key = sw.join(" ");
      if (seenSentences.has(key)) return true;
      seenSentences.add(key);
    }
  }
  const words = normWords(text);
  const n = words.length;
  for (let k = 2; k <= Math.floor(n / 2); k += 1) {
    for (let i = 0; i <= n - 2 * k; i += 1) {
      if (
        words.slice(i, i + k).join(" ") ===
        words.slice(i + k, i + 2 * k).join(" ")
      ) {
        return true;
      }
    }
  }
  if (n >= 8) {
    const seen4 = new Set();
    for (let i = 0; i <= n - 4; i += 1) {
      const key = words.slice(i, i + 4).join(" ");
      if (seen4.has(key)) return true;
      seen4.add(key);
    }
  }
  return false;
}

function emitState() {
  console.log(
    "lab-state:" +
      JSON.stringify({
        ready,
        open: true,
        focused_window: "t3",
        windows_open: { t3: true },
        window_geometry: { t3: { visible: true, title: document.title } },
        window_title: document.title,
        current_thread: current,
        active_thread: titles[current] || title.textContent,
        project: projects[current] || "Default",
        new_threads: newThreads,
        composer_focused: composerFocused,
        draft: composer.innerText,
        drafts: { ...drafts },
        draft_history: draftHistory.slice(-32),
        live_preedit: livePreedit,
        live_growth_steps: liveGrowthSteps,
        live_committed_once: liveCommittedOnce,
        inserts,
        enter_keys: enterKeys,
        sends,
        empty_sends: emptySends,
        duplicate_sends: duplicateSends,
        receipts,
        last_sent_text: lastSentText,
        last_sent_via: lastSentVia,
        last_sent_thread: lastSentThread,
        sidebar_open: sidebar.classList.contains("open"),
      })
  );
}

function log(kind, detail = {}) {
  console.log("lab:" + JSON.stringify({ kind, thread: current, ...detail }));
  emitState();
}

composer.addEventListener("beforeinput", (e) => {
  // insertParagraph and insertLineBreak are Enter; text entry never sends one.
  if (e.inputType === "insertParagraph" || e.inputType === "insertLineBreak") {
    enterKeys += 1;
  }
  log("input", { type: e.inputType, composing: e.isComposing });
});
composer.addEventListener("compositionstart", (e) => {
  const pre = e.data || "";
  if (pre && pre !== livePreedit) {
    liveGrowthSteps += 1;
  }
  livePreedit = pre;
  log("preedit", { preedit: pre, live_growth_steps: liveGrowthSteps });
});
composer.addEventListener("compositionupdate", (e) => {
  const pre = e.data || "";
  if (pre && pre !== livePreedit) {
    liveGrowthSteps += 1;
  }
  livePreedit = pre;
  log("preedit", { preedit: pre, live_growth_steps: liveGrowthSteps });
});
composer.addEventListener("compositionend", () => {
  livePreedit = "";
  emitState();
});
composer.addEventListener("input", () => {
  const prev = drafts[current] || "";
  const next = composer.innerText;
  revision += 1;
  inserts += 1;
  drafts[current] = next;
  if (next !== prev) {
    draftHistory.push(next);
    if (draftHistory.length > 64) draftHistory.shift();
    if (next.length > prev.length) {
      liveGrowthSteps += 1;
    }
    liveCommittedOnce = !hasDuplicatePassage(next);
  }
  log("text", { text: next, revision, inserts, live_growth_steps: liveGrowthSteps });
});
composer.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    enterKeys += 1;
  }
  log("key", { key: e.key });
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    send("enter");
  }
});

// The mock endpoint: one receipt per idempotency key.
function send(via) {
  const text = composer.innerText.trim();
  const key = `${current}:${revision}`;
  const duplicate = sent.has(key);
  sends += 1;
  if (!text) emptySends += 1;
  if (duplicate) duplicateSends += 1;
  log("send", { via, key, text, duplicate });
  if (!text || duplicate) return;
  sent.add(key);
  receipts += 1;
  lastSentText = text;
  lastSentVia = via;
  lastSentThread = current;
  composer.textContent = "";
  drafts[current] = "";
  revision += 1;
  status.textContent = `Receipts ${receipts}`;
  log("receipt", { key, receipts });
}

function attachThreadButton(b) {
  b.addEventListener("click", () => {
    if (b.dataset.thread === current) return;
    drafts[current] = composer.innerText;
    current = b.dataset.thread;
    title.textContent = b.textContent;
    composer.textContent = drafts[current] || "";
    log("switch", { name: b.textContent });
    composer.focus();
  });
}

document.getElementById("send").addEventListener("click", () => send("button"));
document.getElementById("toggle").addEventListener("click", () => {
  sidebar.classList.toggle("open");
  log("sidebar", { open: sidebar.classList.contains("open") });
});
document.getElementById("new-ghost").addEventListener("click", () => {
  newThreads += 1;
  const id = `ghost-${newThreads}`;
  const label = `Ghost thread ${newThreads}`;
  drafts[current] = composer.innerText;
  drafts[id] = "";
  projects[id] = "Ghost";
  titles[id] = label;
  current = id;
  title.textContent = label;
  composer.textContent = "";
  const btn = document.createElement("button");
  btn.dataset.thread = id;
  btn.textContent = label;
  attachThreadButton(btn);
  sidebar.appendChild(btn);
  composer.focus();
  composerFocused = document.activeElement === composer;
  log("new_thread", { project: "Ghost", name: label });
});
for (const b of sidebar.querySelectorAll("button")) {
  attachThreadButton(b);
}
composer.addEventListener("focus", () => {
  composerFocused = true;
  log("focus");
});
composer.addEventListener("blur", () => {
  composerFocused = false;
  emitState();
});
window.addEventListener("load", () => {
  ready = true;
  composer.focus();
  composerFocused = document.activeElement === composer;
  log("ready");
});
