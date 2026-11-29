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
            'JSON.stringify([document.querySelector(".dl-root")?.getBoundingClientRect(),document.elementFromPoint(200,150)?.outerHTML.slice(0,150),document.querySelector("#source").textContent.slice(-500)])',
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
      `(()=>{const field=document.querySelector('textarea[aria-label=Text]'); field.focus(); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(field,'Revised');field.dispatchEvent(new Event('input',{bubbles:true}));field.blur();})()`,
    );
    await until(
      () => js('document.querySelector("#source").textContent.includes("<h2>Revised</h2>")'),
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
      () => js('document.querySelector("#source").textContent.includes(\'data-layer-name="Rectangle"\')'),
      "shape appended to source",
    );
    const saved = await js('document.querySelector("#source").textContent');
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
      () => js('document.querySelector("#source").textContent.includes("width: 90px")'),
      "drag handle resizes source layer",
    );
    await js('document.querySelector("#comment").click()');
    await until(async () => {
      await click(200, 150);
      return js('!!document.querySelector(".dl-pin input")');
    }, "comment composer opens");
    await delay(100);
    await js(
      `(()=>{const note=document.querySelector(".dl-pin input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(note,"Pinned review");note.dispatchEvent(new Event("input",{bubbles:true}));})()`, 
    );
    await js('document.querySelector(".dl-pin button").click()');
    await until(
      () =>
        js(
          'new DOMParser().parseFromString(document.querySelector("#source").textContent,"text/html").querySelector("[data-layer-name=Rectangle] > [data-layer-name=Comment]")?.textContent==="Pinned review"',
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
      () => js('document.querySelector("#source").textContent.includes("<h2>Inline revision</h2>")'),
      "inline text edit persisted",
    );
    // Colour rows: a swatch pick writes one declaration, opacity rides inside
    // the colour as rgba, and a typed value is normalised before it lands.
    // Every click waits for its element first: under load a render can still be
    // in flight, and a null query would fail the whole scenario.
    const press = async (selector) => {
      await until(
        () => js("!!document.querySelector(" + JSON.stringify(selector) + ")"),
        "found " + selector,
      );
      await js("document.querySelector(" + JSON.stringify(selector) + ").click()");
    };
    const setField = async (label, value) => {
      await until(
        () => js("!!document.querySelector(" + JSON.stringify(`[aria-label="${label}"]`) + ")"),
        "found " + label,
      );
      await js(
        `(()=>{const f=document.querySelector('[aria-label="${label}"]');const proto=f.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;f.focus();Object.getOwnPropertyDescriptor(proto,'value').set.call(f,${JSON.stringify(value)});f.dispatchEvent(new Event('input',{bubbles:true}));f.blur();})()`,
      );
    };
    const headingStyle = (property) =>
      js(
        `new DOMParser().parseFromString(document.querySelector("#source").textContent,"text/html").querySelector("h2").style.getPropertyValue(${JSON.stringify(property)})`,
      );
    await until(
      () => js('document.querySelector(".dl-colors .dl-color")?.textContent.startsWith("color")'),
      "colour rows render for the selected layer",
    );
    // Start with a clean recent-picks store: no hardcoded pre-fill swatches.
    await js('localStorage.removeItem("apex-design-recent-colors")');
    await press('[aria-label="color swatch"]');
    await until(
      () =>
        js(
          '!!document.querySelector(\'[role="dialog"][aria-label="color picker"]\') && !document.querySelector(".dl-swatches")',
        ),
      "dropdown picker opens with no hardcoded pre-fill swatches",
    );
    // Escape closes the dropdown without deselecting the layer.
    await js(
      'document.querySelector(\'[role="dialog"][aria-label="color picker"]\').dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))',
    );
    await until(
      () =>
        js(
          '!document.querySelector(\'[role="dialog"][aria-label="color picker"]\') && !!document.querySelector(".dl-colors .dl-color")',
        ),
      "Escape closes the dropdown picker",
    );
    await setField("color", "#635bdb");
    await until(
      () => js('document.querySelector("#source").textContent.includes("color: rgb(99, 91, 219)")'),
      "typed hex recolours the layer",
    );
    await press('[aria-label="color swatch"]');
    await until(
      () => js('!!document.querySelector(\'[aria-label="color recent #635bdb"]\')'),
      "committed pick appears in recent colours",
    );
    await setField("color opacity", "40");
    await until(
      async () => (await headingStyle("color")) === "rgba(99, 91, 219, 0.4)",
      "opacity slider writes the alpha into the colour",
    );
    // Opening another colour field's dropdown closes the first one and shares recents.
    await press('[aria-label="background-color swatch"]');
    await until(
      () =>
        js(
          '!document.querySelector(\'[aria-label="color picker"]\') && !!document.querySelector(\'[aria-label="background-color recent #635bdb"]\')',
        ),
      "opening a second dropdown closes the first and shares recent picks",
    );
    await press('[aria-label="background-color recent #635bdb"]');
    await until(
      async () => (await headingStyle("background-color")) === "rgb(99, 91, 219)",
      "recent swatch click on a transparent background paints at full opacity",
    );
    // Dragging across the 2D saturation/brightness pad updates live but records
    // only the final colour on release (never flooding recent picks).
    await js(`(() => {
      const pad = document.querySelector('[aria-label="background-color saturation and brightness"]');
      const r = pad.getBoundingClientRect();
      pad.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerId: 1, clientX: r.left + r.width * 0.2, clientY: r.top + r.height * 0.2 }));
      pad.dispatchEvent(new PointerEvent('pointermove', { bubbles: true, pointerId: 1, clientX: r.left + r.width * 0.5, clientY: r.top + r.height * 0.3 }));
      pad.dispatchEvent(new PointerEvent('pointermove', { bubbles: true, pointerId: 1, clientX: r.left + r.width * 0.85, clientY: r.top + r.height * 0.15 }));
      pad.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerId: 1, clientX: r.left + r.width * 0.85, clientY: r.top + r.height * 0.15 }));
    })()`);
    await until(
      () =>
        js(
          'JSON.parse(localStorage.getItem("apex-design-recent-colors") || "[]").length === 2',
        ),
      "2D pad drag records only the released colour in recent picks",
    );
    await setField("background-color", "#0AF");
    await until(
      () => js('document.querySelector("#source").textContent.includes("background-color: rgb(0, 170, 255)")'),
      "typed hex is normalised and applied",
    );
    await setField("background-color", "not a colour");
    await until(
      () => js('document.querySelector(\'[aria-label="background-color"]\').value==="rgb(0, 170, 255)"'),
      "invalid colour falls back to the current value",
    );
    await setField("background-color", "");
    await until(
      async () => !(await headingStyle("background-color")),
      "blank text clears the colour",
    );
    await press('[aria-label="border-color swatch"]');
    await press('[aria-label="border-color recent #00aaff"]');
    await until(
      async () => (await headingStyle("border-color")) === "rgb(0, 170, 255)",
      "border colour written from recent picks",
    );
    await press('[aria-label="border-color none"]');
    await until(async () => !(await headingStyle("border-color")), "none clears the colour");
    // Unparseable colours (oklch, var(), multi-side border-color) stay plain
    // text fields so touching opacity cannot overwrite them with black.
    await press(".dl-inspector nav button:nth-of-type(4)");
    await setField("Inline CSS", "color: oklch(0.6 0.15 240);");
    await press(".dl-inspector nav button:nth-of-type(1)");
    await until(
      () =>
        js(
          'document.querySelector(\'[aria-label="color"]\')?.value === "oklch(0.6 0.15 240)" && !document.querySelector(\'[aria-label="color swatch"]\')',
        ),
      "unparseable colour falls back to plain text field",
    );
    await setField("color", "#635bdb");
    await until(
      () => js('!!document.querySelector(\'[aria-label="color swatch"]\')'),
      "parseable colour restores the picker",
    );
    // Theme: a colour variable gets the same dropdown picker and recent picks.
    await press('.dl-inspector nav button:nth-of-type(5)');
    await until(
      () => js('!!document.querySelector(\'[aria-label="--accent swatch"]\')'),
      "theme variable offers a swatch",
    );
    await press('[aria-label="--accent swatch"]');
    await press('[aria-label="--accent recent #00aaff"]');
    await until(
      () => js('document.querySelector("#source").textContent.includes("--accent: #00aaff")'),
      "theme colour writes to the artboard root",
    );
    // Image pickers: upload PNG into background-image, verify compact summary
    // + thumbnail without stuffing base64 into the text input, reject non-images,
    // verify <img> Image source upload + clear, and verify Theme image variable.
    const uploadFile = (selector, name, type, bytes) =>
      js(`(() => {
        const input = document.querySelector(${JSON.stringify(selector)});
        if (!input) throw new Error('missing file input: ' + ${JSON.stringify(selector)});
        const dt = new DataTransfer();
        dt.items.add(new File([new Uint8Array(${JSON.stringify(bytes)})], ${JSON.stringify(name)}, { type: ${JSON.stringify(type)} }));
        input.files = dt.files;
        input.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
    const tinyPngBytes = [
      137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82,
      0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196,
      137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 255, 255, 63,
      0, 5, 254, 2, 254, 167, 53, 129, 132, 0, 0, 0, 0, 73, 69, 78,
      68, 174, 66, 96, 130,
    ];
    await press(".dl-inspector nav button:nth-of-type(1)");
    await js(`(() => {
      const details = Array.from(document.querySelectorAll('.dl-inspector details')).find(d => d.querySelector('summary')?.textContent === 'Fill and effects');
      if (details) details.open = true;
    })()`);
    await until(
      () => js('!!document.querySelector(\'[aria-label="Upload background-image"]\')'),
      "background-image shows native upload control",
    );
    await uploadFile('[aria-label="background-image image file"]', "hero.png", "image/png", tinyPngBytes);
    await until(
      () =>
        js(
          '/background-image:\\s*url\\((?:&quot;|["\'])?data:image\\/png;base64,/.test(document.querySelector("#source").textContent) && document.querySelector(\'[aria-label="background-image"]\')?.value === "" && /^Embedded PNG/.test(document.querySelector(\'[aria-label="background-image"]\')?.placeholder || "") && !!document.querySelector(".dl-image-preview img")',
        ),
      "background-image upload embeds data URL with preview and compact summary",
    );
    // Focusing and blurring without editing must keep the embedded image intact.
    await js(`(() => { const input = document.querySelector('[aria-label="background-image"]'); input.focus(); input.blur(); })()`);
    await delay(60);
    assert.equal(
      await js('/background-image:\\s*url\\((?:&quot;|["\'])?data:image\\/png;base64,/.test(document.querySelector("#source").textContent)'),
      true,
    );
    // Reject non-image files with an inline alert without mutating the artboard.
    await uploadFile('[aria-label="background-image image file"]', "notes.txt", "text/plain", [104, 105]);
    await until(
      () => js('document.querySelector(".dl-image-error")?.textContent.includes("Choose an image file")'),
      "non-image upload shows inline validation error",
    );
    await press('[aria-label="Clear background-image"]');
    await until(
      () => js('!document.querySelector("#source").textContent.includes("background-image:")'),
      "Clear removes background-image",
    );
    // Add an <img> and a Theme image variable via Code, then upload into both.
    await press(".dl-inspector nav button:nth-of-type(3)");
    await setField(
      "Artboard HTML",
      '<!doctype html><html lang="en"><head><style>:root{--hero-image: ;}body{margin:0}img{width:80px;height:80px;display:block}</style></head><body><img data-layer-name="Photo" alt="Sample"></body></html>',
    );
    await press(".dl-inspector nav button:nth-of-type(2)");
    await until(
      () => js('Array.from(document.querySelectorAll(".dl-outline button")).some(b => b.textContent.includes("Photo"))'),
      "img layer appears in Outline",
    );
    await js(`Array.from(document.querySelectorAll(".dl-outline button")).find(b => b.textContent.includes("Photo")).click()`);
    await press(".dl-inspector nav button:nth-of-type(1)");
    await until(
      () =>
        js(
          '!!document.querySelector(\'[aria-label="Upload Image source"]\') && !document.querySelector(\'textarea[aria-label="Text"]\')',
        ),
      "img element offers Image source picker without meaningless Text field",
    );
    await uploadFile('[aria-label="Image source image file"]', "photo.png", "image/png", tinyPngBytes);
    await until(
      () => js('document.querySelector("#source").textContent.includes(\'src="data:image/png;base64,\')'),
      "img Image source upload writes data URL src",
    );
    await press('[aria-label="Clear Image source"]');
    await until(
      () => js('!document.querySelector("#source").textContent.includes("data:image/png;base64,")'),
      "Clear removes img src",
    );
    await press(".dl-inspector nav button:nth-of-type(5)");
    await until(
      () => js('!!document.querySelector(\'[aria-label="Upload --hero-image"]\')'),
      "Theme image variable offers upload control",
    );
    await uploadFile('[aria-label="--hero-image image file"]', "banner.png", "image/png", tinyPngBytes);
    await until(
      () => js('/--hero-image:\\s*url\\((?:&quot;|["\'])?data:image\\/png;base64,/.test(document.querySelector("#source").textContent)'),
      "Theme image upload writes url(data:...) to artboard root",
    );
    app.exit(0);
  })
  .catch((error) => {
    console.error(error);
    app.exit(1);
  });
