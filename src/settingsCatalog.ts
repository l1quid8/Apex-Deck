// Shared catalog for grouped navigation, search, scope, anchors
import { LOCAL_HOST_NAME } from './hostFacts.ts';

export type SettingsScope = 'app' | 'host' | 'new-thread' | 'all';
export type Platform = 'mac' | 'windows' | 'linux';
export type SettingsSectionId =
  | 'general' | 'appearance' | 'voice' | 'providers' | 'agents' | 'skills' | 'code' | 'machines' | 'about';
/** Pages opened from a row on one of the sections, with a way back to it. */
export type SettingsPageId = 'gateway' | 'worktrees' | 'shortcuts' | 'computer' | 'phones' | 'print-grants';

export interface CatalogSection {
  id: SettingsSectionId;
  label: string;
  group: 'you' | 'work' | 'machines';
}

export interface CatalogPage {
  id: SettingsPageId;
  section: SettingsSectionId;
  label: string;
}

export interface CatalogEntry {
  id: string; // anchor
  section: SettingsSectionId;
  /** The page inside the section that holds it, when it isn't on the section itself. */
  page?: SettingsPageId;
  label: string;
  keywords: string[];
  scope: SettingsScope;
  scopeLabel: string;
  advanced?: boolean;
  anchorId: string;
  aliases?: string[];
  /** Where the entry exists at all: omitted means everywhere. */
  platforms?: Platform[];
}

export const CATALOG_SECTIONS: CatalogSection[] = [
  { id: 'general', label: 'General', group: 'you' },
  { id: 'appearance', label: 'Appearance', group: 'you' },
  { id: 'voice', label: 'Voice', group: 'you' },
  { id: 'providers', label: 'Providers', group: 'work' },
  { id: 'agents', label: 'Agents', group: 'work' },
  { id: 'skills', label: 'Skills & extensions', group: 'work' },
  { id: 'code', label: 'Code', group: 'work' },
  { id: 'machines', label: 'Machines', group: 'machines' },
  { id: 'about', label: 'About', group: 'machines' },
];

export const CATALOG_PAGES: CatalogPage[] = [
  { id: 'gateway', section: 'providers', label: 'Model gateway' },
  { id: 'worktrees', section: 'code', label: 'Worktrees' },
  { id: 'shortcuts', section: 'code', label: 'Keyboard shortcuts' },
  { id: 'computer', section: 'machines', label: 'Computer use' },
  { id: 'phones', section: 'machines', label: 'Phones' },
  { id: 'print-grants', section: 'machines', label: 'Command line grants' },
];

const SCOPE_LABEL: Record<SettingsScope, string> = {
  'app': 'All chats',
  'host': LOCAL_HOST_NAME,
  'new-thread': 'New threads only',
  'all': 'All chats'
};

// Full control coverage — every existing feature mapped to location + keywords
export const CATALOG_ENTRIES: CatalogEntry[] = [
  { id: 'apex-code-mode', section: 'agents', label: 'Apex Code Mode', keywords: ['batch','tools','context','auto','off','claude','codex'], scope: 'all', scopeLabel: 'All machines', anchorId: 'apex-code-mode' },
  { id: 'agent-copies', section: 'agents', label: 'Copies of one agent', keywords: ['copy','copies','subagent','parallel','instances','delegate'], scope: 'all', scopeLabel: 'All machines', anchorId: 'agent-copies' },
  { id: 'auto-compact', section: 'agents', label: 'Compact long chats', keywords: ['auto-compact','compact','context','full','summarize','memory'], scope: 'all', scopeLabel: 'All machines', anchorId: 'auto-compact' },
  // Appearance - full coverage from mockup README
  { id: 'mode', section: 'appearance', label: 'Appearance mode - Light, Dark, System', keywords: ['dark','light','theme','mode','system','appearance'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'mode' },
  { id: 'skin', section: 'appearance', label: 'Current preset', keywords: ['skin','preset','theme','classic','gallery'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'skin' },
  { id: 'skin-gallery', section: 'appearance', label: 'Built-in and saved presets', keywords: ['gallery','classic','smoked','tide','dusk','rose','frost','liquid','clay','saved','delete'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'skin-gallery' },
  { id: 'accent', section: 'appearance', label: 'Accent color and exact hex', keywords: ['accent','color','hex','picker','custom'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'accent' },
  { id: 'clay-presets', section: 'appearance', label: 'Accent colors Terracotta Sage Slate', keywords: ['clay','terracotta','sage','slate','preset','ember','paper'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'clay-presets', advanced: true },
  { id: 'corners', section: 'appearance', label: 'Corners radius', keywords: ['corners','radius','round'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'corners', advanced: true },
  { id: 'glow', section: 'appearance', label: 'Glow strength', keywords: ['glow','glass','active'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'glow', advanced: true },
  { id: 'frost', section: 'appearance', label: 'Frost blur', keywords: ['frost','blur','glass'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'frost', advanced: true },
  { id: 'surface', section: 'appearance', label: 'Opacity', keywords: ['surface','opacity','transparency'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'surface', advanced: true },
  { id: 'backdrop', section: 'appearance', label: 'Backdrop strength', keywords: ['backdrop','glass','strength'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'backdrop', advanced: true },
  { id: 'flat', section: 'appearance', label: 'Solid panels', keywords: ['flat','solid','glass'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'flat', advanced: true },
  { id: 'reply', section: 'appearance', label: 'Reply text serif or sans', keywords: ['reply','text','font','serif','sans','typeface'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'reply' },
  { id: 'edges', section: 'appearance', label: 'Panel edges', keywords: ['panel','edges','dividers','lines','strong','soft'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'edges' },
  { id: 'density', section: 'appearance', label: 'Density', keywords: ['density','compact','roomy','comfortable','rows'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'density' },
  { id: 'effects', section: 'appearance', label: 'Background effects', keywords: ['background','effects','pattern','glow','blur','ripple','animation','advanced','aurora','halo','mesh','horizon','stripes','rings','dots','spotlight','none','blobs'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'effects', advanced: true },
  { id: 'match-accent', section: 'appearance', label: 'Match accent', keywords: ['match','accent','glow','colors'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'match-accent', advanced: true },
  { id: 'glow-count', section: 'appearance', label: 'Number of glows', keywords: ['count','glows','add','remove'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'glow-count', advanced: true },
  { id: 'glow-colors', section: 'appearance', label: 'Glow colors', keywords: ['glow','colors'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'glow-colors', advanced: true },
  { id: 'glow-size', section: 'appearance', label: 'Glow size', keywords: ['size','glow','wide','tight'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'glow-size', advanced: true },
  { id: 'field-enable', section: 'appearance', label: 'Empty-thread field', keywords: ['empty','thread','field','glyph','animation'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'field-enable', advanced: true },
  { id: 'field-color', section: 'appearance', label: 'Field color and hex', keywords: ['field','color','hex','single'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'field-color', advanced: true },
  { id: 'rainbow-speed', section: 'appearance', label: 'Rainbow speed', keywords: ['rainbow','speed','hues','cycle'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'rainbow-speed', advanced: true },
  { id: 'ripple-shape', section: 'appearance', label: 'Third-click ripple shape', keywords: ['ripple','diamond','circle','logo','shape','click'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'ripple-shape', advanced: true },
  { id: 'chips', section: 'appearance', label: 'Agent chip style', keywords: ['chips','bot','agent','style','effort','usage','classic','dashed','tinted','stamp','stack','mono','ticket','keycap','tab','ledger','terminal','tiles'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'chips' },
  { id: 'reasoning-icon', section: 'appearance', label: 'Reasoning icon', keywords: ['effort','slider','chess','brain','dot','linked dots','branches','pulse'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'reasoning-icon' },
  { id: 'effort', section: 'appearance', label: 'Show effort', keywords: ['effort','thinking'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'effort' },
  { id: 'usage', section: 'appearance', label: 'Show usage', keywords: ['usage','context','plan'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'usage' },
  { id: 'saved-skins', section: 'appearance', label: 'Save named preset', keywords: ['save','skin','preset','name','gallery'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'saved-skins', advanced: true },
  { id: 'skin-transfer', section: 'appearance', label: 'Preset import export JSON', keywords: ['import','export','json','copy','paste','file','share'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'skin-transfer', advanced: true },
  { id: 'ai-prompt', section: 'appearance', label: 'Copy AI prompt', keywords: ['ai','prompt','generate','skin'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'ai-prompt', advanced: true },

  // General
  { id: 'user-name', section: 'general', label: 'Name', keywords: ['name','profile','you','me'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'user-name' },
  { id: 'user-nickname', section: 'general', label: 'Nickname', keywords: ['nickname','name','profile','call','address','agents','you'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'user-nickname' },
  { id: 'artifacts', section: 'general', label: 'Open new files beside the chat', keywords: ['artifacts','files','pane','open','notify','new'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'artifacts' },
  { id: 'reply-suggestions', section: 'general', label: 'Suggested next steps', keywords: ['suggestions','reply','decision','card','next','steps','off','merge'], scope: 'all', scopeLabel: 'All machines', anchorId: 'reply-suggestions' },
  { id: 'telemetry-layer', section: 'general', label: 'Emoji', keywords: ['emoji','telemetry','simplification','concise','persona','minimal','full','off','status'], scope: 'all', scopeLabel: 'All machines', anchorId: 'telemetry-layer' },
  { id: 'worktree-creation', section: 'code', page: 'worktrees', label: 'Worktrees', keywords: ['worktree','root','fetch','cleanup','delete','keep','environments','git'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'worktree-creation' },
  { id: 'agents-load-skills', section: 'agents', label: 'Load skills on their own', keywords: ['skills','guides','load','automatic','agents'], scope: 'all', scopeLabel: 'All machines', anchorId: 'agents-load-skills' },
  { id: 'agents-open-pull-requests', section: 'agents', label: 'Open pull requests with Full access', keywords: ['git','pr','pull','request','merge','branch','push','agents','full-access'], scope: 'all', scopeLabel: 'All machines', anchorId: 'agents-open-pull-requests' },
  { id: 'run-buttons', section: 'general', label: 'Run buttons on code', keywords: ['run','code','blocks','shell'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'run-buttons' },
  { id: 'reply-names', section: 'general', label: 'Name above replies', keywords: ['reply','name','model','agent','subtitle','heading','conversation'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'reply-names' },
  { id: 'thread-pulls', section: 'general', label: 'Pull requests under thread titles', keywords: ['pr','pull','request','github','number','icon','sidebar','thread','title','hide'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'thread-pulls' },
  { id: 'storage', section: 'machines', label: 'Saved work', keywords: ['saved','folder','location','finder','storage','data','show'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'storage' },
  { id: 'remembered', section: 'about', label: 'Remembered models', keywords: ['data','remembered','models','clear','suggestions','maintenance'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'remembered', advanced: true },
  { id: 'import', section: 'about', label: 'Older records', keywords: ['data','import','legacy','older','records','migration'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'older-records' },
  { id: 'version', section: 'about', label: 'Version and updates', keywords: ['version','updates','check','about','release','restart','app'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'updates' },
  { id: 'theme-shortcut', section: 'appearance', label: 'Theme / Appearance shortcut', keywords: ['theme','appearance','skin'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'mode' },

  // Calls
  { id: 'engine', section: 'voice', label: 'Call engine', keywords: ['calls','engine','local','realtime','gpt-live','voice','microphone','gpt-live-1.2','meta'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'engine' },
  { id: 'voice', section: 'voice', label: 'Voice for calls', keywords: ['voice','default','speaking','audio'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'voice' },
  { id: 'pause', section: 'voice', label: 'Pause before reply', keywords: ['calls','pause','silence','reply'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'pause' },
  { id: 'call-controls', section: 'voice', label: 'Call controls', keywords: ['calls','controls','bar','pill','layout'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'call-controls' },
  { id: 'live-voice', section: 'voice', label: 'GPT-Live voice and model', keywords: ['calls','live','realtime','voice','model','openai'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'live-voice' },

  // Threads
  { id: 'answers', section: 'agents', label: 'Who answers', keywords: ['threads','answers','who','addressed','turn','policy','mention','everyone','round robin'], scope: 'new-thread', scopeLabel: SCOPE_LABEL['new-thread'], anchorId: 'answers' },
  { id: 'rounds', section: 'agents', label: 'Agent-to-agent rounds', keywords: ['threads','rounds','model-to-model','unlimited','hops','agent'], scope: 'new-thread', scopeLabel: SCOPE_LABEL['new-thread'], anchorId: 'rounds' },
  { id: 'access', section: 'agents', label: 'Access for new agents Read/Ask/Edits/Full', keywords: ['threads','access','read','ask','edits','full','permissions'], scope: 'new-thread', scopeLabel: SCOPE_LABEL['new-thread'], anchorId: 'access' },
  { id: 'steer', section: 'agents', label: 'Ask before interrupting', keywords: ['threads','steer','confirm','interrupting','steering'], scope: 'new-thread', scopeLabel: SCOPE_LABEL['new-thread'], anchorId: 'steer' },
  { id: 'status-emojis', section: 'agents', label: 'Status emoji', keywords: ['threads','emojis','status','formatting','prettier','readable'], scope: 'new-thread', scopeLabel: SCOPE_LABEL['new-thread'], anchorId: 'status-emojis' },

  // Terminal
  { id: 'print-grants', section: 'machines', page: 'print-grants', label: 'Command line grants', keywords: ['cli','terminal','print','grants','apex -p','permissions','expiry','unlimited','revoke'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'print-grants' },
  { id: 'terminal-font', section: 'code', label: 'Terminal font size', keywords: ['terminal','font','size','text','monospace'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'terminal-font' },
  { id: 'scrollback', section: 'code', label: 'Scrollback lines', keywords: ['scrollback','terminal','lines'], scope: 'all', scopeLabel: SCOPE_LABEL.all, anchorId: 'scrollback' },

  // Providers
  { id: 'provider-list', section: 'providers', label: 'Subscriptions', keywords: ['providers','api','models','claude','codex','deepseek','ollama','configured','installed','hidden','visibility','show','hide','tools'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'provider-list' },
  { id: 'api-providers', section: 'providers', label: 'API providers', keywords: ['provider','endpoint','base url','address','api','key','openai','openrouter','deepseek','xai','venice','groq','gemini','ollama','add'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'api-providers' },
  { id: 'api-key', section: 'providers', label: 'API keys', keywords: ['api','keys','models','status','credentials','keychain','openai','deepseek','xai','venice','image','usage'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'api-key' },
  { id: 'plaid-keys', section: 'providers', label: 'Finance (Plaid)', keywords: ['plaid','finance','keys','api','bank','cards','trial','byok','keychain'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'plaid-keys' },

  // Computers (Hosts)
  { id: 'connections', section: 'machines', label: 'SSH connections', keywords: ['hosts','computers','remote','ssh','key','disconnected','connected','status'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'connections' },
  { id: 'computer-add', section: 'machines', label: 'Add computer', keywords: ['add','host','computers','ssh'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'connections' },
  { id: 'computer-edit', section: 'machines', label: 'Edit / Remove computer', keywords: ['edit','remove','computers','ssh','diagnostic'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'connections' },

  // Phones
  { id: 'paired', section: 'machines', page: 'phones', label: 'Paired phones', keywords: ['phones','paired','devices','rename','access','full','chat'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'paired' },
  { id: 'phone-remote', section: 'machines', page: 'phones', label: 'Remote connections and network', keywords: ['remote','network','addresses','port','udp','endpoint','advertised'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'paired' },
  { id: 'phone-tier', section: 'machines', page: 'phones', label: 'Phone access tier and revoke', keywords: ['access','tier','revoke','phone','chat','full'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'paired' },

  // Unified Computer Use
  { id: 'ucu-enable', section: 'machines', page: 'computer', label: 'Computer use', keywords: ['unified computer use','computer','use','enable','desktop','tools'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'ucu-enable' },
  { id: 'ucu-app-prompts', section: 'machines', page: 'computer', label: 'App permissions: ask for each app or skip prompts', keywords: ['app','permissions','ask','skip','prompts','full','access','approval'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'ucu-app-prompts' },
  { id: 'ucu-status', section: 'machines', page: 'computer', label: 'Mac permissions and setup', keywords: ['setup','permissions','accessibility','screen','recording','input','monitoring'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'ucu-status', platforms: ['mac'] },
  { id: 'ucu-away', section: 'machines', page: 'computer', label: "Keep working while I'm away", keywords: ['away','lock','locked','idle','sleep','awake','shield','unattended','prompts'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'ucu-away' },
  { id: 'thread-grants', section: 'machines', page: 'computer', label: 'Approval per Work thread', keywords: ['thread','grants','approval','allow','apps','permissions'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'ucu-enable' },
  { id: 'cursor', section: 'machines', page: 'computer', label: 'Cursor indicator and labels', keywords: ['cursor','pointer','mouse','labels','bubble','duration','indicator'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-style', section: 'machines', page: 'computer', label: 'Cursor style presets', keywords: ['cursor','style','preset','default','simple','ring','pointer','custom'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-colors', section: 'machines', page: 'computer', label: 'Cursor colors fill accent outline', keywords: ['cursor','colors','fill','accent','outline','rim','hex'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-size', section: 'machines', page: 'computer', label: 'Cursor size', keywords: ['cursor','size','scale','large','small'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-effects', section: 'machines', page: 'computer', label: 'Cursor ripple highlight', keywords: ['cursor','ripple','highlight','target','effect','click'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-image', section: 'machines', page: 'computer', label: 'Custom cursor PNG image', keywords: ['cursor','image','png','custom','upload','reset'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },
  { id: 'cursor-motion', section: 'machines', page: 'computer', label: 'Cursor motion travel dwell timing', keywords: ['cursor','motion','travel','dwell','linger','bow','overshoot','tremor','speed'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor-customize' },
  { id: 'cursor-labels', section: 'machines', page: 'computer', label: 'Cursor action labels', keywords: ['cursor','labels','action','description'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'cursor' },

  // Gateway
  { id: 'gateway-endpoint', section: 'providers', page: 'gateway', label: 'Gateway endpoint and URL', keywords: ['gateway','endpoint','url','network','localhost','port','save'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'gateway-endpoint' },
  { id: 'gateway-network', section: 'providers', page: 'gateway', label: 'Network configuration', keywords: ['listen','address','port','http','https','advanced'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'gateway-endpoint' },
  { id: 'gateway-keys', section: 'providers', page: 'gateway', label: 'Gateway API keys and providers', keywords: ['gateway','keys','providers','access','key','creation','revoke','usage','spend','scope','daily'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'gateway-endpoint' },

  // Extensions (Mods)
  { id: 'extension-list', section: 'skills', label: 'Installed extensions', keywords: ['extensions','mods','plugin','status','purpose','commands','capabilities','permissions'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'extension-list' },
  { id: 'extension-manage', section: 'skills', label: 'Manage extension & permissions', keywords: ['add','reload','reinstall','remove','enable','options','file','folder','picker'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'extension-list' },
  { id: 'extension-mcp', section: 'skills', label: 'MCP servers add or remove', keywords: ['mcp','server','add','remove','tools','claude','codex','url','command','http','sse','by hand','manual'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'extension-mcp' },
  { id: 'extension-skills', section: 'skills', label: 'Deck skills library', keywords: ['skill','skills','library','create','creator','import','export','instructions','prompts','tools','SKILL.md','design','engineering','quality'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'extension-skills' },


  // Shortcuts
  { id: 'shortcut-list', section: 'code', page: 'shortcuts', label: 'Keyboard shortcuts', keywords: ['shortcuts','hotkeys','keyboard','navigation','threads','panes','composer'], scope: 'host', scopeLabel: SCOPE_LABEL.host, anchorId: 'shortcut-list' },

];

export function searchSettings(query: string, entries: CatalogEntry[], visible?: Set<SettingsSectionId | SettingsPageId>, platform?: Platform): CatalogEntry[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const tokens = q.split(/\s+/).filter(Boolean);
  let filtered = entries;
  if (platform) {
    filtered = filtered.filter(e => !e.platforms || e.platforms.includes(platform));
  }
  if (visible) {
    filtered = filtered.filter(e => visible.has(e.section) && (!e.page || visible.has(e.page)));
  }
  const scored = filtered.map(e => {
    const section = CATALOG_SECTIONS.find(s => s.id === e.section)?.label ?? e.section;
    const page = CATALOG_PAGES.find(p => p.id === e.page)?.label ?? '';
    const hay = `${e.label} ${e.keywords.join(' ')} ${section} ${page}`.toLowerCase();
    const aliasHay = (e.aliases||[]).join(' ').toLowerCase();
    let score = 0;
    // exact label match highest
    if (e.label.toLowerCase().includes(q)) score += 100;
    if (hay.includes(q)) score += 50;
    if (aliasHay.includes(q)) score += 40;
    for (const tok of tokens) {
      if (e.label.toLowerCase().includes(tok)) score += 20;
      if (e.keywords.some(k=>k.includes(tok))) score += 10;
      if (hay.includes(tok)) score += 5;
    }
    return { entry: e, score };
  }).filter(x=>x.score>0).sort((a,b)=>b.score-a.score).slice(0, 30);
  return scored.map(s=>s.entry);
}

export function groupSections(): CatalogSection[][] {
  return (['you', 'work', 'machines'] as const).map((group) => CATALOG_SECTIONS.filter((section) => section.group === group));
}

/** What older versions, menus and links called a section, and where it is now. */
const MOVED: Record<string, SettingsSectionId | SettingsPageId> = {
  calls: 'voice', threads: 'agents', git: 'agents', terminal: 'code', models: 'providers',
  computers: 'machines', hosts: 'machines', extensions: 'skills', mods: 'skills', data: 'about',
};

/** The section, and the page inside it, that a name leads to. */
export function resolvePlace(input: string): { section: SettingsSectionId; page: SettingsPageId | null } | null {
  const lower = input.toLowerCase();
  const id = MOVED[lower] ?? lower;
  const page = CATALOG_PAGES.find((item) => item.id === id);
  if (page) return { section: page.section, page: page.id };
  const section = CATALOG_SECTIONS.find((item) => item.id === id);
  return section ? { section: section.id, page: null } : null;
}

/** Entries that older versions kept in Search Deck's recents under another name. */
const MOVED_ENTRIES: Record<string, string> = {
  'storage-location': 'storage', 'older-records': 'import', maintenance: 'remembered', updates: 'version', 'build-details': 'version',
};

/** The entry a saved or searched id names, and the place that opens it. */
export function entryPlace(id: string): { id: string; place: SettingsSectionId | SettingsPageId } | null {
  const entry = CATALOG_ENTRIES.find((item) => item.id === (MOVED_ENTRIES[id] ?? id));
  return entry ? { id: entry.id, place: entry.page ?? entry.section } : null;
}

export type StudioTab = "customize" | "material" | "details" | "share";

/** Where each Appearance search result lives on the Studio page. A key with no
 *  `control` entry is the control's own data-ctl name. */
export const STUDIO_ANCHORS: Record<string, { tab: StudioTab; control?: string }> = {
  mode: { tab: "customize" }, skin: { tab: "customize", control: "preset" }, "skin-gallery": { tab: "customize", control: "preset" },
  accent: { tab: "customize" }, "clay-presets": { tab: "customize", control: "accent" }, corners: { tab: "customize" }, density: { tab: "customize" }, reply: { tab: "customize" },
  edges: { tab: "material" }, glow: { tab: "material" }, frost: { tab: "material" }, surface: { tab: "material" }, backdrop: { tab: "material" }, flat: { tab: "material" },
  effects: { tab: "material", control: "pattern" }, "match-accent": { tab: "material", control: "glow-colors" }, "glow-count": { tab: "material" }, "glow-colors": { tab: "material" }, "glow-size": { tab: "material" },
  "field-enable": { tab: "details", control: "field" }, "field-color": { tab: "details", control: "field" }, "rainbow-speed": { tab: "details", control: "field" }, "ripple-shape": { tab: "details", control: "field" },
  "reasoning-icon": { tab: "details" }, chips: { tab: "details" }, effort: { tab: "details" }, usage: { tab: "details" },
  "saved-skins": { tab: "customize", control: "preset" }, "skin-transfer": { tab: "share", control: "transfer" }, "ai-prompt": { tab: "share" },
};
