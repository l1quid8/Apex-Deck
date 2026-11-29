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
    // Keep zooming out until scrolling is spent and the leading offset is used.
    const padding = () => run("(s=>s.marginLeft+' '+s.marginTop)(document.querySelector('.design-canvas').style)");
    await wheel(gap, 100, 4);
    const outAtCorner = await zoom();
    assert.ok(outAtCorner < pinched, "⌘+wheel on canvas did not zoom out: " + pinched + " -> " + outAtCorner);
    // Zooming out around the middle of the pane uses up the scroll, then the
    // leading offset keeps the anchor.
    const middle = JSON.parse(
      await run("JSON.stringify((r=>({x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/3)}))(document.querySelector('.design-scroll').getBoundingClientRect()))"),
    );
    for (let i = 0; i < 8 && (await padding()) === "0px 0px"; i++) await wheel(middle, 30, 4);
    const out = await zoom();
    assert.ok(out < pinched, "⌘+wheel on canvas did not zoom out: " + pinched + " -> " + out);
    console.log("Cmd+wheel on canvas zoomed out to " + out + "%");

    // Prototype and back keeps the zoomed-out view where it was, including the
    // leading offset that holds the pointer anchor.
    const pad = await padding();
    assert.notEqual(pad, "0px 0px", "zoom-out did not use the leading offset: " + pad);
    const before = await frame();
    const segment = (label) =>
      run("[...document.querySelectorAll('.de-segment button')].find(b=>b.textContent===" + JSON.stringify(label) + ")?.click()");
    await until("!document.querySelectorAll('.de-segment button')[1].disabled", "Prototype enabled");
    await segment("Prototype");
    await until("document.querySelectorAll('.de-segment button')[1].getAttribute('aria-pressed')==='true'", "Prototype on");
    await delay(200);
    await segment("Canvas");
    await until("document.querySelectorAll('.de-segment button')[0].getAttribute('aria-pressed')==='true'", "Canvas on");
    await delay(300);
    const after = await frame();
    assert.equal(await zoom(), out, "Prototype round trip changed zoom");
    assert.ok(
      before.every((v, i) => Math.abs(v - after[i]) < 1),
      "Prototype round trip moved the artboard: " + before + " -> " + after,
    );
    console.log("Prototype round trip kept zoom and artboard position");

    // The relay forwards only a zoom's coordinates and delta, and the editor
    // ignores points outside the artboard.
    await run("window.__relayed = []; addEventListener('message', e => { if (e.data?.designLayer === 1 && e.data.type === 'zoom') window.__relayed.push(Object.keys(e.data).sort().join(',')); }); true");
    const forge = (x, y) =>
      inner().executeJavaScript(
        "parent.postMessage({designLayer:1,type:'zoom',x:" + x + ",y:" + y + ",delta:-30,id:'0',file:'x.dc.html',values:[1]},'*'); true",
      );
    await forge(99999, 10);
    await forge(-5, 10);
    await delay(200);
    assert.equal(await zoom(), out, "a zoom point outside the artboard moved the canvas");
    await forge(20, 20);
    await delay(200);
    assert.ok((await zoom()) > out, "an in-bounds relayed zoom was ignored");
    const keys = JSON.parse(await run("JSON.stringify(window.__relayed)"));
    assert.ok(keys.length >= 3 && keys.every((k) => k === "delta,designLayer,generation,type,x,y"), "relay forwarded extra fields: " + keys);
    console.log("Relay forwards only zoom coordinates and rejects off-board points");
    const relayedZoom = await zoom();

    // Plain scroll pans; it never zooms.
    await wheel(at, 120, 0);
    assert.equal(await zoom(), relayedZoom, "plain scroll changed zoom");
    console.log("Plain scroll left zoom alone");
    wc.debugger.detach();
    win.destroy();
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
});
