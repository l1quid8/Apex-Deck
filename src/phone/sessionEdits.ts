import type { Backend } from '../backend';
import type { AppSession, Pane } from '../types';
import { workspaceHost } from '../hostSession.ts';

/** The phone can show a catalog-only worker alongside a same-ID thread saved on the Mac. */
export function recordThreadSend(session: AppSession, sent: {
  hostId: string; daemonId?: string; roomId: string; title: string; at: number;
}): AppSession | null {
  const ids = session.hostIds;
  const expected = ids && Object.hasOwn(ids, sent.hostId) ? ids[sent.hostId] : undefined;
  if (typeof expected === 'string' && expected && expected !== sent.daemonId) return null;
  const index = session.panes.findIndex((pane: Pane & { hostId?: string }) => {
    if (pane.kind !== 'chat' || pane.id !== sent.roomId) return false;
    if (pane.hostId !== undefined) return pane.hostId === sent.hostId;
    const workspace = session.workspaces.find(item => item.id === pane.workspaceId);
    return !!workspace && workspaceHost(workspace) === sent.hostId;
  });
  if (index < 0) return null;
  const pane = session.panes[index];
  const panes = session.panes.slice();
  panes[index] = {
    ...pane,
    activeAt: Math.max(pane.activeAt ?? 0, sent.at),
    title: sent.title === 'New thread' ? pane.title : sent.title,
  };
  return { ...session, panes };
}

/** Keep each load/change/save together, including after a failed edit. */
export function serialEdits() {
  let tail: Promise<unknown> = Promise.resolve();
  return <T>(edit: () => Promise<T>): Promise<T> => {
    const result = tail.then(edit);
    tail = result.catch(() => {});
    return result;
  };
}

/** Stop work before removing saved rows; keep room history available to Undo. */
export async function stopProjectPanes(panes: readonly Pane[], backend: Pick<Backend, 'roomClose' | 'ptyKill'>, clearQueue: (id: string) => void) {
  for (const pane of panes) clearQueue(pane.id);
  for (const pane of panes) {
    if (pane.kind === 'chat') await backend.roomClose(pane.id);
    else if (pane.kind === 'terminal') await backend.ptyKill(pane.id);
  }
}
