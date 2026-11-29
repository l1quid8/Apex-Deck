// Selecting a layer must not open the Inspector, and opening it on purpose must
// overlay the canvas: the stage keeps its size, so Fit never rescales the board.
const { app, BrowserWindow } = require("electron");
const assert = require("node:assert/strict");
const delay = (ms) => new Promise((r) => setTimeout(r, ms));
app.on("window-all-closed", () => {});
app.whenReady().then(async () => {
  try {
    for (const [width, mode] of [
      [460, "is-sheet"],
      [720, "is-side"],
    ]) {
      const win = new BrowserWindow({
        show: false,
        width,
        height: 900,
        useContentSize: true,
        webPreferences: { backgroundThrottling: false, paintWhenInitiallyHidden: true },
      });
      await win.loadURL(process.env.DESIGN_TEST_URL + "?width=" + width);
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
      const toggle = () =>
        run("document.querySelector('[aria-label=\"Properties and outline\"]').click()");
      await run("localStorage.removeItem('apex-design-inspector-open')");
      await until("document.querySelector('.design-board-frame')", "artboard");
      const inner = () => wc.mainFrame.frames[0]?.frames[0];
      for (let i = 0; i < 150 && !(await inner()?.executeJavaScript("!!document.querySelector('p')").catch(() => false)); i++)
        await delay(40);
      const layout = () =>
        run(
          "JSON.stringify((()=>{const s=document.querySelector('.design-stage').getBoundingClientRect();const f=document.querySelector('.design-board-frame').getBoundingClientRect();return {stage:[s.width,s.height].map(Math.round),board:[f.left,f.top,f.width,f.height].map(Math.round)}})())",
        );
      const before = await layout();
      const { board } = JSON.parse(before);
      const paragraph = JSON.parse(
        await inner().executeJavaScript(
          "JSON.stringify((r=>[r.x+8,r.y+r.height/2])(document.querySelector('p').getBoundingClientRect()))",
        ),
      );
      const scale = board[2] / 390;
      const at = {
        x: Math.round(board[0] + paragraph[0] * scale),
        y: Math.round(board[1] + paragraph[1] * scale),
      };
      wc.debugger.attach("1.3");
      for (let i = 0; i < 60 && !(await run("!!fixture.context()?.selection")); i++) {
        for (const type of ["mousePressed", "mouseReleased"])
          await wc.debugger.sendCommand("Input.dispatchMouseEvent", {
            type,
            ...at,
            button: "left",
            clickCount: 1,
            buttons: type === "mousePressed" ? 1 : 0,
          });
        await delay(100);
      }
      await until("fixture.context()?.selection", "paragraph selected at " + width);
      await delay(150);
      assert.equal(await run("!!document.querySelector('.de-inspector')"), false, "selection opened the Inspector");
      assert.equal(await layout(), before, "selection resized the canvas");

      await toggle();
      await until("document.querySelector('.de-inspector." + mode + " .dl-inspector')", mode + " Inspector");
      await delay(150);
      const open = JSON.parse(await layout());
      const prior = JSON.parse(before);
      assert.deepEqual(open.stage, prior.stage, "Inspector resized the canvas");
      assert.deepEqual(open.board.slice(2), prior.board.slice(2), "Inspector rescaled the artboard");
      assert.equal(await run("localStorage.getItem('apex-design-inspector-open')"), "true");

      // The Inspector is draggable and stretchable. A drag on its grip resizes
      // only the panel: the stage and the artboard keep their size, the size is
      // remembered, and a double-click goes back to the default.
      const panel = () =>
        run(
          "JSON.stringify((()=>{const r=document.querySelector('.de-inspector').getBoundingClientRect();return {w:Math.round(r.width),h:Math.round(r.height)}})())",
        ).then(JSON.parse);
      const gripAt = () =>
        run(
          "JSON.stringify((r=>({x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}))(document.querySelector('.de-grip').getBoundingClientRect()))",
        ).then(JSON.parse);
      const axis = mode === "is-side" ? "w" : "h";
      const key = mode === "is-side" ? "apex-design-inspector-side" : "apex-design-inspector-sheet";
      const start = await panel();
      // Electron's own input injection is used here: CDP mouse moves are dropped
      // for a hidden window, while these go through the input pipeline. A paint
      // first, and a few attempts, keep a loaded machine from dropping the drag.
      const steps = mode === "is-side"
        ? [[-8, 0], [-16, 0], [-24, 0], [-32, 0], [-40, 0]]
        : [[0, -8], [0, -16], [0, -24], [0, -32], [0, -40]];
      let dragged = start;
      for (let attempt = 0; attempt < 4 && dragged[axis] < start[axis] + 16; attempt++) {
        const grip = await gripAt();
        await win.webContents.capturePage();
        await delay(80);
        wc.focus();
        wc.sendInputEvent({ type: "mouseDown", x: grip.x, y: grip.y, button: "left", clickCount: 1 });
        for (const [dx, dy] of steps) {
          await delay(70);
          wc.sendInputEvent({
            type: "mouseMove",
            x: grip.x + dx,
            y: grip.y + dy,
            button: "left",
            modifiers: ["leftButtonDown"],
          });
        }
        const [lastX, lastY] = steps[steps.length - 1];
        await delay(150);
        wc.sendInputEvent({ type: "mouseUp", x: grip.x + lastX, y: grip.y + lastY, button: "left", clickCount: 1 });
        for (let i = 0; i < 20 && dragged[axis] < start[axis] + 16; i++) {
          await delay(40);
          dragged = await panel();
        }
      }
      assert.ok(
        dragged[axis] >= start[axis] + 16,
        mode + " grip drag did not resize the panel: " + start[axis] + " -> " + dragged[axis],
      );
      assert.ok(
        Number(await run("localStorage.getItem('" + key + "')")) >= start[axis] + 16,
        mode + " grip size was not saved",
      );
      const resized = JSON.parse(await layout());
      assert.deepEqual(resized.stage, prior.stage, "resizing the Inspector resized the canvas");
      assert.deepEqual(resized.board.slice(2), prior.board.slice(2), "resizing the Inspector rescaled the artboard");
      await toggle();
      await until("!document.querySelector('.de-inspector')", "Inspector closed after resize");
      await toggle();
      await until("document.querySelector('.de-inspector." + mode + " .dl-inspector')", mode + " Inspector reopened");
      await delay(200);
      const reopened = await panel();
      assert.ok(
        Math.abs(reopened[axis] - dragged[axis]) <= 2,
        mode + " did not remember its size: " + dragged[axis] + " -> " + reopened[axis],
      );
      // Keyboard: the grip is a splitter, so the arrows and Home/End work too.
      await run(
        "document.querySelector('.de-grip').dispatchEvent(new KeyboardEvent('keydown',{key:'" +
          (mode === "is-side" ? "ArrowLeft" : "ArrowUp") +
          "',bubbles:true}))",
      );
      await delay(120);
      const nudged = await panel();
      assert.ok(
        Math.abs(nudged[axis] - (reopened[axis] + 16)) <= 1,
        mode + " grip ignored the arrow key: " + reopened[axis] + " -> " + nudged[axis],
      );
      await run("document.querySelector('.de-grip').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))");
      await delay(150);
      const reset = await panel();
      assert.ok(
        Math.abs(reset[axis] - start[axis]) <= 2,
        mode + " double-click did not reset the size: " + JSON.stringify(reset),
      );
      assert.equal(await run("localStorage.getItem('" + key + "')"), null);
      console.log("Inspector " + mode + " grip resized " + start[axis] + " -> " + dragged[axis] + "px at " + width + "px");

      if (width === 460) {
        // Dragging a live colour control through many values must merge into
        // one undo step instead of flooding the 40-step history. One Cmd/Ctrl+Z
        // returns to the colour before the drag, and earlier undo steps survive.
        const boardHtml = () => run("fixture.context()?.files[fixture.artboard] || ''");
        const typeColor = async (label, value) => {
          await until(`!!document.querySelector('[aria-label="${label}"]')`, label + " input");
          await run(`(() => {
            const input = document.querySelector('[aria-label="${label}"]');
            const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
            input.focus();
            setValue.call(input, ${JSON.stringify(value)});
            input.dispatchEvent(new Event('input', { bubbles: true }));
            input.blur();
          })()`);
        };
        await typeColor("background-color", "#80ceca");
        await until(
          "fixture.context()?.files[fixture.artboard]?.includes('background-color: rgb(128, 206, 202)')",
          "prior background edit",
        );
        await delay(550);
        await typeColor("color", "#635bdb");
        await until(
          "fixture.context()?.files[fixture.artboard]?.includes('color: rgb(99, 91, 219)')",
          "pre-drag colour edit",
        );
        await delay(550);
        // Open the dropdown picker and verify recent swatch CSS is not crushed
        // by `.de-editor button` (padding must stay 0, box 20x20).
        await run("document.querySelector('[aria-label=\"color swatch\"]').click()");
        await until("!!document.querySelector('[aria-label=\"color opacity\"]')", "dropdown opacity slider");
        const swatchBox = await run(`(() => {
          const btn = document.querySelector('[aria-label="color recent #635bdb"]');
          const style = getComputedStyle(btn);
          const rect = btn.getBoundingClientRect();
          return { width: Math.round(rect.width), height: Math.round(rect.height), padding: style.padding, bg: style.backgroundColor };
        })()`);
        assert.equal(swatchBox.width, 20, "recent swatch width crushed: " + JSON.stringify(swatchBox));
        assert.equal(swatchBox.height, 20, "recent swatch height crushed: " + JSON.stringify(swatchBox));
        assert.equal(swatchBox.padding, "0px", "recent swatch padding overridden: " + JSON.stringify(swatchBox));
        assert.equal(swatchBox.bg, "rgb(99, 91, 219)", "active recent swatch background overridden: " + JSON.stringify(swatchBox));
        await run(`(() => {
          const slider = document.querySelector('[aria-label="color opacity"]');
          const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
          slider.focus();
          for (let v = 99; v >= 50; v--) {
            setValue.call(slider, String(v));
            slider.dispatchEvent(new Event('input', { bubbles: true }));
          }
        })()`);
        await until(
          "fixture.context()?.files[fixture.artboard]?.includes('color: rgba(99, 91, 219, 0.5)')",
          "dragged opacity applied",
        );
        // Cmd+Z directly on the focused range slider undoes the whole drag.
        await run(
          "document.querySelector('[aria-label=\"color opacity\"]').dispatchEvent(new KeyboardEvent('keydown',{key:'z',metaKey:true,bubbles:true}))",
        );
        await until(
          "fixture.context()?.files[fixture.artboard]?.includes('color: rgb(99, 91, 219)')",
          "one Cmd+Z restored pre-drag colour",
        );
        const afterFirstUndo = await boardHtml();
        assert.ok(
          !afterFirstUndo.includes("rgba(99, 91, 219"),
          "first Cmd+Z left intermediate drag alpha: " + afterFirstUndo,
        );
        assert.ok(
          afterFirstUndo.includes("background-color: rgb(128, 206, 202)"),
          "first Cmd+Z lost earlier edit: " + afterFirstUndo,
        );
        // Earlier undo steps were not pushed out by the 50-tick drag.
        await run(
          "document.querySelector('.design-panel').dispatchEvent(new KeyboardEvent('keydown',{key:'z',metaKey:true,bubbles:true}))",
        );
        await until(
          "!fixture.context()?.files[fixture.artboard]?.includes('rgb(99, 91, 219)') && fixture.context()?.files[fixture.artboard]?.includes('background-color: rgb(128, 206, 202)')",
          "second Cmd+Z restored state before colour pick",
        );
        await run(
          "document.querySelector('.design-panel').dispatchEvent(new KeyboardEvent('keydown',{key:'z',metaKey:true,bubbles:true}))",
        );
        await until(
          "!fixture.context()?.files[fixture.artboard]?.includes('background-color')",
          "third Cmd+Z restored original board",
        );
        console.log("Rapid colour opacity drag coalesced into one Cmd+Z undo step");
      }

      await toggle();
      await until("!document.querySelector('.de-inspector')", "Inspector closed");
      assert.equal(await run("localStorage.getItem('apex-design-inspector-open')"), "false");
      console.log("Inspector " + mode + " at " + width + "px kept " + before);
      if (width === 460) {
        // Play must take clicks on the artboard even while Hand is active.
        await run("[...document.querySelectorAll('button')].find(b=>b.getAttribute('aria-label')==='Hand').click()");
        await until("document.querySelector('.design-scroll.de-pan')", "Hand tool");
        await run("[...document.querySelectorAll('.design-board-label button')].find(b=>b.textContent==='Play').click()");
        await until("[...document.querySelectorAll('.design-board-label button')].some(b=>b.textContent==='Edit')", "Play");
        await delay(300);
        const press = JSON.parse(
          await inner().executeJavaScript(
            "JSON.stringify((r=>[r.x+r.width/2,r.y+r.height/2])(document.querySelector('button').getBoundingClientRect()))",
          ),
        );
        const frame = JSON.parse(await layout()).board;
        const target = {
          x: Math.round(frame[0] + press[0] * scale),
          y: Math.round(frame[1] + press[1] * scale),
        };
        for (let i = 0; i < 30 && !(await inner().executeJavaScript("document.querySelector('button').textContent==='Pressed'")); i++) {
          for (const type of ["mousePressed", "mouseReleased"])
            await wc.debugger.sendCommand("Input.dispatchMouseEvent", {
              type,
              ...target,
              button: "left",
              clickCount: 1,
              buttons: type === "mousePressed" ? 1 : 0,
            });
          await delay(100);
        }
        assert.equal(
          await inner().executeJavaScript("document.querySelector('button').textContent"),
          "Pressed",
          "Play ignored the click while Hand was active",
        );
        console.log("Play received clicks with Hand active");
      }
      wc.debugger.detach();
      win.destroy();
    }
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
});
