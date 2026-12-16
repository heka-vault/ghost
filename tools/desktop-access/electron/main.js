"use strict";
// Electron main process for the composer lab. The launcher talks to it with
// one JSON object a line on stdin and stdout: {"id", "eval"} evaluates an
// expression in the page and answers {"id", "value"} or {"id", "error"}.
// No network, no DevTools port, no persistent profile.

const { app, BrowserWindow, session } = require("electron");
const path = require("node:path");
const readline = require("node:readline");

const mode = process.env.LAB_A11Y || "none";
// threads.html is the T3 stand-in; its page events go to LAB_LOG, one JSON
// object a line, so a check reads the fixture's own log.
const page = process.env.LAB_PAGE || "composer.html";
const logFile = process.env.LAB_LOG;
const stateFile = process.env.LAB_STATE;
const windowTitle = process.env.LAB_TITLE || "Lab threads";
if (process.env.LAB_APP_NAME) {
  app.setName(process.env.LAB_APP_NAME);
}
if (process.env.LAB_DESKTOP_NAME && typeof app.setDesktopName === "function") {
  app.setDesktopName(process.env.LAB_DESKTOP_NAME);
}

function reply(message) {
  process.stdout.write(JSON.stringify(message) + "\n");
}

app.whenReady().then(async () => {
  session.defaultSession.webRequest.onBeforeRequest((details, done) => {
    done({ cancel: !details.url.startsWith("file://") });
  });
  if (mode === "api") app.setAccessibilitySupportEnabled(true);
  const window = new BrowserWindow({
    width: Number(process.env.LAB_WIDTH) || 900,
    height: Number(process.env.LAB_HEIGHT) || 600,
    title: windowTitle,
    webPreferences: { contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  if (process.env.LAB_TITLE) {
    window.on("page-title-updated", (event) => {
      event.preventDefault();
      window.setTitle(windowTitle);
    });
  }
  if (logFile || stateFile) {
    const fs = require("node:fs");
    window.webContents.on("console-message", (event, _level, legacy) => {
      const message = typeof event.message === "string" ? event.message : legacy;
      if (typeof message !== "string") return;
      if (logFile && message.startsWith("lab:")) {
        fs.appendFileSync(logFile, message.slice(4) + "\n");
      } else if (stateFile && message.startsWith("lab-state:")) {
        const tmp = `${stateFile}.tmp`;
        fs.writeFileSync(tmp, message.slice(10) + "\n");
        fs.renameSync(tmp, stateFile);
      }
    });
  }
  await window.loadFile(path.join(__dirname, page));
  window.focus();
  window.webContents.focus();
  reply({
    ready: true,
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    accessibility: app.isAccessibilitySupportEnabled(),
  });
  const input = readline.createInterface({ input: process.stdin });
  input.on("line", async (line) => {
    let request;
    try {
      request = JSON.parse(line);
    } catch {
      return reply({ error: "invalid" });
    }
    try {
      const value =
        request.eval === "@accessibility"
          ? app.isAccessibilitySupportEnabled()
          : await window.webContents.executeJavaScript(request.eval, true);
      reply({ id: request.id, value });
    } catch (e) {
      reply({ id: request.id, error: String(e) });
    }
  });
  input.on("close", () => app.quit());
});

app.on("window-all-closed", () => app.quit());
