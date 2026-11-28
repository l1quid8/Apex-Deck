const { app, BrowserWindow } = require("electron");
const assert = require("node:assert/strict");
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
app
  .whenReady()
  .then(async () => {
    const win = new BrowserWindow({
      show: false,
      width: 800,
      height: 800,
      webPreferences: { backgroundThrottling: false, paintWhenInitiallyHidden: true },
    });
    await win.loadURL(process.argv[2]);
    win.setOpacity(0);
    win.showInactive();
    const wc = win.webContents;
    const js = (code) => wc.executeJavaScript(code);
    async function until(fn, label) {
      for (let i = 0; i < 150; i++) {
        if (
          await Promise.race([
            Promise.resolve()
              .then(fn)
              .catch(() => false),
            delay(500).then(() => false),
          ])
        ) {
          console.log("ok " + label);
          return;
        }
        await delay(40);
      }
      throw Error(
        label +
          " " +
          (await js(
            'JSON.stringify([document.querySelector(".dl-root")?.getBoundingClientRect(),document.elementFromPoint(200,150)?.outerHTML.slice(0,150),document.querySelector("output").textContent.slice(-500)])',
          )),
      );
    }
    await until(() => js('!!document.querySelector(".dl-inspector")'), "inspector opens");
    const inner = () => wc.mainFrame.frames[0]?.frames[0];
    await until(
      async () =>
        inner() && inner().executeJavaScript('!!document.querySelector("h2[data-apex-preview-id]")'),
      "author frame ready",
    );
    wc.debugger.attach("1.3");
    const pointer = (type, x, y) =>
      wc.debugger.sendCommand("Input.dispatchMouseEvent", {
        type,
        x,
        y,
        button: "left",
        clickCount: 1,
        buttons: type === "mouseReleased" ? 0 : 1,
      });
    const click = async (x, y) => {
      await pointer("mousePressed", x, y);
      await pointer("mouseReleased", x, y);
    };
    await until(async () => {
      await click(40, 20);
      return inner().executeJavaScript('document.querySelector("button").textContent==="Clicked"');
    }, "original button handler ran");
    await until(() => js('!!document.querySelector(".dl-selection")'), "selected button geometry arrived");
    const y = await inner().executeJavaScript('document.querySelector("h2").getBoundingClientRect().y+8');
    await until(async () => {
      await click(40, Math.round(y));
      return js('document.querySelector("textarea[aria-label=Text]")?.value==="Heading"');
    }, "nested heading selected");
    await js(
      `const field=document.querySelector('textarea[aria-label=Text]'); field.focus(); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(field,'Revised');field.dispatchEvent(new Event('input',{bubbles:true}));field.blur();`,
    );
    await until(
      () => js('document.querySelector("output").textContent.includes("<h2>Revised</h2>")'),
      "source text edit persisted",
    );
    await js('document.querySelector("#rectangle").click()');
    await until(() => js('!!document.querySelector(".dl-draw")'), "drawing tool activated");
    await js("window.scrollTo(0,0)");
    await win.webContents.capturePage();
    await delay(120);
    await pointer("mouseMoved", 180, 140);
    await pointer("mousePressed", 180, 140);
    await pointer("mouseMoved", 240, 180);
    await pointer("mouseReleased", 240, 180);
    await until(
      () => js('document.querySelector("output").textContent.includes(\'data-layer-name="Rectangle"\')'),
      "shape appended to source",
    );
    const saved = await js('document.querySelector("output").textContent');
    assert.match(saved, /width: 60px/);
    assert.match(saved, /height: 40px/);
    assert.match(saved, /lang="en"/);
    assert.match(saved, /onclick=/);
    assert.doesNotMatch(saved, /data-apex-preview-id|designMeasure/);
    await js('document.querySelector("#select").click()');
    await until(
      () => inner().executeJavaScript('!!document.querySelector("[data-layer-name=Rectangle]")'),
      "saved shape rendered",
    );
    await until(async () => {
      await click(200, 150);
      return js('document.querySelector(".dl-selection")?.getBoundingClientRect().width===60');
    }, "drawn layer selected");
    await win.webContents.capturePage();
    await pointer("mouseMoved", 237, 177);
    await pointer("mousePressed", 237, 177);
    await until(
      () => js('document.querySelector(".design-board-frame").style.pointerEvents==="none"'),
      "resize captured",
    );
    await win.webContents.capturePage();
    await pointer("mouseMoved", 267, 197);
    await until(
      () => js('document.querySelector(".dl-selection")?.getBoundingClientRect().width===90'),
      "resize preview updated",
    );
    await pointer("mouseReleased", 267, 197);
    await until(
      () => js('document.querySelector("output").textContent.includes("width: 90px")'),
      "drag handle resizes source layer",
    );
    await js('document.querySelector("#comment").click()');
    await until(async () => {
      await click(200, 150);
      return js('!!document.querySelector(".dl-pin input")');
    }, "comment composer opens");
    await delay(100);
    await js(
      `const note=document.querySelector(".dl-pin input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(note,"Pinned review");note.dispatchEvent(new Event("input",{bubbles:true}));`,
    );
    await js('document.querySelector(".dl-pin button").click()');
    await until(
      () =>
        js(
          'new DOMParser().parseFromString(document.querySelector("output").textContent,"text/html").querySelector("[data-layer-name=Rectangle] > [data-layer-name=Comment]")?.textContent==="Pinned review"',
        ),
      "comment anchored inside clicked layer",
    );
    await js('document.querySelector("#select").click()');
    await until(
      () => inner()?.executeJavaScript('!!document.querySelector("[data-layer-name=Comment]")'),
      "comment frame loaded",
    );
    const headingY = await inner().executeJavaScript('document.querySelector("h2").getBoundingClientRect().y+8');
    // Wait for Chromium to route input to the freshly replaced child frame.
    await until(async () => {
      await click(60, Math.round(headingY));
      return js('document.querySelector("textarea[aria-label=Text]")?.value==="Revised"');
    }, "revised heading responds to selection");
    for (const count of [1, 2])
      for (const type of ["mousePressed", "mouseReleased"]) {
        await wc.debugger.sendCommand("Input.dispatchMouseEvent", {
          type,
          x: 60,
          y: Math.round(headingY),
          button: "left",
          clickCount: count,
        });
      }
    await until(() => js('!!document.querySelector(".dl-inline")'), "double click opens canvas text editor");
    await wc.debugger.sendCommand("Input.insertText", { text: "Inline revision" });
    await wc.debugger.sendCommand("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Enter",
      code: "Enter",
      windowsVirtualKeyCode: 13,
    });
    await until(
      () => js('document.querySelector("output").textContent.includes("<h2>Inline revision</h2>")'),
      "inline text edit persisted",
    );
    app.exit(0);
  })
  .catch((error) => {
    console.error(error);
    app.exit(1);
  });
