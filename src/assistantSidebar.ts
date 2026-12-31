import type { Pane } from './types';
import type { AssistantVisiblePane } from './assistantRegistry';
export const assistantThreadKey=(pane:Pick<Pane,'id'|'workspaceId'>&{hostId?:string})=>JSON.stringify([pane.hostId??'local',pane.workspaceId,pane.id]);
export function assistantSidebarPanes(panes: readonly AssistantVisiblePane[], kept: ReadonlySet<string>): AssistantVisiblePane[] {
  return panes.filter(pane => (!pane.assistantDraftFor && !pane.assistantTaskHidden) || kept.has(assistantThreadKey(pane)));
}
