import { randomUUID } from 'node:crypto';
import { checkWelcome } from './hostIdentity.mjs';

const ended = 'Alfred sharing ended.';
const moves = new Set(['chat', 'scrollUp', 'scrollDown']);

export function createDeckViewer({ open, attest, unlocked, confirm, changed, report, schedule = setTimeout, now = () => performance.now() }) {
  let live = null;
  let serial = 0;

  function stop() {
    const session = live;
    if (!session) return;
    live = null;
    session.abort.abort();
    clearTimeout(session.timer);
    for (const remove of session.listeners) remove();
    session.probe?.reject(new Error(ended));
    session.call?.reject(new Error(ended));
    session.link?.close();
    if (!session.win.isDestroyed() && !session.win.webContents.isDestroyed()) session.win.webContents.send('viewer:stopped');
    changed();
  }

  function guard(session) {
    const { win } = session;
    if (session !== live || win.isDestroyed() || win.webContents.isDestroyed() || !win.isVisible() || win.isMinimized() ||
        (!session.prompt && !win.isFocused()) || !unlocked()) throw new Error(ended);
  }

  function wait(session, key, send) {
    guard(session);
    return new Promise((resolve, reject) => {
      const id = ++serial;
      const timer = setTimeout(() => stopIfCurrent(session), 3000);
      const done = settle => value => {
        clearTimeout(timer);
        session[key] = null;
        settle(value);
      };
      session[key] = { id, resolve: done(resolve), reject: done(reject) };
      try { send(id); } catch (error) { session[key].reject(error); }
    });
  }

  function stopIfCurrent(session) {
    if (session === live) stop();
  }
  function scope(session, action) {
    return wait(session, 'probe', token => session.win.webContents.send('viewer:probe', token, session.label, action));
  }
  function region(sender, token, value) {
    const session = live;
    if (!session?.probe || sender !== session.win.webContents || token !== session.probe.id) return;
    const { x, y, width, height } = value?.rect ?? {};
    const [w, h] = session.win.getContentSize();
    if (!value?.owner || (session.owner && session.owner !== value.owner) || value.view !== 'chat' ||
        ![x, y, width, height].every(Number.isSafeInteger) || x < 0 || y < 0 || width < 150 || height < 80 ||
        x + width > w || y + height > h) {
      session.probe.reject(new Error('Open one Alfred chat in this window, then choose Share Alfred again.'));
      return;
    }
    session.owner = value.owner;
    session.probe.resolve({ view: value.view, rect: { x, y, width, height } });
  }

  function call(session, cmd, args) {
    return wait(session, 'call', id => session.link.send(JSON.stringify({ id, cmd, args })));
  }
  const send = (session, request) => call(session, 'deck_viewer_desktop', { request });

  async function approve(session, endpoint, controls) {
    const registry = await call(session, 'devices_list', {});
    guard(session);
    const device = registry?.devices?.find(d => d.endpointId === endpoint);
    if (!device || (session.peer && session.peer !== endpoint)) throw new Error(ended);
    session.peer = endpoint;
    const name = String(device.label).replace(/\p{C}/gu, '').slice(0, 50);
    const title = name + ' (' + endpoint.slice(0, 8) + ')';
    session.prompt = true;
    session.label = controls ? 'Controls requested' : 'View requested';
    const choice = confirm(session.win, {
      type: 'question', buttons: ['Cancel', controls ? 'Allow controls' : 'Share Alfred'], defaultId: 0, cancelId: 0, signal: session.abort.signal,
      message: controls ? 'Let ' + title + ' scroll this chat for 60 seconds?' : 'Share this Alfred window with ' + title + '?',
      detail: controls
        ? 'They can scroll through this conversation. They cannot type, approve actions or use other apps. Use your mouse or keyboard to end sharing.'
        : 'Your visible chat can include private information. This device can view it for up to five minutes. No controls are included. Stop at any time from the sharing banner.',
    });
    void choice.then(result => {
      if (live !== session) return;
      session.decision = { kind: 'decide', controls, allow: result.response === 1 };
      session.prompt = false;
    }, () => stopIfCurrent(session));
  }

  async function capture(session, frame) {
    const area = await scope(session);
    guard(session);
    const image = await session.win.webContents.capturePage(area.rect);
    guard(session);
    const current = await scope(session);
    guard(session);
    if (image.isEmpty() || JSON.stringify(area) !== JSON.stringify(current)) return;
    const { width, height } = image.getSize();
    const factor = Math.min(1, 900 / width, 1150 / height);
    const jpeg = image.resize({ width: Math.round(width * factor), height: Math.round(height * factor) }).toJPEG(60);
    if (jpeg.length > 196608) throw new Error('The visible frame is too large to share.');
    await send(session, { kind: 'frame', frame, jpeg: jpeg.toString('base64') });
    session.frame = frame;
  }

  async function tick(session) {
    guard(session);
    if (session.decision) {
      const decision = session.decision;
      session.decision = null;
      if (!decision.controls && !decision.allow) { stop(); return; }
      const decidedAt = now();
      await send(session, decision);
      guard(session);
      if (decision.controls) session.until = decision.allow ? decidedAt + 60_000 : 0;
      else session.approved = true;
    }
    const result = await send(session, { kind: 'tick' });
    guard(session);
    if (result.state === 'offered') {
      await scope(session);
    } else if (result.state === 'confirm' || result.state === 'controls') {
      if (!session.prompt && !session.decision) {
        const controls = result.state === 'controls';
        if (controls !== session.approved) throw new Error(ended);
        await approve(session, result.endpoint, controls);
      }
    } else if (result.state === 'viewing' && session.approved && result.endpoint === session.peer && result.frame === session.frame) {
      const enabled = result.controls && session.until > now();
      session.label = enabled ? 'Sharing Alfred · Controls on' : 'Sharing Alfred · View only';
      if (result.action) {
        const action = result.action === 'tasks' ? undefined : result.action;
        if (!result.controls || !session.until || (action && !moves.has(action))) throw new Error(ended);
        await scope(session, enabled ? action : undefined);
      } else if (result.capture) await capture(session, result.frame + 1);
      else await scope(session);
    } else throw new Error(ended);
    if (live === session) session.timer = schedule(() => tick(session).catch(error => fail(session, error)), 350);
  }
  function fail(session, error) {
    if (session !== live) return;
    stop();
    if (error?.message !== ended && !session.win.isDestroyed()) report(session.win, error.message);
  }

  async function start(win) {
    if (live || !win) return;
    const session = live = {
      win, listeners: [], frame: 0, approved: false, until: 0, abort: new AbortController(),
      label: 'On your phone, open Machines and choose View Alfred',
    };
    const end = () => stopIfCurrent(session);
    const watch = (target, name, fn = end) => {
      target.on(name, fn);
      session.listeners.push(() => target.removeListener(name, fn));
    };
    try {
      guard(session);
      for (const event of ['closed', 'hide', 'minimize', 'resize']) watch(win, event);
      watch(win, 'blur', () => { if (!session.prompt) end(); });
      for (const event of ['before-input-event', 'did-start-navigation', 'render-process-gone', 'zoom-changed']) watch(win.webContents, event);
      changed();
      await scope(session);
      const link = await open({
        onClose: end,
        onLine(line) {
          if (session !== live) return;
          let reply;
          try { reply = JSON.parse(line); } catch { end(); return; }
          if (!session.call || reply.id !== session.call.id) return;
          if (reply.err) session.call.reject(new Error(reply.err));
          else session.call.resolve(reply.ok);
        },
      });
      if (live !== session) { link.close(); return; }
      session.link = link;
      checkWelcome(undefined, await call(session, 'hello', { protocol: 1 }));
      const offer = await attest({ id: 0, cmd: 'deck_viewer_offer', args: { id: randomUUID() } });
      const grant = await call(session, offer.cmd, offer.args);
      if (grant?.opened !== true) throw new Error(ended);
      await tick(session);
    } catch (error) { fail(session, error); }
  }
  return { start, stop, active: () => !!live, region, takeover: sender => { if (sender === live?.win.webContents) stop(); } };
}
