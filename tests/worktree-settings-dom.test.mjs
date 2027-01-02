import test from "node:test";
import { withAppearanceApp } from "./helpers/appearance-app.mjs";

test("Settings opens Worktrees and saves the cleanup preference", {timeout: 180000}, async () => {
  const projects = {
    name: "worktree-inventory-fixture", enforce: "pre",
    transform(code, id) {
      if (!id.endsWith("/src/backend.ts")) return;
      return code.replace('worktreeRemove: async () => { throw new Error("Worktrees aren\'t available in the browser demo"); }',
        'worktreeRemove: async () => { throw new Error(window.refusal); }')
      .replace("worktreeManaged: async () => []", `worktreeManaged: async () => [
        {project: "/projects/deck", path: "/home/user/.deck/worktrees/deck/feature", branch: "feature", managed: true},
        {project: "/projects/deck", path: "/projects/deck-worktrees/existing", branch: "existing", managed: false}
      ]`);
    },
  };
  await withAppearanceApp("worktree-settings", `
    await until('!!document.querySelector(".rail-controls [aria-label=Settings]")');
    await run('document.querySelector(".rail-controls [aria-label=Settings]").click()');
    await until('!!document.querySelector(".settings .nav-item")');
    await run('[...document.querySelectorAll(".settings .nav-item")].find(el=>el.textContent.includes("Code")).click()');
    await until('!!document.getElementById("open-worktrees")'); await run('document.getElementById("open-worktrees").click()');
    await until('!!document.querySelector(".wt-settings input[type=number]")');
    assert.equal(await run('document.querySelector(".wt-settings input[type=number]").value'), '15');
    assert.deepEqual(await run('[...document.querySelectorAll(".wt-settings [role=switch]")].map(el=>el.checked)'), [false,true,true]);
    assert.equal(await run('document.querySelector(".wt-settings input[type=text]").placeholder'), '~/.deck/worktrees');
    await until('document.querySelector(".wt-settings").innerText.includes("Discovered")');
    assert.deepEqual(await run('[...document.querySelectorAll(".wt-settings .mono")].map(el=>[el.textContent,el.closest(".settings-row").innerText.includes("Delete")])'),
      [['/home/user/.deck/worktrees/deck/feature', true], ['/projects/deck-worktrees/existing', false]]);
    await shot("worktree-settings");
    await run('window.confirm = () => true; 0');
    const remove = async refusal => {
      await run('window.refusal = ' + JSON.stringify(refusal) + '; [...document.querySelectorAll(".wt-settings button")].find(b => b.textContent === "Delete").click()');
    };
    const status = 'document.querySelector(".wt-settings [role=status]")?.textContent';
    await remove("Unlock this worktree before pruning it.");
    await until(status + ' === "Unlock this worktree before pruning it."');
    await remove("fatal: /private/repo: permission denied");
    await until(status + '?.startsWith("Couldn’t delete this worktree.")');
    assert.equal(await run('document.body.innerText.includes("/private/repo")'), false);
    await run('document.querySelectorAll(".wt-settings [role=switch]")[1].click()');
    await until('document.querySelector(".wt-settings input[type=number]").disabled');
    await until('JSON.parse(localStorage.getItem("apex-deck.demo.settings.v1"))?.worktrees?.cleanup === false');
    await run('document.querySelectorAll(".wt-settings .inline-options button")[1].click()');
    await until('document.querySelector(".wt-settings").innerText.includes("Add environment")');
  `, { plugins: [projects], width: 1280, height: 1100, timeoutMs: 80000, offscreen: true });
});
