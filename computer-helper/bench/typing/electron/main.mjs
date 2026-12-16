// Opt-in Electron host for the typing bench.
// Uses a throwaway profile in a temp folder: no user windows, sessions or accounts.

import { app, BrowserWindow } from "electron";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const profile = mkdtempSync(path.join(tmpdir(), "ucu-bench-profile-"));
app.setPath("userData", profile);
app.commandLine.appendSwitch("disable-features", "MediaRouter");
app.commandLine.appendSwitch("force-renderer-accessibility");

const url = process.argv[2] ?? "http://127.0.0.1:0/";

app.whenReady().then(async () => {
  // Must run after ready, and only then: Chromium only builds an accessibility
  // tree on request, so without it the window has a title but no fields.
  app.setAccessibilitySupportEnabled(true);
  const win = new BrowserWindow({
    width: 760,
    height: 820,
    show: true,
    title: "UCU typing bench (Electron)",
    webPreferences: { contextIsolation: true, nodeIntegration: false, spellcheck: false },
  });
  await win.loadURL(url);
  win.focus();
  console.log(`ready ${profile}`);
});

app.on("window-all-closed", () => app.quit());
