const { app, BrowserWindow } = require("electron");
const assert = require("node:assert/strict");
app.whenReady().then(async () => {
  try {
    const win = new BrowserWindow({
      show: false,
      width: 550,
      height: 900,
      webPreferences: { offscreen: true },
    });
    const run = (code) => win.webContents.executeJavaScript(code, true);
    const wait = async (condition) => {
      for (let i = 0; i < 200; i++) {
        if (await run("Boolean(" + condition + ")")) return;
        await new Promise((r) => setTimeout(r, 40));
      }
      throw new Error(
        "Timed out waiting for " +
          condition +
          "; " +
          (await run("document.body.textContent.slice(-1000)")),
      );
    };
    await win.loadURL(process.env.DESIGN_TEST_URL);
    await wait("document.querySelector('.design-board-frame')");
    await run(`window.clickLabel=label=>[...document.querySelectorAll('button')].find(b=>(b.getAttribute('aria-label')||b.textContent)===label).click();
      window.editSource=value=>{const t=document.querySelector('[aria-label="Artboard HTML"]');t.focus();Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(t,value);t.dispatchEvent(new Event('input',{bubbles:true}));};true;`);
    const click = (label) => run("clickLabel(" + JSON.stringify(label) + ")");
    const enterCode = async () => {
      await click("Properties and outline");
      await wait("document.querySelector('.dl-inspector')");
      await click("Code");
      await wait("document.querySelector('[aria-label=\"Artboard HTML\"]')");
    };
    const edit = async (source) => {
      await run("editSource(" + JSON.stringify(source) + ")");
      await run(
        "document.querySelector('textarea[aria-label=\"Artboard HTML\"]').dispatchEvent(new FocusEvent('focusout',{bubbles:true}))",
      );
    };
    await enterCode();
    const authored = "<!doctype html><body><p>Edited in alpha</p></body>";
    await edit(authored);
    await wait(
      "fixture.context()?.dirty && fixture.context().files[fixture.artboard].includes('Edited in alpha')",
    );
    await wait(
      "fixture.disks.alpha[fixture.artboard].includes('Edited in alpha')",
    );
    await click("History");
    await wait(
      "document.querySelector('.de-history select').options.length>=3",
    );
    await run(
      "const h=document.querySelector('.de-history select');h.value=h.options[h.options.length-1].value;h.dispatchEvent(new Event('change',{bubbles:true}));true",
    );
    await wait(
      "document.querySelector('[aria-label=\"Artboard HTML\"]')===null && document.querySelector('.de-history')",
    );
    await click("History");
    await click("Undo");
    await wait(
      "fixture.disks.alpha[fixture.artboard].includes('alpha original')",
    );
    await click("Redo");
    await wait(
      "fixture.disks.alpha[fixture.artboard].includes('Edited in alpha')",
    );
    await run("fixture.switchRoom('beta')");
    await wait("document.body.textContent.includes('· pinned')");
    assert.equal(
      await run(
        "document.querySelector('[aria-label=\"Artboard HTML\"]').value",
      ),
      authored,
    );
    await run("fixture.changeDisk('<p>External edit</p>')");
    await edit("<p>My local edit</p>");
    await wait("document.querySelector('.de-conflict')");
    assert.equal(
      await run("fixture.disks.alpha[fixture.artboard]"),
      "<p>External edit</p>",
    );
    await click("Keep my edits");
    await wait(
      "fixture.disks.alpha[fixture.artboard]==='<p>My local edit</p>'",
    );
    await run("fixture.setOpen(false)");
    await wait("!document.querySelector('.design-title')");
    await run("fixture.setOpen(true)");
    await wait("document.querySelector('.design-board-frame')");
    await enterCode();
    assert.equal(
      await run(
        "document.querySelector('[aria-label=\"Artboard HTML\"]').value",
      ),
      "<p>My local edit</p>",
    );
    await run("fixture.interrupt(true)");
    await click("Artboard");
    await wait("document.body.textContent.includes('Test interruption')");
    assert.equal(
      await run(
        "JSON.parse(fixture.disks.alpha[fixture.manifest]).artboards.length",
      ),
      1,
    );
    assert.equal(await run("Object.keys(fixture.disks.alpha).length"), 3);
    await run("fixture.setOpen(false)");
    await wait("!document.querySelector('.design-title')");
    await run("fixture.setOpen(true)");
    await wait("document.querySelectorAll('.design-board-frame').length===2");
    await run("fixture.interrupt(false)");
    await click("Save");
    await wait(
      "JSON.parse(fixture.disks.alpha[fixture.manifest]).artboards.length===2",
    );
    await click("Prototype");
    await wait("document.querySelectorAll('.design-board-frame').length===1");
    await click("Canvas");
    await wait("document.querySelectorAll('.design-board-frame').length===2");
    await run("fixture.openDesign('beta')");
    await wait(
      "document.querySelector('.design-board-frame') && !document.body.textContent.includes('· pinned')",
    );
    await enterCode();
    assert.match(
      await run(
        "document.querySelector('[aria-label=\"Artboard HTML\"]').value",
      ),
      /beta original/,
    );
    console.log(
      "Editor saves, undo/redo, external conflict, reopen, manifest retry, prototype and pinned design passed",
    );
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
});
