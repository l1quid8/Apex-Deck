import { useMemo, useRef, useState } from 'react';
import { ChatPane, type ThreadMenuRequest } from './ChatPane';
import { ThreadName } from './ThreadName';
import { MenuList, type MenuEntry } from './Menu';
import { MoveToWorkDialog } from './DesktopChatsUI';
import { chatThreadBackend } from './chatThreadBackend';
import { chatKey, sendBlock, type DesktopChats } from './desktopChats';
import { chatDeliveryStatus } from './chatDelivery';
import { promoteWait } from './chatPromote';
import { type ChatEntry, type ChatProfile } from './chatCatalog';
import type { AgentInfo, ParticipantConfig, RoomSnapshot, RoomState } from './types';
import type { AppSettings } from './settings';
import { deckClipboard } from "./copyText";
import { cleanParentId, ONE_LEVEL_MAX, parentThread, SUB_THREADS_ANCHOR_CAPABILITY, SUB_THREADS_CAPABILITY, subThreadTargets, type ParsedThreadCitationLink, type SubThreadRequest } from "./subThreads.ts";
import type { ReplyQuote } from "./reply.ts";

interface Props {
  /** A message Search Deck landed on in this chat. */
  reveal?: { id: string; target: import("./globalSearch.ts").MessageTarget };
  onRevealed?(id: string, changed: boolean): void;
  citationReveal?: { id: string; messageRef: string | null };
  onCitationRevealed?(id: string, missing: boolean): void;
  onOpenThreadCitation?: (target: ParsedThreadCitationLink) => void;
  row: ChatEntry; chats: DesktopChats; settings: AppSettings; agents: AgentInfo[];
  profiles: ParticipantConfig[]; onProfilesChange(profiles: ParticipantConfig[]): void;
  draft: string; onDraft(text: string): void; onClose(): void;
  onOpenChat(id: string): void;
  /** Highlighted text waiting for this chat's message box, and how to queue some for a sub-thread. */
  incomingQuotes?: { id: string; quotes: ReplyQuote[] };
  onIncomingQuotesTaken?: (id: string) => void;
  onQueueQuote?: (chatId: string, quote: ReplyQuote) => void;
  onOpenWork(source: ChatEntry, id: string, work?: ChatEntry): void;
  onManageSkills?: () => void;
  onCreateSkill?: () => void;
}

/** A chat's host chrome only. Transcript, actions, chips and composer are the real thread screen. */
export function TalkOnlyChat(props: Props) {
  const {row, chats, settings, onClose, onOpenWork} = props;
  const live = useRef(props); live.current = props;
  // The box starts from this again if it is ever drawn anew, as after its machine was away.
  const draft = useRef(props.draft);
  const key = chatKey({hostId:row.hostId,room:row.id});
  const raw = chats.backendOf(row.hostId);
  const machine = {id:row.hostId,name:chats.machineName(row.hostId)};
  const online = chats.online(row.hostId);
  const ticket = chats.promoteTicket(row);
  const blocked = sendBlock(row, machine, chats.rooms[row.hostId], !!ticket) ?? chats.deliveryProblem;
  const [moving,setMoving] = useState(false);
  const movingRef = useRef(false); movingRef.current = moving;
  const [bots,setBots] = useState<ParticipantConfig[]>([]);
  const [adding,setAdding] = useState<ChatProfile[] | null>(null);
  const [problem,setProblem] = useState('');
  const [status,setStatus] = useState('');
  const [menu,setMenu] = useState<HTMLElement | null>(null);
  const [request,setRequest] = useState<{id:string;action:ThreadMenuRequest}>();
  const [rename,setRename] = useState(0);
  const [maximized,setMaximized] = useState(false);
  const act = (work: Promise<unknown>) => { void work.catch(error => setProblem(String(error))); };
  const backend = useMemo(() => raw ? chatThreadBackend(raw, {
    room:row.id,
    online:()=>live.current.chats.online(row.hostId),
    blocked:()=>sendBlock(live.current.row, machine, live.current.chats.rooms[row.hostId], movingRef.current || !!live.current.chats.promoteTicket(live.current.row)),
    historyBlocked:()=>promoteWait(live.current.chats.delivery?.snapshot().chats[key]?.outbox, row.hostId, row.id, machine.name)
      ? 'Wait for queued or uncertain messages to settle before changing chat history.' : null,
    cached:()=>{
      const snapshot = live.current.chats.delivery?.snapshot().chats[key]?.snapshot;
      return snapshot ? {snapshot,active:[],approvals:[]} : null;
    },
    remember:(state:RoomState)=>{ setBots(state.snapshot.participants); live.current.chats.remember(live.current.row,state.snapshot); },
    send:(text,skills)=>live.current.chats.send(live.current.row,text,skills),
    profile:id=>live.current.row.profiles[id] ?? live.current.profiles.find(p=>p.id===id)?.id,
  }) : null, [raw,key]);
  const send = (text:string, skills?: string[]) => { live.current.chats.send(live.current.row,text,skills); };
  const addBot = () => act(chats.profiles(row.hostId).then(list=>setAdding(list.filter(p=>p.ok && !bots.some(bot=>row.profiles[bot.id]===p.profile.id)))));
  const command = (action:ThreadMenuRequest) => setRequest({id:crypto.randomUUID(),action});
  const fork = async (title:string,upto:number | null) => {
    if (!raw || !online) throw Error('Connect to the machine before copying a chat.');
    const state = await backend!.roomState!(row.id);
    const id = `chat-${crypto.randomUUID()}`;
    // chat_import gives the copy its own chat metadata and profile mappings. Never create a Work room.
    const result = await raw.call<{id:string;room:RoomSnapshot;skipped:unknown[]}>('chat_import', {
      id,moveId:crypto.randomUUID(),title,
      participants:state.snapshot.participants.map(bot=>{
        const profile = row.profiles[bot.id];
        if (!profile) throw Error(`The saved profile for ${bot.display_name} is unknown. Refresh the original chat before copying it.`);
        return {profile,id:bot.id,display_name:bot.display_name,
        ...((bot.backend.kind==='agent'||bot.backend.kind==='open_ai_compatible') ? {model:bot.backend.model,effort:bot.effort} : {}),speed:bot.speed};}),
      entries:state.snapshot.transcript.filter(message=>upto===null || message.seq<upto),options:state.snapshot.options,
    });
    if (result.skipped?.length) setProblem('The copied chat has agents that need setup on this machine.');
    await chats.refresh(row.hostId);
    // App opens by machine+room, and resolves the fresh catalog on its next render.
    live.current.onOpenChat(result.id);
    return title;
  };
  const isChild = Boolean(cleanParentId(row.id, row.parentId));
  const canCreateSubThread = !isChild && online && !row.promotedTo && raw?.supports?.(SUB_THREADS_CAPABILITY) === true;
  const offersSubThread = online && !row.promotedTo && raw?.supports?.(SUB_THREADS_CAPABILITY) === true;
  const subThreadAnchors = raw?.supports?.(SUB_THREADS_ANCHOR_CAPABILITY) === true;
  // The links between a chat and its sub-threads stay while the machine is away.
  const rooms = chats.catalog.hosts[row.hostId]?.rooms ?? [];
  const subThreads = subThreadTargets(rooms, row.hostId, row.id);
  // The ⋯ menu passes no request. A message's action passes one and shows a rejection itself.
  const createSubThread = async (request?: SubThreadRequest) => {
    if (!raw || !canCreateSubThread) {
      if (request) throw new Error(isChild ? 'Sub-threads are limited to one level deep (1-level max).' : "A sub-thread can't be started from this chat right now.");
      return;
    }
    if (request?.into) {
      if (!subThreads.some(child => child.id === request.into)) throw new Error('That sub-thread is no longer available.');
      if (request.quote) live.current.onQueueQuote?.(request.into, request.quote);
      live.current.onOpenChat(request.into);
      return;
    }
    const id = `chat-${crypto.randomUUID()}`;
    const anchor = subThreadAnchors ? request?.anchor : undefined;
    await raw.call('sub_thread_create', { parentId: row.id, id, ...(anchor ? { fromSeq: anchor.fromSeq, fromOriginSeq: anchor.fromOriginSeq } : {}) });
    await chats.refresh(row.hostId);
    if (request?.quote) live.current.onQueueQuote?.(id, request.quote);
    live.current.onOpenChat(id);
  };
  const entries:MenuEntry[] = [
    {key:'rename',label:'Rename…',disabled:!online || !!row.promotedTo,onSelect:()=>setRename(n=>n+1)},
    {key:'move',label:'Move to a Work thread…',disabled:!online || !!row.promotedTo || isChild,onSelect:()=>setMoving(true)},
    {key:'new_sub_thread',label:'New sub-thread',side:isChild ? '1-level max' : undefined,reason:isChild ? '1-level max' : undefined,separated:true,disabled:!canCreateSubThread,onSelect:()=>act(createSubThread())},
    {key:'fork',label:'Copy into a new chat',disabled:!online,onSelect:()=>command('fork')},
    {key:'export',label:'Export…',onSelect:()=>command('export')},
    {key:'pdf',label:'Share as PDF…',onSelect:()=>command('share_pdf')},
    {key:'copy',label:'Copy',submenu:[{key:'markdown',label:'Markdown',onSelect:()=>command('copy_markdown')},{key:'reply',label:'Last reply',onSelect:()=>command('copy_reply')}]},
    {key:'archive',label:row.archived?'Unarchive':'Archive',separated:true,disabled:!online,onSelect:()=>act(chats.updateMeta(row,{archived:!row.archived}))},
    ...(raw?.supports?.('room_trash_v1')===true ? [{key:'trash',label:'Move to Trash',separated:true,disabled:!online,onSelect:()=>act(chats.setTrashed(row,true).then(onClose))}] : []),
    {key:'close',label:'Close',onSelect:onClose},
  ];
  const pending = chats.delivery?.snapshot().chats[key];
  const delivery = <>{pending?.outbox.filter(item=>item.accepted!=='done').map(item=>{
    const status=chatDeliveryStatus(item,machine);
    return <div className="chat-delivery-row" key={item.id}><span>{item.text}</span><small>{status.line}</small>{status.canRetry && <button className="ghost" onClick={()=>chats.retry(row,item.id)}>Retry</button>}</div>;
  })}</>;
  return <section className={`pane focused talk-only-pane${maximized?' talk-only-maximized':''}`} data-pane-id={row.id} data-host-id={row.hostId} aria-label={`Chat: ${row.title}`}>
    <div className="pane-head">
      <span className={`dot ${online?'idle':'failed'}`} />
      <span className="pane-ws">Chat</span>
      <ThreadName className="pane-title" title={row.title} label="Chat name" renameRequest={rename} onRename={title=>act(chats.updateMeta(row,{title}))} />
      <span className="pane-host">{machine.name}</span><span className="pane-folder">{status}</span><span className="spacer" /><span className="pane-counts" />
      {!row.promotedTo && <button className="ghost small" disabled={!online || !bots.length} onClick={()=>setMoving(true)}>Move to a Work thread</button>}
      <button className="icon small" title={maximized?'Restore layout':'Maximize'} aria-label={maximized?'Restore layout':'Maximize pane'} onClick={()=>setMaximized(v=>!v)}>{maximized?'▣':'□'}</button>
      <button className="icon small" aria-label={`More actions for ${row.title}`} aria-haspopup="menu" aria-expanded={!!menu} onClick={e=>setMenu(e.currentTarget)}>⋯</button>
      <button className="icon small" aria-label={`Close ${row.title}`} onClick={onClose}>×</button>
    </div>
    {menu && <MenuList id={`chat:${key}`} entries={entries} anchor={{rect:menu.getBoundingClientRect()}} opener={menu} onClose={()=>setMenu(null)} />}
    {row.promotedTo && <p className="desktop-chat-banner">Moved to a Work thread. This chat is kept as it was. <button className="ghost" onClick={()=>onOpenWork(row,row.promotedTo!)}>Open the Work thread</button></p>}
    {!row.promotedTo && ticket && <p className="desktop-chat-banner">A move to a Work thread wasn't confirmed. <button className="ghost" onClick={()=>setMoving(true)}>Finish or start over</button></p>}
    {!online && <p className="desktop-chat-banner">Reconnecting to {machine.name}. Messages wait here and go when it's back.</p>}
    {chats.deliveryHeld(row) && !row.trashedAt && <p className="desktop-chat-banner">Queued messages stay paused after Trash. Sending a new message also resumes delivery. <button type="button" className="ghost" disabled={!online} onClick={()=>act(chats.resumeDelivery(row))}>Resume queued messages</button></p>}
    {moving && <MoveToWorkDialog row={row} bots={bots} chats={chats} onClose={()=>setMoving(false)} onMoved={work=>{setMoving(false);onOpenWork(row,work.id,work);}} />}
    {adding && <div className="desktop-chat-banner">{adding.length ? adding.map(item=><button key={item.profile.id} onClick={()=>{setAdding(null);act(chats.addBot(row,item.profile.id));}}>{item.profile.display_name}</button>) : 'No other saved agents on this machine.'}<button className="ghost" onClick={()=>setAdding(null)}>Cancel</button></div>}
    {problem && <p className="chat-problem" role="status">{problem}</p>}
    <div className="pane-body">{backend ? <ChatPane key={key} talkOnly attach onSubThread={offersSubThread ? createSubThread : undefined} subThreadAnchors={subThreadAnchors} subThreadBlocked={isChild ? ONE_LEVEL_MAX : undefined} subThreads={subThreads} parentThread={parentThread(rooms, row.hostId, row.id, row.parentId)} incomingQuotes={props.incomingQuotes} onIncomingQuotesTaken={props.onIncomingQuotesTaken}
      pane={{id:row.id,kind:'chat',workspaceId:'',title:row.title}} cwd="" backend={backend}
      chatDraft={draft.current} onChatDraft={text=>{draft.current=text;live.current.onDraft(text);}} onChatSend={send} onManageSkills={props.onManageSkills} onCreateSkill={props.onCreateSkill} chatBlocked={blocked} chatReadOnly={!!row.promotedTo || !!ticket || moving} onChatAddBot={online?addBot:undefined} chatDelivery={delivery} onChatParticipants={setBots}
      agents={props.agents} profiles={props.profiles} onProfilesChange={props.onProfilesChange} disabledProviders={settings.disabledProviders} focused onActivity={()=>{}} onStatus={(_id,s)=>setStatus(s.text)}
      reveal={props.reveal} onRevealed={props.onRevealed} citationReveal={props.citationReveal} onCitationRevealed={props.onCitationRevealed} onOpenThreadCitation={props.onOpenThreadCitation} onFork={fork} menuRequest={request} onMenuDone={()=>setRequest(undefined)} onCopy={text=>act(deckClipboard.writeText(text))}
      chipParts={settings.botChips} thinkingIndicator={settings.thinkingIndicator} replyNames={settings.replyNames} workingPhrases={row.workingPhrases} confirmSteer={settings.confirmSteer} landingTexture={settings.landingTexture} codeRunButtons={false} /> : <p role="status">The chat's machine is unavailable.</p>}</div>
  </section>;
}
