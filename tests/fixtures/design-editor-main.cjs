const { app, BrowserWindow } = require("electron");
const assert = require("node:assert/strict");
app.whenReady().then(async () => {
  try {
    const newWindow = () =>
      new BrowserWindow({
        show: false,
        width: 550,
        height: 900,
        webPreferences: { offscreen: true },
      });
    const owner = newWindow();
    let win = owner;
    const run = (code) => win.webContents.executeJavaScript(code, true);
    const wait = async (condition) => {
      for (let i = 0; i < 200; i++) {
        if (await run("(async () => Boolean(await (" + condition + ")))()")) return;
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
    const installControls = () =>
      run(`window.clickLabel=label=>[...document.querySelectorAll('button')].find(b=>(b.getAttribute('aria-label')||b.textContent)===label).click();
      window.editSource=value=>{const t=document.querySelector('[aria-label="Artboard HTML"]');t.focus();Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(t,value);t.dispatchEvent(new Event('input',{bubbles:true}));};true;`);
    await installControls();
    const click = (label) => run("clickLabel(" + JSON.stringify(label) + ")");
    const enterCode = async () => {
      if (
        !(await run(
          "document.querySelector('[aria-label=\"Properties and outline\"]').getAttribute('aria-expanded')==='true'",
        ))
      )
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
    if (process.env.DESIGN_RESTART_PHASE === "write") {
      await enterCode();
      await edit("<p>Durable after restart</p>");
      await wait("fixture.context()?.dirty");
      assert.match(
        await run("fixture.disks.alpha[fixture.artboard]"),
        /alpha original/,
      );
      win.destroy();
      console.log("Interrupted draft writer closed");
      app.exit(0);
      return;
    }
    if (process.env.DESIGN_RESTART_PHASE === "read") {
      await wait(
        "fixture.context()?.files[fixture.artboard] === '<p>Durable after restart</p>'",
      );
      await wait(
        "fixture.disks.alpha[fixture.artboard] === '<p>Durable after restart</p>'",
      );
      console.log("Fresh process recovered and saved the interrupted draft");
      app.exit(0);
      return;
    }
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
    // Adopting a concurrently edited manifest hydrates its new board. An
    // unrelated edit made while resolving the conflict remains dirty and saves.
    await run(`const external = JSON.parse(fixture.disks.beta[fixture.manifest]);
      external.artboards.push({...external.artboards[0],id:"external",file:"External.dc.html"});
      fixture.disks.beta[fixture.manifest] = JSON.stringify(external);
      fixture.disks.beta["design/Draft/External.dc.html"] = "<p>Published elsewhere</p>";`);
    await click("Artboards and pages");
    await run(
      "document.querySelector('.de-manager input[type=checkbox]').click()",
    );
    await wait(
      "document.querySelector('.de-conflict strong')?.textContent.includes('canvas.json')",
    );
    await edit("<p>Unrelated unsaved board</p>");
    await click("Use disk version");
    await wait("document.querySelectorAll('.design-board-frame').length === 2");
    assert.equal(
      await run('fixture.context().files["design/Draft/External.dc.html"]'),
      "<p>Published elsewhere</p>",
    );
    await wait(
      "fixture.disks.beta[fixture.artboard] === '<p>Unrelated unsaved board</p>'",
    );

    // A save in another window arrives while Home has an unsaved edit.
    await edit("<p>Local concurrent edit</p>");
    await run(`fixture.disks.beta["design/Draft/External.dc.html"] = "<p>Concurrent external edit</p>";
      const bus = new BroadcastChannel("apex-design-saves");
      bus.postMessage({key: JSON.stringify(["deck-design-draft","beta","/beta",fixture.manifest]), files:["External.dc.html"]});
      bus.close();`);
    await wait('fixture.context()?.files[fixture.artboard] === "<p>Local concurrent edit</p>" && !fixture.context().dirty && fixture.context().files["design/Draft/External.dc.html"] === "<p>Concurrent external edit</p>"');
    const revisions = await run(`(async () => {
      const {readRevisions} = await import("/src/designRevisions.ts");
      return readRevisions(JSON.stringify(["deck-design-draft","beta","/beta",fixture.manifest]));
    })()`);
    assert.deepEqual(revisions.filter(row => row.files["Home.dc.html"] === "<p>Local concurrent edit</p>").map(row => row.files["External.dc.html"]), ["<p>Concurrent external edit</p>"]);

    await click("Outline");
    await run("document.querySelector('.dl-outline button').click()");
    await wait("fixture.context()?.selection?.path");
    await click("External.dc.html");
    await wait("fixture.context()?.artboardId === 'external' && fixture.context().selection === null");

    // Two simultaneous writers keep independent drafts. Destroy each native
    // window before autosave, then reopen both drafts from the owner.
    const children = [];
    for (const name of ["First", "Second"]) {
      win = newWindow();
      children.push(win);
      await win.loadURL(process.env.DESIGN_TEST_URL);
      await wait("document.querySelector('.design-board-frame')");
      await installControls();
      await enterCode();
      // An external change prevents autosave from retiring the first draft
      // while we open and edit the second window.
      await run("fixture.changeDisk('<p>Agent edit</p>')");
      await edit("<p>" + name + " window draft</p>");
      await wait("fixture.context()?.dirty");
      assert.equal(
        await run("fixture.disks.alpha[fixture.artboard]"),
        "<p>Agent edit</p>",
      );
    }
    // Open while Chromium still holds both leases. A fast reopen may take
    // this same path before destruction releases the old renderer's lock.
    win = owner;
    await run("fixture.openDesign('alpha')");
    await wait("fixture.context()?.host === 'alpha' && !fixture.context()?.dirty");
    const held = await run(`navigator.locks.query().then(({held}) => held.filter(lock => lock.name.startsWith("apex-design-pending:")).map(lock => lock.name))`);
    children[1].destroy();
    children[0].destroy();
    await wait(`navigator.locks.query().then(({held:remaining}) => ${JSON.stringify(held)}.filter(name => remaining.some(lock => lock.name === name)).length === 1)`);
    await run("window.dispatchEvent(new Event('focus'))");
    await wait("[...document.querySelectorAll('button')].some(button => button.textContent === 'Recover another draft')");
    await click("Recover another draft");
    const recovered = new Set();
    for (let i = 0; i < 2; i++) {
      await wait(
        "fixture.context()?.dirty && fixture.context().files[fixture.artboard]?.includes('window draft')",
      );
      recovered.add(await run("fixture.context().files[fixture.artboard]"));
      await wait(
        "document.querySelector('.de-conflict strong')?.textContent.includes('Home.dc.html')",
      );
      await click("Use disk version");
      await wait("!fixture.context()?.dirty");
      if (!i) await click("Recover another draft");
    }
    assert.deepEqual([...recovered].sort(), [
      "<p>First window draft</p>",
      "<p>Second window draft</p>",
    ]);
    console.log(
      "Destroyed windows recovered independently; manifest adoption loaded external board and retained dirty source",
    );
    console.log(
      "Editor saves, undo/redo, external conflict, reopen, manifest retry, prototype and pinned design passed",
    );
    // Close the journal while both writes are pending, exactly when a
    // superseded WAL can outlive a successful IndexedDB commit.
    const quotaRecovery = await run(`(async () => {
      const { openDraftJournal } = await import("/src/designDraftJournal.ts");
      const open = scope => openDraftJournal(scope, () => false);
      const data = value => ({files:{board:value},base:{board:"base"}});
      const small = await open("quota-write");
      const original = small.write(data("first"));
      const source = "x".repeat(384 * 1024);
      const boards = Object.fromEntries(Array.from({length:16}, (_, i) => ["board-" + i, source + i]));
      const clock = Date.now;
      let large;
      try {
        Date.now = () => 1;
        large = small.write({files:boards, base:{}});
      } finally { Date.now = clock; }
      small.release();
      await Promise.all([original, large]);
      const reopened = await open("quota-write");
      const latest = Object.entries(boards).every(([file, contents]) => reopened.draft?.files[file] === contents);
      reopened.release();

      const removing = await open("quota-clear");
      const initial = removing.write(data("retired"));
      const setItem = Storage.prototype.setItem;
      let clear;
      try {
        Storage.prototype.setItem = () => { throw new DOMException("Storage full", "QuotaExceededError"); };
        clear = removing.write({files:{},base:{}});
      } finally {
        Storage.prototype.setItem = setItem;
        removing.release();
      }
      await Promise.all([initial, clear]);
      const retired = await open("quota-clear");
      const cleared = retired.draft === undefined;
      retired.release();
      return { latest, cleared };
    })()`);
    assert.deepEqual(quotaRecovery, { latest: true, cleared: true });
    console.log("Quota recovery retained the latest edit and clear after releasing the writer");
    const undoCoalescing = await run(`(async () => {
      const { recordDesignEdit, UNDO_COALESCE_MS } = await import("/src/designWorkspace.ts");
      const state = { undo: [], redo: [], last: null };
      let current = { "Home.dc.html": "v0" };
      // 10 distinct edits > 500ms apart create 10 undo entries.
      for (let i = 1; i <= 10; i++) {
        current = recordDesignEdit(state, current, { "Home.dc.html": "v" + i }, i * (UNDO_COALESCE_MS + 100));
      }
      const beforeDrag = state.undo.length;
      // 60 rapid edits <= 500ms apart coalesce into a single undo entry.
      let t = 20_000;
      for (let i = 1; i <= 60; i++) {
        t += 20;
        current = recordDesignEdit(state, current, { "Home.dc.html": "drag-" + i }, t);
      }
      const afterDrag = state.undo.length;
      const dragBase = state.undo[state.undo.length - 1]["Home.dc.html"];
      // Dragging back to the exact starting state removes the redundant step.
      current = recordDesignEdit(state, current, { "Home.dc.html": "v10" }, t + 20);
      const afterReturn = state.undo.length;
      const lastCleared = state.last === null;
      // Editing a different file set within 500ms starts a new undo step.
      current = recordDesignEdit(state, current, { "Home.dc.html": "v11" }, t + 40);
      current = recordDesignEdit(state, current, { "Home.dc.html": "v12", "canvas.json": "m2" }, t + 60);
      const afterDifferentFiles = state.undo.length;
      // A backwards clock jump starts a fresh undo step rather than coalescing.
      current = recordDesignEdit(state, current, { "Home.dc.html": "v13", "canvas.json": "m3" }, t + 10);
      const afterBackwardsClock = state.undo.length;
      return { beforeDrag, afterDrag, dragBase, afterReturn, lastCleared, afterDifferentFiles, afterBackwardsClock };
    })()`);
    assert.deepEqual(undoCoalescing, {
      beforeDrag: 10,
      afterDrag: 11,
      dragBase: "v10",
      afterReturn: 10,
      lastCleared: true,
      afterDifferentFiles: 12,
      afterBackwardsClock: 13,
    });
    console.log("Undo coalescing preserved history, split different files, and cleaned round-trips");
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
});
