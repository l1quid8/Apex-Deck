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
