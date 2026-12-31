// Main process only. No subscription, renderer command or remote caller can
// supply the question, the phone identity or the button that was pressed.
import { randomBytes } from 'node:crypto';
import { realpathSync } from 'node:fs';
import path from 'node:path';
import { isDeepStrictEqual as same } from 'node:util';
import { channel, packaged } from './channel.mjs';
import { issue, linuxIdentity, protectedPublicKey, ReceiptLostError, verifyEnvelope, windowsIdentity } from './provenance.mjs';

export async function createAlfredEnrollment(win, dataDir) {
  if (!packaged || process.type !== 'browser') throw new Error('Use the installed Deck app.');
  const { app, BrowserWindow, dialog, powerMonitor, systemPreferences } = await import('electron');
  if (!(win instanceof BrowserWindow)) throw new Error('A Deck window is required.');
  return open(win, dataDir, {
    platform: process.platform, uid: process.getuid?.(), realpath: realpathSync,
    app, dialog, powerMonitor, systemPreferences, now: () => performance.now(),
    issue, linuxIdentity, protectedPublicKey, windowsIdentity,
  });
}

// Node tests supply every OS and transport dependency. The installed app and
// Electron development builds cannot inject replacements.
export const testAlfredEnrollment = process.versions.electron ? undefined : open;

const notices = {
  off: 'One Alfred is off on this computer.',
  pending: 'A device check is pending. Reopen the check when your phone is connected.',
  matched: 'This computer matched your phone. The match alone does not enable sharing.',
  removalPending: 'Sharing is off here. Your main phone still needs to confirm removal.',
  queued: 'Deck received your decision. The device check still needs to finish.',
  localOff: 'Sharing is off here. Your main phone may still need to confirm removal.',
};

/** Native menu actions only. Each click starts by reading the signed state.
 * Rebuilding the application menu must not create a second pending check. */
export function enrollmentMenu({ focused, open, dialog }) {
  let active;
  async function run(off) {
    const win = focused();
    const current = () => win && !win.isDestroyed() && win.isFocused() && focused() === win;
    if (!current() || (active && (!off || active.off))) return;
    const previous = active;
    const task = { win, off };
    active = task;
    let message;
    try {
      if (previous && previous.win !== win) previous.adapter?.dismissCheck();
      task.opening = previous?.win === win ? previous.opening : open(win);
      const adapter = task.adapter = await task.opening;
      if (active !== task || !current()) return;
      const result = await (off ? adapter.turnOff() : adapter.check());
      if (active !== task || result === 'cancelled' || !current()) return;
      message = notices[result === 'idle' ? await adapter.status() : result];
    } catch {
      // An interrupted write can have committed. Do not imply a refusal,
      // repeat a decision or put broker diagnostics in a dialog.
      message = off ? 'Could not confirm that sharing is off. Check this computer again.'
        : 'Could not verify the device check. Open it again from the Servers menu.';
    } finally {
      if (active === task) active = undefined;
      else message = undefined;
    }
    if (message && current()) {
      await dialog.showMessageBox(win, { type: 'info', message, buttons: ['OK'], defaultId: 0, cancelId: 0 });
    }
  }
  return [{ type: 'separator' }, { label: 'One Alfred on this computer', submenu: [
    { label: 'Check device…', click: () => run(false).catch(() => {}) },
    { label: 'Turn off sharing…', click: () => run(true).catch(() => {}) },
  ] }];
}

const kinds = {
  alfred_state: 'alfred.state.v1',
  alfred_answer: 'alfred.answered.v1',
  alfred_off: 'alfred.off.v1',
};
const id = value => typeof value === 'string' && /^[a-f0-9]{32}$/.test(value) && !/^0+$/.test(value);
const stale = () => new Error('The Alfred device check changed. Open it again.');

function checkedState(state) {
  const { phase, attemptId, prompt } = state ?? {};
  if (!same(state, { phase, attemptId, prompt })
    || !['off', 'pending', 'matched', 'removalPending'].includes(phase)
    || !(id(attemptId) || (phase === 'off' && attemptId === null))) throw stale();
  if (prompt !== null) {
    const { step, code, token, phone } = prompt ?? {};
    if (phase !== 'pending' || !['show-number', 'confirm'].includes(step)
      || !same(prompt, { audience: 'desktop', step, attemptId, code, token, phone })
      || typeof code !== 'string' || !/^[0-9]{6}$/.test(code) || !id(token)
      || typeof phone !== 'string' || !/^[0-9a-f]{64}$/.test(phone) || /^0+$/.test(phone)) throw stale();
  }
  return state;
}

async function open(win, dataDir, native) {
  const { platform, app, dialog, powerMonitor, systemPreferences, now } = native;
  let { uid } = native;
  let publicKey;
  if (platform === 'win32') {
    const identity = await native.windowsIdentity(dataDir);
    ({ uid, dataDir } = identity);
    publicKey = Buffer.from(identity.publicKey, 'base64');
    if (uid !== 0 || !path.win32.isAbsolute(dataDir)) throw stale();
  } else if (platform === 'darwin' || platform === 'linux') {
    if (!Number.isSafeInteger(uid) || uid <= 0 || !path.posix.isAbsolute(dataDir)) throw stale();
    dataDir = native.realpath(dataDir);
    publicKey = native.protectedPublicKey({ platform });
    if (platform === 'linux') {
      const scope = await native.linuxIdentity({ uid, publicKey, dataDir, send: native.issue });
      if (scope.role !== 'app' || scope.dataDir !== dataDir) throw stale();
    }
  } else throw new Error('Alfred device checks are unavailable on this computer.');
  if (publicKey.length !== 32) throw stale();

  async function request(op, fields = {}) {
    // Only Off is idempotent. Keep the confirmed ID on a lost reply and
    // challenge the broker again. Never retry a bad signature or binding.
    for (let retry = false; ; retry = true) {
      const nonce = randomBytes(16).toString('hex');
      let signed;
      try {
        signed = await native.issue({ op, dataDir, nonce, ...fields }, { publicKey, platform });
      } catch (error) {
        if (op === 'alfred_off' && !retry && error instanceof ReceiptLostError) continue;
        throw error;
      }
      const reply = verifyEnvelope(signed, publicKey);
      const expected = op === 'alfred_state' ? { state: checkedState(reply.state) } : fields;
      if (!same(reply, { domain: channel.DOMAIN, kind: kinds[op], uid, dataDir, nonce, ...expected })) throw stale();
      return reply.state;
    }
  }

  const read = () => request('alfred_state');
  const foreground = () => !win.isDestroyed() && win.isFocused() && (platform !== 'darwin'
    || (app.isActive() && win.isVisible() && !win.isMinimized()
      && ['active', 'idle'].includes(powerMonitor.getSystemIdleState(60))));
  let active;

  // A parent window makes macOS use a cancellable sheet. A programmatic
  // dismissal also returns cancelId, so never interpret it as a gesture.
  async function ask(options, signal, prompt) {
    // Touch ID may have taken focus. Off still gets its own native Cancel /
    // Turn off sheet and can supersede a pending biometric decision.
    if (signal.aborted || win.isDestroyed() || (prompt && !foreground())) throw stale();
    const sheet = new AbortController();
    const visible = AbortSignal.any([signal, sheet.signal]);
    // showMessageBox can queue behind another sheet. Only the native opening
    // event starts the Yes delay, and two openings leave the sheet ambiguous.
    const timed = platform === 'darwin' && prompt?.step === 'confirm';
    let timer, next, failure, start;
    const begin = () => {
      if (start !== undefined || !foreground()) sheet.abort();
      else start = now();
    };
    const poll = async () => {
      try {
        const state = await read();
        if (visible.aborted) return;
        if (same(state.prompt, prompt)) timer = setTimeout(poll, 300);
        else {
          next = state.prompt;
          sheet.abort();
        }
      } catch (error) {
        failure = error;
        sheet.abort();
      }
    };
    if (prompt) timer = setTimeout(poll, 300);
    if (timed) win.on('sheet-begin', begin);
    try {
      const { response } = await dialog.showMessageBox(win, {
        type: 'question', defaultId: 0, cancelId: 0, signal: visible, ...options,
      });
      if (failure) throw failure;
      if (signal.aborted || win.isDestroyed()) throw stale();
      if (sheet.signal.aborted) {
        if (prompt.step !== 'show-number' || next?.step !== 'confirm'
          || next.attemptId !== prompt.attemptId || next.code !== prompt.code
          || next.phone !== prompt.phone || next.token === prompt.token) throw stale();
        return { next };
      }
      if (timed && response === 1 && start === undefined) throw stale();
      return { response, elapsed: start === undefined ? 0 : now() - start };
    } finally {
      if (timed) win.removeListener('sheet-begin', begin);
      clearTimeout(timer);
      sheet.abort();
    }
  }

  async function compare(check, prompt) {
    if (!prompt) return 'idle';
    const { signal } = check.controller;
    const kind = platform === 'darwin' ? 'Mac' : 'PC';
    const phone = 'Phone fingerprint\n' + prompt.phone;
    const effect = 'Confirm to share your chat and let Alfred work on this ' + kind + '.';
    const confirm = prompt.step === 'confirm';
    let canApprove = false;
    if (confirm && platform === 'darwin') {
      try { canApprove = systemPreferences.canPromptTouchID() === true; }
      catch { /* No remains available. */ }
    }
    const result = await ask(confirm ? {
      message: 'Was that you?',
      detail: `You’re connecting this ${kind} to Alfred. Your phone selected ${prompt.code}.\n\n${phone}\n\n${effect}`
        + (canApprove ? '' : '\n\nApproval requires Touch ID on a Mac.'),
      buttons: canApprove ? ['No', 'Yes, that was me'] : ['No'],
    } : {
      message: 'Match this ' + kind,
      detail: `Tap this number in Deck on your phone.\n\n${prompt.code}\n\n${phone}`,
      buttons: ['Later'],
    }, signal, prompt);
    if (result.next) return compare(check, result.next);
    const recheck = async () => {
      if (signal.aborted) throw stale();
      const current = await read();
      if (signal.aborted || win.isDestroyed() || !same(current.prompt, prompt)) throw stale();
    };
    let action = confirm ? 'no' : 'later';
    if (result.response !== 0) {
      if (result.response !== 1 || !canApprove) throw stale();
      if (!(result.elapsed >= 500)) throw new Error('The confirmation was too quick. Open the device check again.');
      await recheck();
      if (signal.aborted || !foreground()) throw stale();
      check.awaitingTouchID = true;
      try {
        await systemPreferences.promptTouchID(
          `confirm ${prompt.code} for phone ${prompt.phone}, share your chat and let Alfred work on this Mac`);
      } finally {
        check.awaitingTouchID = false;
      }
      action = 'yes';
    }
    await recheck();
    if (signal.aborted || (action === 'yes' && !foreground())) throw stale();
    await request('alfred_answer', { prompt, action });
    return 'queued'; // The driver still has to validate and save both decisions.
  }

  async function interact(off) {
    if (active && (!off || active.off)) throw new Error('A device check is already open.');
    active?.controller.abort(); // Never wait for an old biometric result to turn Off.
    const controller = new AbortController();
    const { signal } = controller;
    const check = { off, controller, awaitingTouchID: false };
    active = check;
    const disarm = () => controller.abort();
    const watch = (source, event, listener = disarm) => {
      source.on(event, listener);
      signal.addEventListener('abort', () => source.removeListener(event, listener), { once: true });
    };
    try {
      watch(win, 'closed');
      if (!off && platform === 'darwin') {
        // Touch ID can temporarily take focus. Lock, suspend, user switches
        // and losing the parent window invalidate even a late biometric success.
        const blur = () => { if (!check.awaitingTouchID) disarm(); };
        watch(win, 'blur', blur);
        watch(app, 'did-resign-active', blur);
        watch(win, 'hide');
        watch(win, 'minimize');
        for (const event of ['suspend', 'lock-screen', 'user-did-resign-active']) watch(powerMonitor, event);
      }
      const { prompt, attemptId } = await read();
      if (signal.aborted || win.isDestroyed()) throw stale();
      if (!off) return await compare(check, prompt);
      if (!attemptId) return 'idle';
      const { response } = await ask({
        message: 'Turn off Alfred on this computer?',
        detail: 'Stop sharing chat and work here, even offline. Your local history stays on this computer.',
        buttons: ['Cancel', 'Turn off'],
      }, signal);
      if (response !== 1) return 'cancelled';
      if ((await read()).attemptId !== attemptId || signal.aborted || win.isDestroyed()) throw stale();
      await request('alfred_off', { attemptId: [...Buffer.from(attemptId, 'hex')] });
      return 'localOff';
    } finally {
      if (active === check) active = undefined;
      controller.abort();
    }
  }

  return {
    check: () => interact(false), turnOff: () => interact(true), status: async () => (await read()).phase,
    dismissCheck: () => { if (active && !active.off) active.controller.abort(); },
  };
}
