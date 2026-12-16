"use strict";
// The page half of the T3 stand-in. Every event goes to the launcher's log
// as one "lab:" console line, so the proof checks outcomes in the fixture's
// own log: edits by kind of input, sends, receipts, sidebar and threads.

const composer = document.getElementById("composer");
const status = document.getElementById("receipt");
const title = document.getElementById("title");
const sidebar = document.getElementById("sidebar");
const drafts = { login: "", voice: "", notes: "" };
const sent = new Set();
let current = "login";
let revision = 1;
let receipts = 0;

function log(kind, detail = {}) {
  console.log("lab:" + JSON.stringify({ kind, thread: current, ...detail }));
}

composer.addEventListener("beforeinput", (e) => {
  // insertParagraph and insertLineBreak are Enter; text entry never sends one.
  log("input", { type: e.inputType, composing: e.isComposing });
});
composer.addEventListener("input", () => {
  revision += 1;
  drafts[current] = composer.innerText;
  log("text", { text: composer.innerText, revision });
});
composer.addEventListener("keydown", (e) => {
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
  log("send", { via, key, text, duplicate });
  if (!text || duplicate) return;
  sent.add(key);
  receipts += 1;
  composer.textContent = "";
  drafts[current] = "";
  revision += 1;
  status.textContent = `Receipts ${receipts}`;
  log("receipt", { key, receipts });
}

document.getElementById("send").addEventListener("click", () => send("button"));
document.getElementById("toggle").addEventListener("click", () => {
  sidebar.classList.toggle("open");
  log("sidebar", { open: sidebar.classList.contains("open") });
});
for (const b of sidebar.querySelectorAll("button")) {
  b.addEventListener("click", () => {
    if (b.dataset.thread === current) return;
    drafts[current] = composer.innerText;
    current = b.dataset.thread;
    title.textContent = b.textContent;
    composer.textContent = drafts[current];
    log("switch", { name: b.textContent });
    composer.focus();
  });
}
composer.addEventListener("focus", () => log("focus"));
window.addEventListener("load", () => {
  composer.focus();
  log("ready");
});
