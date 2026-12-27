import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { isRemoteWorkerQuestion, remoteQuestionLine } from '../src/phone/alfredQuestion.ts';
const require = createRequire(import.meta.url);
const { transform } = require('sucrase');

const tick = () => new Promise((resolve) => setImmediate(resolve));
const defer = () => { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; };

function createRenderer() {
  const stores = new Map();
  let currentStore = null;
  let cursor = 0;
  let pendingEffects = [];

  const slot = (make) => {
    const i = cursor++;
    if (!(i in currentStore.slots)) currentStore.slots[i] = make();
    return currentStore.slots[i];
  };

  const hooks = {
    useState(initial) {
      const s = slot(() => ({ value: typeof initial === 'function' ? initial() : initial }));
      const set = (next) => { s.value = typeof next === 'function' ? next(s.value) : next; };
      return [s.value, set];
    },
    useRef(initial) { return slot(() => ({ current: initial })); },
    useEffect(fn, deps) {
      const s = slot(() => ({ deps: undefined, cleanup: undefined, mounted: false }));
      const changed = !s.mounted || !deps || !s.deps || deps.length !== s.deps.length
        || deps.some((d, idx) => !Object.is(d, s.deps[idx]));
      if (changed) {
        s.deps = deps;
        s.mounted = true;
        pendingEffects.push(() => {
          if (typeof s.cleanup === 'function') s.cleanup();
          s.cleanup = fn();
        });
      }
    },
  };

  function expand(node, path) {
    if (Array.isArray(node)) return node.map((child, idx) => expand(child, `${path}[${idx}]`));
    if (!node || typeof node !== 'object') return node;
    if (typeof node.type === 'function') {
      const key = node.key != null ? `${path}:${node.type.name}#${node.key}` : `${path}:${node.type.name}`;
      let store = stores.get(key);
      if (!store) { store = { slots: [] }; stores.set(key, store); }
      const prevStore = currentStore;
      const prevCursor = cursor;
      currentStore = store;
      cursor = 0;
      let rendered;
      try { rendered = node.type(node.props ?? {}); }
      finally { currentStore = prevStore; cursor = prevCursor; }
      return expand(rendered, key);
    }
    if (!node.props) return node;
    const props = { ...node.props };
    for (const field of ['children', 'actions', 'note', 'lead']) {
      if (field in props) props[field] = expand(props[field], `${path}.${field}`);
    }
    return { ...node, props };
  }

  function render(Component, props = {}) {
    pendingEffects = [];
    const tree = expand({ type: Component, props }, 'root');
    const effects = pendingEffects;
    pendingEffects = [];
    for (const runEffect of effects) runEffect();
    return tree;
  }

  function unmount() {
    for (const store of stores.values()) {
      for (const s of store.slots) {
        if (s && typeof s.cleanup === 'function') s.cleanup();
      }
    }
    stores.clear();
  }

  return { hooks, render, unmount };
}

const nodes = (tree) => {
  const out = [];
  const walk = (n) => {
    if (Array.isArray(n)) return n.forEach(walk);
    if (!n || typeof n !== 'object') return;
    out.push(n);
    walk(n.props?.children);
    walk(n.props?.actions);
    walk(n.props?.note);
    walk(n.props?.lead);
  };
  walk(tree);
  return out;
};

const textOf = (node) => {
  if (node == null || typeof node === 'boolean') return '';
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(textOf).join('');
  if (typeof node === 'object') {
    return [node.props?.title, node.props?.label, node.props?.note, node.props?.children, node.props?.actions].map(textOf).join(' ');
  }
  return '';
};

const pathBase = (p) => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || p;

function loadMachines(alfredRef, renderer) {
  const runtime = require('react/jsx-runtime');
  const source = fs.readFileSync(new URL('../src/alfred/parts/Machines.tsx', import.meta.url), 'utf8')
    .replace(/\r\n/g, '\n')
    .replace(/^import .*;\n/gm, '')
    .replace(/^export default /gm, '')
    .replace(/^export (?=(const|function|type|interface)\b)/gm, '');
  const code = transform(source, { transforms: ['typescript', 'jsx'], jsxRuntime: 'automatic', production: true, disableESTransforms: true })
    .code.replace(/^import .*$/gm, '').replace(/\b_jsx(s?)\b/g, 'jsx$1').replace(/\b_Fragment\b/g, 'Fragment');

  // Stand-in kit Button mirrors the real kit: disabled when Alfred's machine is offline.
  const Button = (props) => runtime.jsx('button', {
    type: props.type ?? 'button',
    'data-kit-button': true,
    'data-kind': props.kind,
    'aria-label': props.label,
    disabled: Boolean(props.disabled || alfredRef.current.offline),
    onClick: props.onClick,
    children: props.children,
  });

  const scope = {
    ...runtime,
    ...renderer.hooks,
    useBackLayer: () => {},
    LOCAL_HOST_REFERENCE: 'this PC',
    pathBase,
    ago: (at, now = Date.now()) => {
      const m = Math.floor((now - at) / 60_000);
      return m < 1 ? 'just now' : `${m} min ago`;
    },
    short: (p) => p.replace(/^\/(Users|home)\/[^/]+/, '~'),
    useAlfred: () => alfredRef.current,
    Group: 'group',
    Row: 'row',
    Button,
    Confirm: 'confirm',
    Status: 'status',
    Note: 'note',
  };
  return new Function(...Object.keys(scope), `${code};return { Machines, MACHINE_ONLINE_WINDOW_MS, RESTART_LINE, machineStatus, applyProjectPatch, sameProject };`)(...Object.values(scope));
}

function makeHarness({
  phone = false,
  offline = false,
  demo = false,
  localHostId = 'pc-local',
  assistantHostId = 'vps-host',
  machineName = 'Studio VPS',
  alwaysAsk = [],
  machineThreadsProblem = undefined,
  savedAllow = null,
  workspaces = [
    { id: 'ws-1', name: 'apex-deck', path: 'C:\\Users\\tcald\\apex-deck' },
    { id: 'ws-2', name: 'web-app', path: 'C:\\Users\\tcald\\web-app' },
  ],
  recordMachines = [],
  onProjectsSet,
  onDisallow,
  onLinkThreads,
  onUnlink,
} = {}) {
  const renderer = createRenderer();
  const said = [];
  const localCalls = [];
  const hostCalls = [];
  let currentAllow = savedAllow ? structuredClone(savedAllow) : null;

  const localBackend = {
    demo: false,
    sessionLoad: async () => ({ workspaces }),
    call: async (cmd, args) => {
      localCalls.push([cmd, structuredClone(args)]);
      if (cmd === 'personal_machine_allowed') {
        return { allows: currentAllow ? [structuredClone(currentAllow)] : [] };
      }
      if (cmd === 'personal_remote_projects_set') {
        if (onProjectsSet) {
          const result = await onProjectsSet(args, currentAllow);
          currentAllow = result;
          return structuredClone(result);
        }
        currentAllow = { ...currentAllow, projects: structuredClone(args.projects) };
        return structuredClone(currentAllow);
      }
      if (cmd === 'personal_machine_disallow') {
        if (onDisallow) return onDisallow(args);
        currentAllow = null;
        return { removed: true, cancelledTasks: [], detachedTasks: [] };
      }
      throw new Error(`Unexpected local command: ${cmd}`);
    },
  };

  const lane = {
    ref: { hostId: assistantHostId, assistantId: 'alfred-1' },
    localHostId,
    localBackend: phone || demo ? undefined : localBackend,
    offline,
    machineThreadsProblem,
    assistant: { id: 'alfred-1', hostId: assistantHostId, name: 'Alfred', machines: recordMachines },
    linkThisMachineForThreads: async (folder) => {
      hostCalls.push(['linkThisMachineForThreads', folder]);
      if (onLinkThreads) return onLinkThreads(folder);
      currentAllow = {
        hostId: localHostId,
        assistantId: 'alfred-1',
        assistantHostId,
        folder,
        linkId: 'link-new',
        alfredEndpointId: 'a'.repeat(64),
        projects: [],
      };
      return 'link-new';
    },
    unlinkMachine: async (hostId) => {
      hostCalls.push(['unlinkMachine', hostId]);
      if (onUnlink) return onUnlink(hostId);
    },
  };

  const alfredRef = {
    current: {
      lane,
      backend: { demo },
      record: {
        id: 'alfred-1',
        hostId: assistantHostId,
        name: 'Alfred',
        machines: recordMachines,
      },
      name: 'Alfred',
      phone,
      machineName,
      policy: { alwaysAsk },
      offline,
      say: (text, extra = {}) => said.push({ text, problem: Boolean(extra.problem) }),
      run: async (work, text) => {
        if (alfredRef.current.offline) {
          said.push({ text: `${machineName} is offline. Nothing was changed.`, problem: true });
          return false;
        }
        try {
          await work();
          if (text) said.push({ text, problem: false });
          return true;
        } catch (cause) {
          said.push({ text: `Couldn't save. ${cause instanceof Error ? cause.message : String(cause)}`, problem: true });
          return false;
        }
      },
    },
  };

  const mod = loadMachines(alfredRef, renderer);
  const render = (props = {}) => renderer.render(mod.Machines, props);
  const mount = async (props = {}) => {
    render(props);
    await tick();
    await tick();
    return render(props);
  };
  return { mod, render, mount, unmount: renderer.unmount, said, localCalls, hostCalls, alfredRef, setCurrentAllow: (a) => { currentAllow = a; } };
}

const linkedAllow = (projects = []) => ({
  hostId: 'pc-local',
  assistantId: 'alfred-1',
  assistantHostId: 'vps-host',
  folder: 'C:\\Users\\tcald\\apex-deck',
  linkId: 'link-pc-1',
  alfredEndpointId: 'a'.repeat(64),
  projects,
});

// Remove `tools: "ask"` in `applyProjectPatch` in src/alfred/parts/Machines.tsx to make this fail.
test('new tick starts on Ask first, and linking with a Windows folder waits until a project is ticked', async () => {
  // 1. Already linked: ticking a project saves it immediately on Ask first.
  const linked = makeHarness({ savedAllow: linkedAllow([]) });
  try {
    let tree = await linked.mount();
    const box = nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck');
    assert.equal(box.props.checked, false);
    box.props.onChange({ target: { checked: true } });
    await tick();
    tree = linked.render();
    const saveCall = linked.localCalls.find(([cmd]) => cmd === 'personal_remote_projects_set');
    assert.ok(saveCall, 'ticking saves via personal_remote_projects_set on local backend');
    assert.equal(saveCall[1].projects.length, 1);
    assert.equal(saveCall[1].projects[0].tools, 'ask');
    const sel = nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck');
    assert.equal(sel.props.value, 'ask');
  } finally {
    linked.unmount();
  }

  // 2. Not linked yet: Link button stays disabled until at least one project is ticked, then links with Windows folder.
  const fresh = makeHarness({ savedAllow: null });
  try {
    let tree = await fresh.mount();
    const linkBtn = () => nodes(tree).find((n) => n.type === 'button' && textOf(n).includes('Link this PC'));
    assert.equal(linkBtn().props.disabled, true);
    const box = nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck');
    box.props.onChange({ target: { checked: true } });
    tree = fresh.render();
    assert.equal(linkBtn().props.disabled, false);
    linkBtn().props.onClick();
    await tick();
    await tick();
    tree = fresh.render();
    assert.deepEqual(fresh.hostCalls[0], ['linkThisMachineForThreads', '~/apex-assistant']);
    const saveCall = fresh.localCalls.find(([cmd]) => cmd === 'personal_remote_projects_set');
    assert.equal(saveCall[1].projects[0].tools, 'ask');
    assert.match(textOf(tree), /For ticked projects, Studio VPS gets the project name and folder, thread titles, agent names and reports\./);
  } finally {
    fresh.unmount();
  }
});

// Remove `if (tools === "full") { ... setConfirmFull(item); return; }` in src/alfred/parts/Machines.tsx to make this fail.
test('Full access confirms first with the exact warning before saving', async () => {
  const h = makeHarness({
    savedAllow: linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'ask', name: 'apex-deck' }]),
  });
  try {
    let tree = await h.mount();
    const select = nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck');
    select.props.onChange({ target: { value: 'full' }, currentTarget: null });
    await tick();
    tree = h.render();

    assert.equal(h.localCalls.some(([cmd]) => cmd === 'personal_remote_projects_set'), false, 'must not save before confirmation');
    const confirm = nodes(tree).find((n) => n.type === 'confirm');
    assert.ok(confirm, 'confirmation dialog opens');
    assert.match(textOf(confirm), /Alfred can start work in this project without asking, even with Deck closed\./);

    // Cancelling keeps Ask first and saves nothing.
    const cancelBtn = nodes(confirm).find((n) => n.type === 'button' && textOf(n).includes('Keep Ask first'));
    cancelBtn.props.onClick();
    tree = h.render();
    assert.equal(nodes(tree).find((n) => n.type === 'confirm'), undefined);
    assert.equal(h.localCalls.some(([cmd]) => cmd === 'personal_remote_projects_set'), false);

    // Confirming saves Full access.
    nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck')
      .props.onChange({ target: { value: 'full' }, currentTarget: null });
    tree = h.render();
    const confirmBtn = nodes(tree).find((n) => n.type === 'button' && textOf(n).includes('Use Full access'));
    confirmBtn.props.onClick();
    await tick();
    tree = h.render();
    const saveCall = h.localCalls.find(([cmd]) => cmd === 'personal_remote_projects_set');
    assert.equal(saveCall[1].projects[0].tools, 'full');
    assert.equal(nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck').props.value, 'full');
  } finally {
    h.unmount();
  }
});

// Remove `setPendingOps((all) => all.filter((item) => item.id !== id));` or the `catch` error in src/alfred/parts/Machines.tsx to make this fail.
test('a failed save goes back to what is saved on this machine and reports the reason', async () => {
  const h = makeHarness({
    savedAllow: linkedAllow([]),
    // Host advertises something different; screen must trust only local personal_machine_allowed.
    recordMachines: [{
      hostId: 'pc-local',
      name: 'PC',
      folder: 'C:\\Users\\tcald\\apex-deck',
      linkId: 'link-pc-1',
      projects: [{ workspaceId: 'ws-2', cwd: 'C:\\Users\\tcald\\web-app', name: 'web-app', tools: 'full' }],
    }],
    onProjectsSet: async () => { throw new Error('Disk is read-only'); },
  });
  try {
    let tree = await h.mount();
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.checked, false,
      'must display local personal_machine_allowed, never what Alfred host advertises');

    const box = nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck');
    box.props.onChange({ target: { checked: true } });
    // Optimistically ticked while in flight.
    tree = h.render();
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck').props.checked, true);
    await tick();
    tree = h.render();
    // After rejection, row reverts to saved unticked state and reason is shown.
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck').props.checked, false);
    assert.equal(h.said.at(-1).problem, true);
    assert.match(h.said.at(-1).text, /Disk is read-only/);
  } finally {
    h.unmount();
  }
});

// Remove the serial `enqueue` queue or `savedAllowRef.current` read inside `savePatch` in src/alfred/parts/Machines.tsx to make this fail.
test('two quick changes run one at a time from the latest saved list and keep both', async () => {
  const gates = [defer(), defer()];
  const sentLists = [];
  const h = makeHarness({
    savedAllow: linkedAllow([]),
    onProjectsSet: async (args, cur) => {
      const idx = sentLists.length;
      sentLists.push(args.projects.map((p) => p.workspaceId));
      await gates[idx].promise;
      return { ...cur, projects: structuredClone(args.projects) };
    },
  });
  try {
    let tree = await h.mount();
    const box1 = nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck');
    const box2 = nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app');

    // Fire two rapid ticks before the first save resolves.
    box1.props.onChange({ target: { checked: true } });
    box2.props.onChange({ target: { checked: true } });
    await tick();
    assert.deepEqual(sentLists, [['ws-1']], 'second save waits for first to settle');

    gates[0].resolve();
    await tick();
    await tick();
    assert.deepEqual(sentLists, [['ws-1'], ['ws-1', 'ws-2']], 'second save starts from the latest saved list and keeps both');

    gates[1].resolve();
    await tick();
    await tick();
    tree = h.render();
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck').props.checked, true);
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.checked, true);
  } finally {
    h.unmount();
  }
});

// Remove plain `<button>` (or `if (cur.offline)` handling) in `turnOff` in src/alfred/parts/Machines.tsx to make this fail.
test('turn off works with Alfred host offline, confirms once, and stays available under machineThreadsProblem', async () => {
  const h = makeHarness({
    offline: true,
    savedAllow: linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'ask', name: 'apex-deck' }]),
    recordMachines: [{ hostId: 'pc-local', name: 'PC', folder: 'C:\\Users\\tcald\\apex-deck', linkId: 'link-pc-1' }],
  });
  try {
    let tree = await h.mount();
    // Plain project controls work offline too.
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck').props.disabled, false);
    assert.equal(nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck').props.disabled, false);

    const offBtn = nodes(tree).find((n) => n.type === 'button' && textOf(n).includes('Turn Alfred off on this PC'));
    assert.equal(offBtn.props.disabled, false, 'Turn off must stay enabled while Alfred host is offline');
    offBtn.props.onClick();
    tree = h.render();

    const confirm = nodes(tree).find((n) => n.type === 'confirm');
    assert.ok(confirm);
    assert.match(textOf(confirm), /carries on as a normal thread/i);
    const confirmBtn = nodes(confirm).find((n) => n.type === 'button' && textOf(n).includes('Turn Alfred off'));
    assert.equal(confirmBtn.props.disabled, false);
    confirmBtn.props.onClick();
    await tick();
    await tick();

    assert.ok(h.localCalls.some(([cmd]) => cmd === 'personal_machine_disallow'), 'local disallow must run');
    assert.equal(h.hostCalls.some(([cmd]) => cmd === 'unlinkMachine'), false, 'offline host is not treated as a failure');
    assert.equal(h.said.at(-1).problem, false);
    assert.match(h.said.at(-1).text, /Alfred is off on this PC\..*Studio VPS couldn't be reached/);
  } finally {
    h.unmount();
  }

  // With machineThreadsProblem: hide project checklist, show problem with role="status", keep Turn off available.
  const old = makeHarness({
    machineThreadsProblem: 'Update Deck on Studio VPS',
    savedAllow: linkedAllow([]),
    recordMachines: [{ hostId: 'pc-local', name: 'PC', folder: 'C:\\Users\\tcald\\apex-deck', linkId: 'link-pc-1' }],
  });
  try {
    const tree = await old.mount();
    const status = nodes(tree).find((n) => n.props?.role === 'status' && textOf(n).includes('Update Deck on Studio VPS'));
    assert.ok(status, 'problem shown with role="status"');
    assert.equal(nodes(tree).some((n) => n.type === 'input' && n.props.type === 'checkbox'), false, 'project controls hidden');
    assert.ok(nodes(tree).some((n) => n.type === 'button' && textOf(n).includes('Turn Alfred off on this PC')), 'Turn off remains available');
  } finally {
    old.unmount();
  }
});

// Remove `!phone && !livesHere && !inBrowser` guard on `showLocalSection` in src/alfred/parts/Machines.tsx to make this fail.
test('nothing is editable on a phone, in a browser, or when Alfred lives here', async () => {
  const otherMachine = {
    hostId: 'mac-other',
    name: 'Studio Mac',
    folder: '/Users/me/repo',
    lastSeen: Date.now() - 5_000,
    linkId: 'link-mac',
    threadsCapable: true,
    projects: [{ workspaceId: 'w', cwd: '/Users/me/repo', name: 'apex-deck', tools: 'full' }],
  };
  for (const opts of [
    { phone: true, localHostId: undefined, recordMachines: [otherMachine] },
    { demo: true, recordMachines: [otherMachine] },
    { localHostId: 'vps-host', assistantHostId: 'vps-host', recordMachines: [otherMachine] },
  ]) {
    const h = makeHarness(opts);
    try {
      const tree = await h.mount();
      assert.equal(h.localCalls.length, 0, 'never queries local machine permissions on phone/browser/livesHere');
      assert.equal(nodes(tree).some((n) => n.type === 'input'), false, 'no inputs shown');
      assert.equal(nodes(tree).some((n) => n.type === 'select'), false, 'no permission selects shown');
      assert.equal(nodes(tree).some((n) => n.type === 'button' && textOf(n).includes('Turn Alfred off')), false);
      assert.match(textOf(tree), /Studio Mac/);
    } finally {
      h.unmount();
    }
  }
});

// Remove `OtherMachine` read-only list or `Change these on that machine.` note in src/alfred/parts/Machines.tsx to make this fail.
test('other machines are read-only, use MACHINE_ONLINE_WINDOW_MS, and Remove confirms once via lane.unlinkMachine', async () => {
  const now = Date.now();
  const h = makeHarness({
    savedAllow: linkedAllow([]),
    recordMachines: [
      { hostId: 'pc-local', name: 'PC', folder: 'C:\\Users\\tcald\\apex-deck', lastSeen: now, linkId: 'link-pc-1' },
      {
        hostId: 'mac-studio',
        name: 'Studio Mac',
        folder: '/Users/me/repo',
        lastSeen: now - 5_000,
        linkId: 'link-mac-1',
        threadsCapable: true,
        projects: [
          { workspaceId: 'w1', cwd: '/Users/me/repo', name: 'apex-deck', tools: 'ask' },
          { workspaceId: 'w2', cwd: '/Users/me/docs', name: 'docs', tools: 'full' },
        ],
      },
      {
        hostId: 'mac-away',
        name: 'MacBook',
        folder: '/Users/me/app',
        lastSeen: now - 5 * 60_000,
        linkId: 'link-mac-2',
        threadsCapable: true,
        projects: [],
      },
    ],
  });
  try {
    assert.equal(h.mod.MACHINE_ONLINE_WINDOW_MS, 20_000);
    assert.deepEqual(h.mod.machineStatus(now - 19_999, now), { online: true, text: 'Online' });
    assert.equal(h.mod.machineStatus(now - 20_000, now).online, false);
    assert.match(h.mod.machineStatus(now - 5 * 60_000, now).text, /^Last seen 5 min ago$/);

    let tree = await h.mount();
    const otherGroup = nodes(tree).find((n) => n.type === 'group' && n.props.title === 'Other computers');
    assert.ok(otherGroup, 'Other computers group rendered');
    assert.equal(otherGroup.props.note, 'Change these on that machine.');
    assert.equal(nodes(otherGroup).some((n) => n.type === 'input' || n.type === 'select'), false, 'no permission controls on other machines');
    const txt = textOf(otherGroup);
    assert.match(txt, /Studio Mac/);
    assert.match(txt, /Online/);
    assert.match(txt, /apex-deck/);
    assert.match(txt, /Ask first/);
    assert.match(txt, /docs/);
    assert.match(txt, /Full access/);
    assert.match(txt, /MacBook/);
    assert.match(txt, /Last seen 5 min ago/);

    // Remove confirms once and calls lane.unlinkMachine through useAlfred().run.
    const removeBtn = nodes(otherGroup).find((n) => n.type === 'button' && n.props['aria-label'] === 'Remove Studio Mac');
    assert.equal(removeBtn.props['data-kit-button'], true, 'uses kit Button so it disables when Alfred host is offline');
    removeBtn.props.onClick();
    tree = h.render();
    assert.equal(h.hostCalls.length, 0, 'does not unlink before confirm');
    const confirm = nodes(tree).find((n) => n.type === 'confirm' && n.props.title === 'Remove Studio Mac?');
    assert.ok(confirm);
    const yes = nodes(confirm).find((n) => n.type === 'button' && n.props['data-kind'] === 'danger');
    yes.props.onClick();
    await tick();
    assert.deepEqual(h.hostCalls, [['unlinkMachine', 'mac-studio']]);
    assert.equal(h.said.at(-1).text, 'Studio Mac removed');
  } finally {
    h.unmount();
  }
});

// Remove `<Note>{RESTART_LINE}</Note>` or the Always ask `<Note>` in src/alfred/parts/Machines.tsx to make this fail.
test('the restart line, Always ask note, accessibility names, role="status", and phone remote question line', async () => {
  const h = makeHarness({
    savedAllow: linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'ask', name: 'apex-deck' }]),
    alwaysAsk: ['work'],
  });
  try {
    const tree = await h.mount();
    const allText = textOf(tree);
    assert.match(allText, /After a restart, jobs start again when you sign in\. If they don't, open Deck once\./);
    assert.match(allText, /Starting work is on Alfred's Always ask list, so you'll press Start for each job\./);

    // Accessibility: every control has a name.
    for (const el of nodes(tree)) {
      if (el.type === 'input' || el.type === 'select') {
        assert.ok(typeof el.props['aria-label'] === 'string' && el.props['aria-label'].trim().length > 0, `control ${el.type} needs an accessible name`);
      }
      if (el.type === 'button') {
        const label = el.props['aria-label'] || textOf(el.props.children).trim();
        assert.ok(label.length > 0, 'button needs an accessible name');
      }
    }
  } finally {
    h.unmount();
  }

  // Phone remote worker question line names the machine to open.
  assert.equal(isRemoteWorkerQuestion({ hostId: 'pc' }, 'vps'), true);
  assert.equal(isRemoteWorkerQuestion({ hostId: 'vps' }, 'vps'), false);
  assert.equal(
    remoteQuestionLine({ hostId: 'pc' }, [{ hostId: 'pc', name: 'Studio PC' }]),
    'Open Deck on Studio PC to answer this question.',
  );
});

const SAVED = '\\\\?\\C:\\Users\\Tcald\\apex-deck';

test('a project saved the way Windows writes its folder is the ticked one, not a second row', async () => {
  const h = makeHarness({ savedAllow: linkedAllow([{ workspaceId: 'ws-1', cwd: SAVED, tools: 'full', name: 'apex-deck' }]) });
  try {
    let tree = await h.mount();
    const boxes = () => nodes(tree).filter((n) => n.type === 'input' && n.props['aria-label'] === 'Allow apex-deck');
    assert.deepEqual(boxes().map((n) => n.props.checked), [true]);
    boxes()[0].props.onChange({ target: { checked: false } });
    await tick();
    tree = h.render();
    const sent = h.localCalls.find(([cmd]) => cmd === 'personal_remote_projects_set')[1];
    assert.deepEqual(sent.projects, [], 'unticking removes the saved one');
    assert.equal(sent.expectedLinkId, 'link-pc-1');
    assert.equal(sent.expectedProjects[0].cwd, SAVED);
    assert.equal(h.mod.sameProject({ workspaceId: 'w', cwd: '/srv/App' }, { workspaceId: 'w', cwd: '/srv/app' }), false, 'case counts elsewhere');
  } finally { h.unmount(); }
});

test('a change made in another window is shown instead of being written over', async () => {
  const h = makeHarness({
    savedAllow: linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'full', name: 'apex-deck' }]),
    onProjectsSet: async () => { throw new Error('These settings changed in another window. Check them and try again.'); },
  });
  try {
    let tree = await h.mount();
    h.setCurrentAllow(linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'ask', name: 'apex-deck' }]));
    nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.onChange({ target: { checked: true } });
    await tick(); await tick();
    tree = h.render();
    assert.match(h.said.at(-1).text, /changed in another window/);
    assert.equal(nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck').props.value, 'ask');
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.checked, false);
  } finally { h.unmount(); }
});

test('a link saved for another computer is not shown as linked, and can still be turned off', async () => {
  const h = makeHarness({ savedAllow: { ...linkedAllow([]), hostId: 'pc-old' } });
  try {
    const txt = textOf(await h.mount());
    assert.match(txt, /Not linked for threads on this PC/);
    assert.match(txt, /Turn Alfred off on this PC/);
  } finally { h.unmount(); }
});

test('a linked computer that keeps reporting in stays Online', async () => {
  const h = makeHarness({ recordMachines: [{ hostId: 'mac', name: 'Studio Mac', folder: '/w', lastSeen: Date.now() - 300_000 }] });
  h.alfredRef.current.lane.machinesSeen = () => ({ mac: Date.now() });
  try {
    assert.match(textOf(await h.mount()), /Studio Mac.*Online/s);
  } finally { h.unmount(); }
});

test('Settings can turn an assistant off on this computer while its own computer is offline', async () => {
  const renderer = createRenderer();
  const runtime = require('react/jsx-runtime');
  const code = transform(fs.readFileSync(new URL('../src/AllowedAssistants.tsx', import.meta.url), 'utf8'), { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true }).code;
  const modules = {
    react: renderer.hooks, 'react/jsx-runtime': runtime, './ConfirmDialog': { ConfirmDialog: 'confirm' },
    './electronShell': { ipcWords: (e) => e.message }, './hostFacts.ts': { LOCAL_HOST_REFERENCE: 'this PC' },
  };
  const exported = {};
  new Function('require', 'exports', code)((name) => modules[name], exported);
  const calls = [];
  let allows = [{ ...linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\r', tools: 'full', name: 'apex-deck' }]), alfredEndpointId: 'e1' }];
  // Only this computer's own service is there to answer.
  const backend = { call: async (cmd, args) => { calls.push([cmd, args]); if (cmd === 'personal_machine_disallow') { allows = []; return {}; } return { allows }; } };
  const props = { backend, hosts: [{ id: 'v', name: 'Studio VPS', remote: true, hostEndpointId: 'e1' }] };
  const show = () => renderer.render(exported.AllowedAssistants, props);
  try {
    assert.equal(textOf(show()), '');
    await tick();
    let tree = show();
    assert.match(textOf(tree), /The assistant on Studio VPS.*Can start threads in apex-deck/s);
    nodes(tree).find((n) => n.type === 'button').props.onClick();
    tree = show();
    assert.equal(calls.length, 1, 'asks before turning it off');
    nodes(tree).find((n) => n.type === 'confirm').props.question.onConfirm();
    await tick(); await tick();
    assert.deepEqual(calls[1], ['personal_machine_disallow', { assistantId: 'alfred-1', assistantHostId: 'vps-host' }]);
    assert.equal(textOf(show()), '');
  } finally { renderer.unmount(); }
});

test('a draft goes only to the link it was made with, even when another window links in between', async () => {
  const sets = [];
  const h = makeHarness({
    onLinkThreads: async () => { h.setCurrentAllow({ ...linkedAllow([]), linkId: 'link-of-another-window' }); return 'link-mine'; },
    onProjectsSet: async (args) => { sets.push(args); throw new Error('These settings changed in another window. Check them and try again.'); },
  });
  try {
    let tree = await h.mount();
    nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.onChange({ target: { checked: true } });
    tree = h.render();
    nodes(tree).find((n) => n.type === 'button' && textOf(n).includes('Link this PC')).props.onClick();
    for (let i = 0; i < 6; i++) await tick();
    assert.deepEqual(sets.map((s) => s.expectedLinkId), ['link-mine']);
    assert.match(h.said.at(-1).text, /changed in another window/);
  } finally { h.unmount(); }
});

// Remove the `readAllow` check in `linkForThreads` in src/alfred/parts/Machines.tsx to make this fail.
test('a window opened before another one linked never replaces the newer link or its access', async () => {
  const h = makeHarness({ savedAllow: null });
  try {
    let tree = await h.mount();
    nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.onChange({ target: { checked: true } });
    tree = h.render();
    h.setCurrentAllow(linkedAllow([{ workspaceId: 'ws-1', cwd: 'C:\\Users\\tcald\\apex-deck', tools: 'ask', name: 'apex-deck' }]));
    nodes(tree).find((n) => n.type === 'button' && textOf(n).includes('Link this PC')).props.onClick();
    for (let i = 0; i < 6; i++) await tick();
    tree = h.render();
    assert.deepEqual(h.hostCalls, [], 'no new link is made');
    assert.ok(!h.localCalls.some(([cmd]) => cmd === 'personal_remote_projects_set'));
    assert.match(h.said.at(-1).text, /linked in another window/);
    assert.equal(nodes(tree).find((n) => n.type === 'select' && n.props['aria-label'] === 'Access for apex-deck').props.value, 'ask');
    assert.equal(nodes(tree).find((n) => n.type === 'input' && n.props['aria-label'] === 'Allow web-app').props.checked, false);
  } finally { h.unmount(); }
});
