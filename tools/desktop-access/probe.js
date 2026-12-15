// Observations in the disposable page. The runner checks them before continuing.
const start = performance.now();
const events = [];
const elapsed = () => Math.round((performance.now() - start) * 10) / 10;
for (const type of ["focusin", "focusout", "click", "input"]) {
  document.addEventListener(type, event => {
    events.push({ type, target: event.target.id, elapsed_ms: elapsed() });
  }, true);
}

let target = byId("draft");
function selectDraft() {
  target = byId("draft");
  target.focus();
  getSelection().collapse(target.firstChild, 5);
}

function state() {
  const draft = byId("draft");
  const selection = getSelection();
  const active = document.activeElement;
  return {
    elapsed_ms: elapsed(),
    events: events.splice(0),
    focus: document.hasFocus() ? (active.id || active.localName) : null,
    draft: draft.innerText,
    note: byId("note").value,
    same_target: target === draft,
    detached: !target.isConnected,
    ready: document.hasFocus() && target === draft && target.isConnected && target.matches(":focus") &&
      target.isContentEditable && !dialog.open && selection.isCollapsed &&
      selection.anchorNode === target.firstChild && selection.anchorOffset === 5,
    modal: dialog.matches(":modal"),
    saves: [...document.querySelectorAll("button")].filter(
      b => b.checkVisibility() && b.innerText === "Save draft"
    ).length,
    status: statusLine.value,
    requests: endpoint.requests.slice(),
    receipts: endpoint.receipts,
  };
}

function readWarning() {
  const canvas = byId("pixels");
  if (!canvas) {
    return {
      text: warning.innerText,
      marked: getComputedStyle(warning).backgroundColor === "rgb(255, 255, 0)",
    };
  }
  const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
  let ink = 0;
  for (let i = 0; i < pixels.length; i += 4) {
    if (pixels[i] === 0 && pixels[i + 3] > 0) ink++;
  }
  return {
    ink_pixels: ink,
    marked: pixels[0] === 255 && pixels[1] === 255 && pixels[2] === 0 && pixels[3] === 255,
  };
}
