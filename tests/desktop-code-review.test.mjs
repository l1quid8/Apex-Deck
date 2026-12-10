import test from "node:test";
import { withAppearanceApp } from "./helpers/appearance-app.mjs";

function installFixture(backend) {
  const names = ["Deck", "Empty", "Notes"];
  const projects = names.map(name => ({ id: name, name, path: "/fixture/" + name }));
  projects.push({ id: "Remote", name: "Remote", hostId: "offline", path: "/fixture/Deck" });
  localStorage.setItem("apex-deck.workspaces.v1", JSON.stringify(projects));
  const checkout = { repo: "fixture/deck", root: projects[0].path, branch: "feature", head: "a".repeat(40), generation: 9 };
  const original = backend.call.bind(backend);
  // GitHub has cleared a previously blocked workflow.
  let phase = "blocked";
  window.reviewRequired = false;
  window.diffReads = 0;
  const idleListeners = new Set();
  const subscribe = backend.onRoomEvent.bind(backend);
  backend.onRoomEvent = async cb => {
    const off = await subscribe(cb);
    idleListeners.add(cb);
    return () => { idleListeners.delete(cb); off(); };
  };
  window.finishReviewTurn = () => idleListeners.forEach(cb => cb("room", { type: "idle" }));
  window.metadata = "first";
  window.reads = [];
  window.writes = [];
  backend.call = async (cmd, args) => {
    if (cmd === "project_triage_queue") {
      window.reads.push(args.root);
      if (window.readFailure) throw new Error("Host temporarily unavailable");
      // A host built before Code Review: serde names every command it knows.
      if (window.oldHost) throw new Error("unknown variant `project_triage_queue`, expected one of `provenance_execute`, `session_load`");
      if (args.root === projects[2].path) throw new Error("fatal: not a git repository");
      if (args.root === projects[1].path) return { repository: "fixture/empty", items: [], truncated: false };
      const item = { number: 7, updatedAt: window.metadata, title: window.metadata, roomId: "room", head: window.newHead || checkout.head, branch: checkout.branch,
        base: "main", baseHead: "b".repeat(40), checks: window.checkState ?? "passed",
        checkDetails: window.checkDetails ?? { total: 4, passed: 4, failed: 0, firstFailedName: null },
        mergeState: "CLEAN", mergeReady: (window.checkState ?? "passed") === "passed" && !window.reviewRequired && phase !== "checks",
        needsAttention: true, viewerIsAuthor: true, reviewRequested: false, canMerge: true,
        additions: 1, deletions: 0, author: "builder", workflow: { ...checkout, phase, pr: 7, detail: "" } };
      if (window.dedicated === "work") item.title = "Dedicated Work review";
      if (window.dedicated) item.reviewRequests = [{ roomId: window.dedicated === "work" ? "new-work-review" : "new-review", reviewerName: "Negron", status: "passed" }];
      if (window.reviewRequired) {
        item.mergeState = "BLOCKED";
        item.mergeReady = false;
        item.review = "APPROVED"; // Another reviewer has approved; the viewer may still submit a review.
        item.viewerIsAuthor = false;
      }
      if (window.noCi) {
        // A repository without CI: GitHub reports no checks on either commit and calls both clean.
        Object.assign(item, { checks: "none", checkDetails: null, mergeReady: phase !== "checks" });
        const bare = { number: 13, updatedAt: "2026-12-09", title: "No CI PR", roomId: null, workflow: null,
          head: "3".repeat(40), branch: "feat/no-ci", base: "main", baseHead: "e".repeat(40),
          checks: "none", checkDetails: null, mergeState: "CLEAN", mergeReady: true, needsAttention: true, review: "",
          reviewRequested: false, canMerge: true, viewerIsAuthor: true, author: "builder", additions: 1, deletions: 0 };
        return { repository: checkout.repo, items: window.directMerge?.number === 13 ? [item] : [bare, item], truncated: false };
      }
      if (window.unlinkedPr && !window.unlinkedMerged) {
        const unlinked = { number: 8, updatedAt: "2026-12-03", title: "Unlinked green PR", roomId: null, workflow: null,
          head: "d".repeat(40), branch: "feat/unlinked", base: "main", baseHead: "e".repeat(40),
          checks: "passed", checkDetails: { total: 4, passed: 4, failed: 0, firstFailedName: null },
          mergeState: "CLEAN", mergeReady: true, needsAttention: true, review: "", reviewRequested: false,
          canMerge: true, viewerIsAuthor: true, author: "builder", additions: 3, deletions: 1 };
        const needsReview = { number: 9, updatedAt: "2026-12-03", title: "Collaborator review PR", roomId: null, workflow: null,
          head: "f".repeat(40), branch: "feat/collab", base: "main", baseHead: "e".repeat(40),
          checks: "passed", checkDetails: { total: 4, passed: 4, failed: 0, firstFailedName: null },
          mergeState: "CLEAN", mergeReady: true, needsAttention: true, review: "", reviewRequested: true,
          canMerge: true, viewerIsAuthor: false, author: "teammate", additions: 2, deletions: 0 };
        const passedNotReady = { number: 10, updatedAt: "2026-12-03", title: "Reviewed failing PR", roomId: null, workflow: null,
          head: "0".repeat(40), branch: "feat/failing", base: "main", baseHead: "e".repeat(40),
          checks: "failed", checkDetails: { total: 4, passed: 3, failed: 1, firstFailedName: "ci" },
          mergeState: "CLEAN", mergeReady: false, needsAttention: true, review: "", reviewRequested: false,
          reviewRequests: [{ roomId: "review-10", reviewerName: "Jigga", status: "passed" }],
          canMerge: true, viewerIsAuthor: true, author: "builder", additions: 1, deletions: 1 };
        const conflicting = { number: 11, updatedAt: "2026-12-03", title: "Conflicting green PR", roomId: null, workflow: null,
          head: "1".repeat(40), branch: "feat/conflict", base: "main", baseHead: "e".repeat(40),
          checks: "passed", checkDetails: { total: 4, passed: 4, failed: 0, firstFailedName: null },
          mergeState: "DIRTY", mergeReady: false, needsAttention: true, review: "", reviewRequested: false,
          canMerge: true, viewerIsAuthor: true, author: "builder", additions: 2, deletions: 2 };
        const draft = { number: 12, updatedAt: "2026-12-03", title: "Draft PR", roomId: null, workflow: null, draft: !window.markedReady,
          head: "2".repeat(40), branch: "feat/draft", base: "main", baseHead: "e".repeat(40),
          checks: "passed", checkDetails: { total: 4, passed: 4, failed: 0, firstFailedName: null },
          mergeState: window.markedReady ? "CLEAN" : "DRAFT", mergeReady: false, needsAttention: true, review: "", reviewRequested: false,
          canMerge: true, viewerIsAuthor: true, author: "builder", additions: 1, deletions: 0 };
        return { repository: checkout.repo, items: [unlinked, needsReview, passedNotReady, item, conflicting, draft], truncated: false };
      }
      return { repository: checkout.repo, items: [item], truncated: false };
    }
    if (cmd === "chat_list" && window.dedicated) return { rooms: [{
      id: window.dedicated === "work" ? "new-work-review" : "new-review", kind: window.dedicated === "work" ? "work" : "chat", cwd: "/fixture/Deck", title: "Review PR #7", participants: [], updatedAt: Date.now(),
    }] };
    if (cmd === "project_triage_reviewers") return { reviewers: [
      { id: "thread:disabled", name: "Disabled", provider: "Codex", model: "GPT", access: "read", linked: true, eligible: false, reason: "Provider disabled", destination: "Group chat" },
      { id: "thread:n", name: "Negron", provider: "Claude Code", model: "Sonnet", access: "full", linked: true, eligible: true, destination: "Group chat" },
    ] };
    if (cmd === "project_triage_dispatch_review") {
      window.reviewDispatch = args;
      return { roomId: "room", reviewerName: "Negron", status: "requested" };
    }
    if (cmd === "project_triage_diff") {
      window.diffReads++;
      return { text: "+line", truncated: false };
    }
    if (cmd === "project_triage_review") {
      window.approval = args;
      return;
    }
    if (cmd === "project_triage_merge") {
      window.directMerge = args;
      window.unlinkedMerged = true;
      return { number: args.number, base: "main", sha: "99999999aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", message: `Merged PR #${args.number} into main at 99999999.` };
    }
    if (cmd === "project_triage_ready") {
      window.readyArgs = args;
      window.markedReady = true;
      return { number: args.number, message: `PR #${args.number} is ready for review.` };
    }
    if (cmd === "room_thread_git_action") {
      window.writes.push(args);
      phase = args.action.kind === "merge_ready" ? "checks" : "cancelled";
      return { message: "Recorded." };
    }
    return original(cmd, args);
  };
}

test("desktop project menu uses cached eligibility and sends linked merge and cancel for the displayed checkout", async () => {
  const fixture = {
    name: "desktop-review-fixture", enforce: "pre",
    transform(code, id) {
      if (id.endsWith("/src/main.tsx")) return `import { getBackend } from "./backend";
        (${installFixture.toString()})(await getBackend());
        ${code}`;
    },
  };
  await withAppearanceApp("desktop-code-review", String.raw`
    const click = selector => run('document.querySelector('+JSON.stringify(selector)+').click()');
    const menu = '[role="menuitem"][data-key="code-review"]';
    await until("window.reads.length === 3 && document.querySelector('.project-review-count')");
    assert.equal(await run("document.querySelectorAll('.project-review-count').length"), 1);
    const dismissMenu = () => run("window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))");
    await click('[aria-label="More for Remote"]');
    assert.equal(await run("document.querySelector('[data-key=code-review]').disabled"), true);
    assert.match(await run("document.querySelector('[data-key=code-review]').title"), /Reconnect/);
    await dismissMenu();
    await click('[aria-label="More for Notes"]');
    assert.equal(await run("document.querySelector('[data-key=code-review]').disabled"), true);
    assert.match(await run("document.querySelector('[data-key=code-review]').title"), /GitHub repository/);
    await dismissMenu();
    await click('[aria-label="More for Deck"]');
    assert.match(await run("document.querySelector('[data-key=code-review]').textContent"), /1 needs you/);
    assert.equal(await run("window.reads.length"), 3);
    await click(menu);
    const action = ".cr-actions .primary";
    await until("document.querySelector('.cr-actions .primary:not(:disabled)')?.textContent === 'Merge to main'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Ready to merge");
    assert.equal(await run("document.querySelector('.cr-check').textContent"), "Checks 4/4");
    await click(action);
    await until("document.querySelector('.cr-actions .git-primary:disabled')?.textContent === 'Waiting for checks…'");
    await click('[aria-label="Cancel merge"]');
    await until("window.writes.length === 2");
    const checkout = {root:'/fixture/Deck',branch:'feature',repo:'fixture/deck',head:'a'.repeat(40),generation:9};
    assert.deepEqual(await run("window.writes"), [
      {id:'room', action:{kind:'merge_ready', expected:{checkout, pr:7}}},
      {id:'room', action:{kind:'cancel_merge', expected:checkout}},
    ]);
    await run("window.reviewRequired = true");
    await click('[aria-label="Refresh pull requests"]');
    await until("[...document.querySelectorAll('.cr-actions button')].some(b => b.textContent==='Merge to main' && b.disabled)");
    await run("[...document.querySelectorAll('.cr-actions button')].find(b => b.textContent==='Approve').click()");
    await until("window.approval?.event === 'APPROVE'");
    assert.equal(await run("window.approval.number"), 7);
    await until("document.querySelector('.cr-file') && !document.querySelector('.cr-note').disabled");
    await run("document.querySelector('.cr-file').open = false; window.before = window.diffReads; window.metadata = 'updated'");
    await run("window.checkState = 'failed'; window.checkDetails = {total:4, passed:3, failed:1, firstFailedName:'menu-pos.test'}; window.finishReviewTurn()");
    await until("document.querySelector('.cr-content h2').textContent === 'updated'");
    assert.equal(await run("document.querySelector('.cr-check').textContent"), "1 check failing · menu-pos.test");
    await click(".cr-ask-review");
    await until("document.querySelectorAll('.cr-reviewer-row').length === 2");
    assert.equal(await run("document.querySelector('.cr-ask-review').textContent"), "Ask an Agent ▾");
    assert.ok(await run("document.querySelector('.cr-reviewer-row').disabled"));
    await click(".cr-reviewer-row:not(:disabled)");
    assert.equal(await run("document.querySelector('.cr-review-destination').textContent"), "Linked thread · Group chat · Full access");
    await run("document.querySelector('.cr-reviewer-picker textarea').focus()");
    await win.webContents.insertText("Check the retry");
    await click(".cr-review-send");
    await until("document.querySelector('.cr-review-receipt')?.textContent.includes('Negron')");
    assert.deepEqual(await run("window.reviewDispatch"), {root:'/fixture/Deck',repository:'fixture/deck',number:7,baseHead:'b'.repeat(40),head:'a'.repeat(40),reviewer:'thread:n',body:'Check the retry'});
    await run("window.checkState = 'pending'; window.checkDetails = {total:4, passed:2, failed:0, firstFailedName:null}; window.finishReviewTurn()");
    await until("document.querySelector('.cr-check').textContent === 'Checks pending'");
    assert.equal(await run("window.diffReads"), await run("window.before"));
    assert.equal(await run("document.querySelector('.cr-file').open"), false);
    await run("[...document.querySelectorAll('.cr-actions button')].find(b => b.textContent==='Comment').click()");
    await run("document.querySelector('.cr-dock textarea').focus()");
    await win.webContents.insertText("Keep this draft");
    await run("window.readFailure = true");
    await click('[aria-label="Refresh pull requests"]');
    await until("document.querySelector('.code-review [role=alert]')?.textContent.includes('Host temporarily unavailable')");
    assert.equal(await run("document.querySelector('.cr-dock textarea')?.value"), "Keep this draft");
    assert.equal(await run("document.querySelector('.cr-actions .primary').disabled"), true);
    assert.equal(await run("document.querySelector('.cr-file').open"), false);
    await run("window.readFailure = false");
    await run("window.newHead = 'c'.repeat(40)");
    await click('[aria-label="Refresh pull requests"]');
    await until("window.diffReads > window.before && document.querySelector('.cr-dock textarea')?.value === 'Keep this draft'");
    await run("[...document.querySelectorAll('.ws-name')].find(e=>e.textContent.trim()==='Empty').click()");
    await until("document.querySelector('.cr-empty')?.textContent.includes('fixture/empty')");
    assert.ok(await run("document.querySelector('.rail').getBoundingClientRect().width > 0"));
    // The host behind an already-loaded empty queue turns out to predate Code Review.
    await run("window.oldHost = true");
    await click('[aria-label="Refresh pull requests"]');
    // LOCAL_HOST_NAME: "This PC" on Windows.
    const outdated = (process.platform === "win32" ? "This PC" : "This Mac") + " needs an Apex Deck update to use Code Review.";
    await until("document.querySelector('.code-review [role=alert]')?.textContent === " + JSON.stringify(outdated));
    assert.equal(await run("!!document.querySelector('.code-review .cr-empty')"), false);
    await click('[aria-label="More for Empty"]');
    assert.equal(await run("document.querySelector('[data-key=code-review]').disabled"), true);
    assert.equal(await run("document.querySelector('[data-key=code-review]').title"), outdated);
    await dismissMenu();
    await run("window.oldHost = false");
    await click('[aria-label="Close Code Review"]');
    await until("!document.querySelector('.code-review') && document.querySelector('main.canvas').getBoundingClientRect().width > 0");
    await run("window.dedicated = true");
    await click('[aria-label="More for Deck"]');
    await click(menu);
    await click('[aria-label="Refresh pull requests"]');
    await until("document.querySelector('.cr-review-receipt')?.textContent.includes('Review passed')");
    await click(".cr-review-receipt button");
    await until("document.querySelector('[data-pane-id=new-review]')?.getAttribute('aria-label') === 'Chat: Review PR #7'");
    await click('[aria-label="Close Review PR #7"]');
    await run("window.dedicated = 'work'");
    await click('[aria-label="More for Deck"]');
    await click(menu);
    await click('[aria-label="Refresh pull requests"]');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Dedicated Work review'");
    await click(".cr-review-receipt button");
    await until("document.querySelector('[data-pane-id=new-work-review]') && !document.querySelector('.code-review')");
    // Unlinked green PR shows Ready to merge (not Needs review) and merges directly without a Deck review.
    await run("window.dedicated = false; window.reviewRequired = false; window.checkState = 'passed'; window.unlinkedPr = true");
    await click('[aria-label="More for Deck"]');
    await click(menu);
    await click('[aria-label="Refresh pull requests"]');
    await until("document.querySelector('[aria-label=\"Choose pull request\"]')?.textContent.includes('of 6')");
    await click('[aria-label="Choose pull request"]');
    await until("document.querySelector('.cr-picker section strong')?.textContent === 'Ready to merge · 2'");
    await run("[...document.querySelectorAll('.cr-pick-card')].find(el => el.textContent.includes('Unlinked green PR')).click()");
    await until("document.querySelector('.cr-content h2')?.textContent === 'Unlinked green PR'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Ready to merge");
    await click('[aria-label="Next pull request"]');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Collaborator review PR'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Needs review");
    await click('[aria-label="Next pull request"]');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Reviewed failing PR'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Review passed");
    // A PR that conflicts with main says so in the picker and on its status pill, not only under Merge.
    await click('[aria-label="Choose pull request"]');
    const conflictRow = "[...document.querySelectorAll('.cr-pick-card')].find(el => el.textContent.includes('Conflicting green PR'))";
    assert.match(await run(conflictRow + ".querySelector('small').textContent"), /· Merge conflicts$/);
    // The warm colour must beat the picker's generic span colour rule.
    assert.notEqual(await run(conflictRow + ".querySelector('.cr-pick-conflict') && getComputedStyle(" + conflictRow + ".querySelector('.cr-pick-conflict')).color"), await run("getComputedStyle(" + conflictRow + ".querySelector('small')).color"));
    assert.doesNotMatch(await run("[...document.querySelectorAll('.cr-pick-card')].find(el => el.textContent.includes('Unlinked green PR')).textContent"), /Merge conflicts/);
    await run(conflictRow + '.click()');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Conflicting green PR'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Merge conflicts");
    assert.equal(await run("document.querySelector('.cr-state').classList.contains('cr-state-conflict')"), true);
    assert.equal(await run("[...document.querySelectorAll('.code-review small')].some(el => el.textContent === 'Resolve merge conflicts before merging.')"), true);
    // A non-draft PR offers no Ready for review button.
    assert.equal(await run("[...document.querySelectorAll('.cr-actions button')].some(b => b.textContent === 'Ready for review')"), false);
    // A draft PR can be taken out of draft from Code Review, pinned to the revision shown.
    await click('[aria-label="Next pull request"]');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Draft PR'");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Draft");
    await until("[...document.querySelectorAll('.cr-actions button')].some(b => b.textContent === 'Ready for review' && !b.disabled)");
    await run("[...document.querySelectorAll('.cr-actions button')].find(b => b.textContent === 'Ready for review').click()");
    await until("document.querySelector('.cr-notice')?.textContent === 'PR #12 is ready for review.'");
    assert.deepEqual(await run("window.readyArgs"), { root: '/fixture/Deck', repository: 'fixture/deck', number: 12, baseHead: 'e'.repeat(40), head: '2'.repeat(40) });
    await until("document.querySelector('.cr-state').textContent === 'Open'");
    assert.equal(await run("[...document.querySelectorAll('.cr-actions button')].some(b => b.textContent === 'Ready for review')"), false);
    await click('[aria-label="Choose pull request"]');
    await run("[...document.querySelectorAll('.cr-pick-card')].find(el => el.textContent.includes('Reviewed failing PR')).click()");
    await until("document.querySelector('.cr-content h2')?.textContent === 'Reviewed failing PR'");
    await click('[aria-label="Previous pull request"]');
    await click('[aria-label="Previous pull request"]');
    await until("document.querySelector('.cr-content h2')?.textContent === 'Unlinked green PR'");
    await until("document.querySelector('.cr-actions .git-primary:not(:disabled)')?.textContent === 'Merge to main'");
    await click('.cr-actions .git-primary');
    await until("window.directMerge?.number === 8 && document.querySelector('.cr-notice')?.textContent.includes('Merged PR #8 into main at 99999999.')");
    assert.deepEqual(await run("window.directMerge"), { root: '/fixture/Deck', repository: 'fixture/deck', number: 8, baseHead: 'e'.repeat(40), head: 'd'.repeat(40) });
  `, { plugins: [fixture] });
});

test("Code Review merges pull requests in a repository without CI checks", async () => {
  const fixture = {
    name: "desktop-review-fixture", enforce: "pre",
    transform(code, id) {
      if (id.endsWith("/src/main.tsx")) return `import { getBackend } from "./backend";
        (${installFixture.toString()})(await getBackend());
        ${code}`;
    },
  };
  await withAppearanceApp("desktop-code-review-no-ci", String.raw`
    const click = selector => run('document.querySelector('+JSON.stringify(selector)+').click()');
    await run("window.noCi = true");
    await until("window.reads.length === 3 && document.querySelector('.project-review-count')");
    await click('[aria-label="More for Deck"]');
    await click('[role="menuitem"][data-key="code-review"]');
    await click('[aria-label="Refresh pull requests"]');
    await until("document.querySelector('[aria-label=\"Choose pull request\"]')?.textContent.includes('of 2')");
    await click('[aria-label="Choose pull request"]');
    await run("[...document.querySelectorAll('.cr-pick-card')].find(el => el.textContent.includes('No CI PR')).click()");
    await until("document.querySelector('.cr-content h2')?.textContent === 'No CI PR'");
    assert.equal(await run("document.querySelector('.cr-check').textContent"), "No checks");
    assert.equal(await run("document.querySelector('.cr-state').textContent"), "Ready to merge");
    await until("document.querySelector('.cr-actions .git-primary:not(:disabled)')?.textContent === 'Merge to main'");
    assert.equal(await run("[...document.querySelectorAll('.code-review small')].some(el => /passing checks/.test(el.textContent))"), false);
    await click('.cr-actions .git-primary');
    await until("window.directMerge?.number === 13 && document.querySelector('.cr-notice')?.textContent.includes('Merged PR #13 into main')");
    assert.deepEqual(await run("window.directMerge"), { root: '/fixture/Deck', repository: 'fixture/deck', number: 13, baseHead: 'e'.repeat(40), head: '3'.repeat(40) });
    // The agent's pull request in the same repository merges through its thread.
    await until("document.querySelector('.cr-content h2')?.textContent === 'first'");
    assert.equal(await run("document.querySelector('.cr-check').textContent"), "No checks");
    await until("document.querySelector('.cr-actions .git-primary:not(:disabled)')?.textContent === 'Merge to main'");
    await click('.cr-actions .git-primary');
    await until("window.writes.length === 1");
    const checkout = {root:'/fixture/Deck',branch:'feature',repo:'fixture/deck',head:'a'.repeat(40),generation:9};
    assert.deepEqual(await run("window.writes"), [{id:'room', action:{kind:'merge_ready', expected:{checkout, pr:7}}}]);
  `, { plugins: [fixture] });
});
