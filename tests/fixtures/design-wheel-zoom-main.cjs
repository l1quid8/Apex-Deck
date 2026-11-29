// Pinch (ctrl+wheel) and ⌘+scroll zoom the canvas around the pointer, both over
// an artboard (inside its sandboxed frames) and over empty canvas. Plain scroll
// must not zoom.
const { app, BrowserWindow } = require("electron");
const assert = require("node:assert/strict");
const delay = (ms) => new Promise((r) => setTimeout(r, ms));
app.on("window-all-closed", () => {});
app.whenReady().then(async () => {
  try {
    const win = new BrowserWindow({
      show: false,
      width: 460,
      height: 900,
      useContentSize: true,
      webPreferences: { backgroundThrottling: false, paintWhenInitiallyHidden: true },
    });
    await win.loadURL(process.env.DESIGN_TEST_URL + "?width=460");
    win.setOpacity(0);
    win.showInactive();
    const wc = win.webContents;
    const run = (code) => wc.executeJavaScript(code, true);
    const until = async (code, label) => {
      for (let i = 0; i < 200; i++) {
        if (await run("Boolean(" + code + ")").catch(() => false)) return;
        await delay(40);
      }
      throw new Error("Timed out: " + label);
    };
    await until("document.querySelector('.design-board-frame')", "artboard");
    const inner = () => wc.mainFrame.frames[0]?.frames[0];
    for (let i = 0; i < 150 && !(await inner()?.executeJavaScript("!!document.querySelector('p')").catch(() => false)); i++)
      await delay(40);
    await delay(200);
    const zoom = async () => Number((await run("document.querySelector('.design-zoom span').textContent")).replace("%", ""));
    const frame = async () =>
      JSON.parse(await run("JSON.stringify((r=>[r.left,r.top,r.width])(document.querySelector('.design-board-frame').getBoundingClientRect()))"));
    const wheel = async (at, deltaY, modifiers) => {
      await wc.debugger.sendCommand("Input.dispatchMouseEvent", { type: "mouseWheel", ...at, deltaX: 0, deltaY, modifiers });
      await delay(120);
    };
    wc.debugger.attach("1.3");

    // Over the artboard: the wheel lands in the nested author frame.
    const start = await zoom();
    const [left, top, width] = await frame();
    const at = { x: Math.round(left + width * 0.6), y: Math.round(top + 120) };
    const scale = width / 390;
    const point = [(at.x - left) / scale, (at.y - top) / scale];
    for (let i = 0; i < 4; i++) await wheel(at, -20, 2);
    const pinched = await zoom();
    assert.ok(pinched > start, "pinch over the artboard did not zoom in: " + start + " -> " + pinched);
    const [l2, t2, w2] = await frame();
    const s2 = w2 / 390;
    const moved = [(at.x - l2) / s2 - point[0], (at.y - t2) / s2 - point[1]];
    assert.ok(Math.abs(moved[0]) < 4 && Math.abs(moved[1]) < 4, "zoom drifted from the pointer: " + moved);
    console.log("Pinch over artboard zoomed " + start + "% -> " + pinched + "% around the pointer");

    // Over empty canvas, ⌘+wheel zooms out.
    const gap = JSON.parse(
      await run("JSON.stringify((r=>({x:Math.round(r.left+6),y:Math.round(r.top+6)}))(document.querySelector('.design-scroll').getBoundingClientRect()))"),
    );
    await wheel(gap, 100, 4);
    const out = await zoom();
    assert.ok(out < pinched, "⌘+wheel on canvas did not zoom out: " + pinched + " -> " + out);
    console.log("Cmd+wheel on canvas zoomed out to " + out + "%");

    // Plain scroll pans; it never zooms.
    await wheel(at, 120, 0);
    assert.equal(await zoom(), out, "plain scroll changed zoom");
    console.log("Plain scroll left zoom alone");
    wc.debugger.detach();
    win.destroy();
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
});
