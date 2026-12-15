"use strict";
// A model-backed composer in the shape of T3's Tiptap/ProseMirror editor:
// the document lives in a model, every DOM change is read back into it and
// the DOM is rendered again. A mention is one atomic, non-editable node.
// Enter sends, as in T3. Send reaches an in-memory endpoint only.

const OBJECT = "￼";
const composer = document.getElementById("composer");
const lines = document.getElementById("lines");
const plain = document.getElementById("plain");
const status = document.getElementById("receipt");
const start = performance.now();
const events = [];
const requests = [];
let receipts = 0;
let hold = false;
let releases = [];
let rendering = false;

function initial() {
  return [{ text: "Meet on Tuesday. " }, { mention: "notes.md" }];
}

const threads = {
  a: { segments: initial(), revision: 1 },
  b: { segments: initial(), revision: 1 },
};
let current = "a";

function log(kind, detail = {}) {
  events.push({ kind, ...detail, elapsed_ms: Math.round(performance.now() - start) });
  if (events.length > 400) events.shift();
}

// Offsets count Unicode scalars, a mention counts one, as AT-SPI does.
function units(segments) {
  const out = [];
  for (const s of segments) {
    if (s.mention !== undefined) out.push({ mention: s.mention });
    else for (const c of s.text) out.push(c);
  }
  return out;
}

function pack(list) {
  const out = [];
  for (const u of list) {
    if (typeof u !== "string") out.push({ mention: u.mention });
    else if (out.length && out[out.length - 1].text !== undefined) out[out.length - 1].text += u;
    else out.push({ text: u });
  }
  return out;
}

function plainText(segments) {
  return segments.map((s) => (s.mention !== undefined ? OBJECT : s.text)).join("");
}

function render(caret) {
  rendering = true;
  const p = document.createElement("p");
  p.style.margin = "0";
  for (const s of threads[current].segments) {
    if (s.mention !== undefined) {
      const chip = document.createElement("span");
      chip.className = "mention";
      chip.contentEditable = "false";
      chip.dataset.mention = s.mention;
      chip.textContent = "@" + s.mention;
      p.append(chip);
    } else {
      p.append(document.createTextNode(s.text));
    }
  }
  if (!p.childNodes.length) p.append(document.createElement("br"));
  composer.replaceChildren(p);
  observer.takeRecords();
  rendering = false;
  if (caret !== undefined && document.activeElement === composer) place(caret, caret);
}

function scalars(text, utf16) {
  return [...text.slice(0, utf16)].length;
}

function offsetOf(node, offset) {
  const p = composer.firstChild;
  if (!p) return 0;
  let total = 0;
  for (const child of p.childNodes) {
    if (child === node || child.contains(node)) {
      if (child.nodeType === Node.TEXT_NODE) return total + scalars(child.data, offset);
      return total + (offset > 0 ? 1 : 0);
    }
    total += child.nodeType === Node.TEXT_NODE ? [...child.data].length : child.dataset?.mention ? 1 : 0;
  }
  if (node === p || node === composer) {
    let t = 0;
    for (const child of [...p.childNodes].slice(0, offset)) {
      t += child.nodeType === Node.TEXT_NODE ? [...child.data].length : child.dataset?.mention ? 1 : 0;
    }
    return t;
  }
  return total;
}

function locate(target) {
  const p = composer.firstChild;
  let left = target;
  for (const [i, child] of [...p.childNodes].entries()) {
    if (child.nodeType === Node.TEXT_NODE) {
      const chars = [...child.data];
      if (left <= chars.length) return [child, chars.slice(0, left).join("").length];
      left -= chars.length;
    } else if (child.dataset?.mention) {
      if (left === 0) return [p, i];
      left -= 1;
    }
  }
  return [p, p.childNodes.length];
}

function place(anchor, focus) {
  const selection = getSelection();
  const [an, ao] = locate(anchor);
  const [fn, fo] = locate(focus);
  selection.setBaseAndExtent(an, ao, fn, fo);
}

function selectionRange() {
  const selection = getSelection();
  if (!selection.rangeCount || !composer.contains(selection.anchorNode)) return null;
  const a = offsetOf(selection.anchorNode, selection.anchorOffset);
  const f = offsetOf(selection.focusNode, selection.focusOffset);
  return [Math.min(a, f), Math.max(a, f)];
}

function apply(from, to, text, via) {
  const thread = threads[current];
  const list = units(thread.segments);
  list.splice(from, to - from, ...[...text]);
  thread.segments = pack(list);
  thread.revision += 1;
  log("edit", { via, thread: current, revision: thread.revision, from, to, inserted: text.length });
  render(from + [...text].length);
}

composer.addEventListener("beforeinput", (e) => {
  const range = e.getTargetRanges()[0];
  let from, to;
  if (range) {
    from = offsetOf(range.startContainer, range.startOffset);
    to = offsetOf(range.endContainer, range.endOffset);
  } else {
    [from, to] = selectionRange() ?? [0, 0];
  }
  log("beforeinput", { type: e.inputType });
  e.preventDefault();
  switch (e.inputType) {
    case "insertText":
    case "insertReplacementText":
    case "insertFromPaste":
    case "insertFromDrop":
      return apply(from, to, e.data ?? e.dataTransfer?.getData("text/plain") ?? "", "beforeinput");
    case "insertParagraph":
    case "insertLineBreak":
      return apply(from, to, "\n", "beforeinput");
    case "deleteContentBackward":
      return apply(from === to ? Math.max(0, from - 1) : from, to, "", "beforeinput");
    case "deleteContentForward":
      return apply(from, from === to ? to + 1 : to, "", "beforeinput");
    case "deleteByCut":
    case "deleteContent":
      return apply(from, to, "", "beforeinput");
    default:
      log("ignored", { type: e.inputType });
  }
});

// ProseMirror's DOMObserver: anything that changed the DOM without a
// beforeinput is parsed back into the model and rendered again.
const observer = new MutationObserver(() => {
  if (rendering) return;
  const p = composer.querySelector("p") ?? composer;
  const read = [];
  for (const child of p.childNodes) {
    if (child.nodeType === Node.TEXT_NODE) read.push({ text: child.data });
    else if (child.dataset?.mention) read.push({ mention: child.dataset.mention });
    else if (child.nodeName !== "BR") read.push({ text: child.textContent });
  }
  const caret = selectionRange()?.[1];
  const thread = threads[current];
  thread.segments = pack(units(read));
  thread.revision += 1;
  log("edit", { via: "mutation", thread: current, revision: thread.revision });
  render(caret);
});
observer.observe(composer, { subtree: true, childList: true, characterData: true });

composer.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    log("enter");
    send("enter");
  }
});

for (const el of [composer, plain, lines]) {
  el.addEventListener("focus", () => log("focus", { id: el.id }));
}
document.addEventListener("selectionchange", () => {
  if (document.activeElement === composer) log("selection", { range: selectionRange() });
});

function switchThread(id) {
  if (!threads[id] || id === current) return false;
  current = id;
  for (const b of document.querySelectorAll("nav button")) {
    b.toggleAttribute("aria-current", b.dataset.thread === id);
    if (b.dataset.thread === id) b.setAttribute("aria-current", "page");
  }
  log("switch", { thread: id });
  render(0);
  return true;
}

for (const b of document.querySelectorAll("nav button")) {
  b.addEventListener("click", () => switchThread(b.dataset.thread));
}

// The mock endpoint: one receipt per idempotency key, however late it is.
function send(via) {
  const thread = threads[current];
  const text = plainText(thread.segments);
  const key = `${current}:${thread.revision}`;
  const duplicate = requests.some((r) => r.key === key);
  requests.push({ key, thread: current, revision: thread.revision, text, via, duplicate });
  log("send", { via, key, duplicate });
  if (duplicate) return;
  thread.segments = [];
  thread.revision += 1;
  render(0);
  const deliver = () => {
    receipts += 1;
    status.textContent = `Receipts ${receipts}`;
    log("receipt", { key });
  };
  if (hold) releases.push(deliver);
  else queueMicrotask(deliver);
  status.textContent = hold ? "Sending" : status.textContent;
}
document.getElementById("send").addEventListener("click", () => send("button"));

window.lab = {
  state: () => ({
    thread: current,
    revision: threads[current].revision,
    text: plainText(threads[current].segments),
    other: plainText(threads[current === "a" ? "b" : "a"].segments),
    plain: plain.value,
    lines: lines.innerText,
    selection: selectionRange(),
    focus: document.activeElement?.id || null,
    requests,
    receipts,
    events: events.splice(0),
  }),
  switchThread,
  focusComposer: (caret) => {
    composer.focus();
    place(caret, caret);
    return selectionRange();
  },
  select: (a, b) => (place(a, b), selectionRange()),
  hold: (value) => (hold = value),
  release: () => {
    const pending = releases;
    releases = [];
    pending.forEach((f) => f());
    return pending.length;
  },
};

render();
