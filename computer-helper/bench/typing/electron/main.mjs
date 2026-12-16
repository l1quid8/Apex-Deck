// The typing bench's host window. Started only by run.mjs, from a private copy
// of Electron with its own bundle ID, on a throwaway profile run.mjs made.
//
// It never takes the keyboard: the copy is an agent app (no Dock icon, never
// frontmost on launch) and the window is shown without being focused. It shows
// on whichever desktop is in front, a full-screen app's included, because the
// helper can only read a window that is on the screen. It leaves when run.mjs
// does, however run.mjs ends.

import { app, BrowserWindow, screen } from "electron";

const [url, profile] = process.argv.slice(2);
if (!url || !profile) {
  console.error("usage: main.mjs <fixture-url> <profile-dir>");
  app.exit(2);
}
app.setPath("userData", profile);
app.commandLine.appendSwitch("disable-features", "MediaRouter");

// run.mjs holds the other end of stdin. When it goes away for any reason,
// a kill included, the pipe closes and so does this window.
process.stdin.on("end", () => app.exit(0));
process.stdin.on("error", () => app.exit(0));
process.stdin.resume();

app.whenReady().then(async () => {
  const width = 400;
  const area = screen.getPrimaryDisplay().workArea;
  const win = new BrowserWindow({
    width,
    height: 400,
    useContentSize: true,
    show: false,
    webPreferences: { contextIsolation: true, nodeIntegration: false, spellcheck: false },
  });
  // Opened while a full-screen app is in front, an ordinary window lands on another
  // desktop, where the helper cannot see it. This one follows the desktop in front.
  win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
  await win.loadURL(url);
  // Fit the window to its page, so every field is on screen. The helper will not
  // click a field it cannot see, and a field below the fold would fail every trial.
  const page = await win.webContents.executeJavaScript("document.documentElement.scrollHeight");
  win.setContentSize(width, Math.min(Math.ceil(page), area.height - 96));
  // Out of the way, in the bottom right corner.
  const [outerWidth, outerHeight] = win.getSize();
  win.setPosition(area.x + area.width - outerWidth - 24, area.y + area.height - outerHeight - 24);
  win.showInactive();
  console.log("ready");
});

// Closing the window by hand is a fine way to stop the run; say so on the way out.
app.on("window-all-closed", () => {
  console.log("closed");
  app.exit(0);
});
