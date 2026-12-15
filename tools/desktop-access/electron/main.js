"use strict";
// Electron main process for the composer lab. The launcher talks to it with
// one JSON object a line on stdin and stdout: {"id", "eval"} evaluates an
// expression in the page and answers {"id", "value"} or {"id", "error"}.
// No network, no DevTools port, no persistent profile.

const { app, BrowserWindow, session } = require("electron");
const path = require("node:path");
const readline = require("node:readline");

const mode = process.env.LAB_A11Y || "none";

function reply(message) {
  process.stdout.write(JSON.stringify(message) + "\n");
}

app.whenReady().then(async () => {
  session.defaultSession.webRequest.onBeforeRequest((details, done) => {
    done({ cancel: !details.url.startsWith("file://") });
  });
  if (mode === "api") app.setAccessibilitySupportEnabled(true);
  const window = new BrowserWindow({
    width: 900,
    height: 600,
    title: "Lab threads",
    webPreferences: { contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  await window.loadFile(path.join(__dirname, "composer.html"));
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
