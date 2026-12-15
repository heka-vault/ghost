// Synthetic Electron oracle. Input arrives through the desktop seat.
const {app, BrowserWindow, session} = require('electron');
const fs = require('node:fs');
let window;
app.whenReady().then(async () => {
    session.defaultSession.webRequest.onBeforeRequest((details, answer) =>
        answer({cancel: !details.url.startsWith('data:')}));
    window = new BrowserWindow({width: 600, height: 400});
    await window.loadURL('data:text/html,<input autofocus>');
    window.focus();
    setInterval(async () => {
        const state = await window.webContents.executeJavaScript(
            '[document.hasFocus(), document.querySelector("input").value]');
        fs.writeFileSync('oracle', JSON.stringify(state));
    }, 50);
});
