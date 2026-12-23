import test from "node:test";
import { withAppearanceApp } from "./helpers/appearance-app.mjs";

test("Settings opens Worktrees and saves the cleanup preference", {timeout: 180000}, async () => {
  await withAppearanceApp("worktree-settings", `
    await until('!!document.querySelector(".rail-controls [aria-label=Settings]")');
    await run('document.querySelector(".rail-controls [aria-label=Settings]").click()');
    await until('!!document.querySelector(".settings .nav-item")');
    await run('[...document.querySelectorAll(".settings .nav-item")].find(el=>el.textContent.includes("Worktrees")).click()');
    await until('!!document.querySelector(".wt-settings input[type=number]")');
    assert.equal(await run('document.querySelector(".wt-settings input[type=number]").value'), '15');
    assert.deepEqual(await run('[...document.querySelectorAll(".wt-settings [role=switch]")].map(el=>el.checked)'), [false,true,true]);
    await shot("worktree-settings");
    await run('document.querySelectorAll(".wt-settings [role=switch]")[1].click()');
    await until('document.querySelector(".wt-settings input[type=number]").disabled');
    await until('JSON.parse(localStorage.getItem("apex-deck.demo.settings.v1"))?.worktrees?.cleanup === false');
    await run('document.querySelectorAll(".wt-settings .inline-options button")[1].click()');
    await until('document.querySelector(".wt-settings").innerText.includes("Add environment")');
  `, { width: 1280, height: 960, timeoutMs: 80000, offscreen: true });
});
