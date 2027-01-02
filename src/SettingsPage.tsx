// Settings: reorganized for usability - grouped nav, search, true black palette, explicit Light/Dark/System
import { artifactAutoOpen, setArtifactAutoOpen } from "./artifacts";
import { AppearanceStudio } from "./AppearanceStudio";
import { ReplySuggestionsSetting } from "./ReplySuggestionsSetting";
import { TelemetryLayerSetting } from "./TelemetryLayerSetting";
import { AutoCompactSetting } from "./AutoCompactSetting";
import { AgentsOpenPullRequestsSetting } from "./AgentsOpenPullRequestsSetting";
import { CodeModeControl } from "./CodeModeControl";
import { AgentCopiesControl } from "./AgentCopiesControl";
import type { AppearanceStudioState } from "./useAppearanceDraft";
import { useSystemDark } from "./useAppearance";
import { WorktreeSettings } from "./WorktreeSettings";
import { CATALOG_PAGES, CATALOG_SECTIONS, CATALOG_ENTRIES, groupSections, searchSettings as catalogSearch, resolvePlace, type SettingsPageId, type SettingsSectionId, type CatalogEntry } from "./settingsCatalog";
import { Glyph, type GlyphName } from "./SidebarIcons";
import { ProviderDialog } from "./ProviderDialog";
import { ProviderLogo } from "./providerLogos";
import { agentsLine, providerLogoFor } from "./providerList.ts";
import { useProviders } from "./useProviders";
import { SignInDialog } from "./SignInDialog";
import { loginSummary, useProviderLogins, type LoginTool } from "./useProviderLogins.ts";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Backend, HostEntry, ProviderConnection, ProviderLogin, KeyState } from "./backend";
import { forgetModels, rememberedModels } from "./modelMemory";
import { isWindows, showInFileManagerLabel } from "./paths";
import { LOCAL_HOST_NAME, LOCAL_HOST_REFERENCE } from "./hostFacts.ts";
import { CREDENTIAL_LOADING, canOfferAddKey, credentialNote, statusesFromLookup, type CredentialStatus } from "./credentialStatus.ts";
import { withFinanceTimeout } from "./moreDataStore.ts";
import { providerEnabled } from "./providers";
import { CALL_VOICES, DEFAULT_LIVE_MODEL, DEFAULT_META_MODEL, DEFAULT_REALTIME_MODEL, DEFAULT_REALTIME_VOICE, LIVE_MODELS, LIVE_SUBSCRIPTION_NOTICE, META_MODELS, REALTIME_MODELS, REALTIME_VOICES, defaultVoiceOf, readVoiceSettings, realtimeVoiceLabel } from "./voice/settings";
import { VoiceSampleButton } from "./voice/VoiceSampleButton";
import { CALL_LOOKS, voiceLabel } from "./voice/callView";
import { REPLY_NAME_CHOICES, readReplyNames } from "./replyNames";
import { FONT_SIZES, MAX_ROUNDS, SCROLLBACK_CHOICES, keyNamesIn, type AppSettings } from "./settings";
import { SettingsSwitch } from "./SettingsSwitch";
import { HostsSettings } from "./HostsSettings";
import { LegacyImportPanel } from "./LegacyImportScreen";
import { ModelGatewaySettings } from "./ModelGatewaySettings";
import { gatewayOwner } from "./modelGateway";
import { ModsSettings } from "./ModsSettings";
import { ExtensionsToolsSettings } from "./ExtensionsToolsSettings";
import { DeckSkillsSettings } from "./DeckSkillsSettings";
import { PhonesSettings } from "./PhonesSettings";
import { PrintGrantSettings } from "./PrintGrantSettings";
import { ComputerUseSettings } from "./ComputerUseSettings";
import { shortcutList } from "./shortcuts";
import { updateActions, updateNote, type UpdateStatus } from "./updates.ts";
import type { Access, AgentInfo, ParticipantConfig, TurnPolicy } from "./types";

/** A section, a page inside one, or a name an older version used for either. */
export type SettingsSection = SettingsSectionId | SettingsPageId | 'hosts' | 'calls' | 'threads' | 'git' | 'terminal' | 'mods' | 'models' | 'computers' | 'extensions' | 'data';

const ICONS: Record<SettingsSectionId, GlyphName> = {
  general: 'gear', appearance: 'contrast', voice: 'mic', providers: 'plug', agents: 'bot',
  skills: 'sparkle', code: 'code', machines: 'laptop', about: 'info',
};

interface Props {
  section: SettingsSection;
  onSection: (section: SettingsSection) => void;
  settings: AppSettings;
  onChange: (settings: AppSettings) => void;
  appearanceStudio: AppearanceStudioState;
  agents: AgentInfo[];
  profiles: ParticipantConfig[];
  backend: Backend;
  onHostsChanged?: (list: HostEntry[], removedId?: string) => void;
  updates?: UpdateStatus | null;
  onRestartToUpdate?: () => void;
  onClose: () => void;
  /** A setting to open and mark, from Search Deck. A new `nonce` asks again. */
  jump?: { id: string; nonce: number };
  /** Skills are kept per machine. `backend` is null while that machine can't be reached. */
  skills?: SkillsTarget;
}

interface SkillsTarget { machines: { id: string; name: string }[]; host: string; onHost(id: string): void; backend: Backend | null }

function Row({ id, label, note, children, highlight }: { id?: string; label: string; note?: ReactNode; children?: ReactNode; highlight?: boolean }) {
  return <div className={`settings-row ${highlight ? 'highlight' : ''}`} id={id} tabIndex={-1}>
    <div className="settings-label"><strong>{label}</strong>{note && <small>{note}</small>}</div>
    {children}
  </div>;
}

function Stepper({ value, min, max, unit, label, onChange }: { value: number; min: number; max: number; unit?: string; label: string; onChange: (value: number) => void }) {
  return <span className="stepper">
    <button type="button" aria-label={`Less ${label}`} disabled={value <= min} onClick={() => onChange(value - 1)}>−</button>
    <output aria-label={label}>{value}{unit ? ` ${unit}` : ""}</output>
    <button type="button" aria-label={`More ${label}`} disabled={value >= max} onClick={() => onChange(value + 1)}>+</button>
  </span>;
}

export function SettingsPage({ section, onSection, settings, onChange, appearanceStudio, agents, profiles, backend, onHostsChanged, updates = null, onRestartToUpdate, onClose, jump, skills }: Props) {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const systemDark = useSystemDark();
  const navFocusRef = useRef<HTMLElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const place = resolvePlace(section);
  const resolvedSection: SettingsSectionId = place?.section ?? 'general';
  const page: SettingsPageId | null = place?.page ?? null;

  const [searchQuery, setSearchQuery] = useState('');
  const [searchResults, setSearchResults] = useState<CatalogEntry[]>([]);
  const [highlightId, setHighlightId] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<'idle' | 'saving' | 'saved' | 'error'>('idle');
  const [focusedResultIdx, setFocusedResultIdx] = useState(-1);
  const pendingOps = useRef<Map<string, { seq: number; state: 'saving' | 'saved' | 'error' }>>(new Map());
  const idleTimer = useRef<any>(null);
  const lastSettingsJson = useRef<string>('');
  const expandedAdvanced = useRef<Set<string>>(new Set());

  // What this machine and connection can show.
  const visible = useMemo(() => {
    const ids = new Set<SettingsSectionId | SettingsPageId>([...CATALOG_SECTIONS, ...CATALOG_PAGES].map(s=>s.id));
    if (backend.demo || !backend.hosts) ids.delete('phones');
    if (backend.demo || backend.host?.id !== 'local') ids.delete('print-grants');
    if (!gatewayOwner(backend)) ids.delete('gateway');
    return ids;
  }, [backend]);
  // Search only offers a row this machine shows.
  const entries = useMemo(() => CATALOG_ENTRIES.filter((entry) =>
    (entry.anchorId !== 'connections' || (backend.hosts && !backend.demo))
    && (entry.id !== 'agents-open-pull-requests' || !backend.supports || backend.supports('git_settings_v1'))), [backend]);

  // Arriving at a section means leaving the results, or the page would stay hidden behind them.
  // The scroll comes before the focus below, which brings its row back into view.
  useEffect(() => { setSearchQuery(''); setSearchResults([]); setFocusedResultIdx(-1); mainRef.current?.scrollTo?.(0, 0); }, [resolvedSection, page]);
  // A page takes focus on its way back; leaving it returns focus to the row that opened it.
  const lastPage = useRef<SettingsPageId | null>(null);
  useEffect(() => {
    const left = lastPage.current;
    lastPage.current = page;
    if (page) mainRef.current?.querySelector<HTMLButtonElement>(".settings-back")?.focus();
    else if (left && mainRef.current?.querySelector<HTMLButtonElement>(`#open-${left}`)) mainRef.current.querySelector<HTMLButtonElement>(`#open-${left}`)!.focus();
    else navFocusRef.current?.querySelector<HTMLButtonElement>("button.active")?.focus();
  }, [resolvedSection, page]);

  // Keyboard: Escape clears search before closing, Cmd+F focuses search, Arrow nav for results
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      const meta = event.metaKey || event.ctrlKey;
      if (meta && event.key.toLowerCase() === 'f') {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
        setFocusedResultIdx(searchResults.length ? 0 : -1);
        return;
      }
      // Search result keyboard navigation when search active.
      // Only while focus is inside the search field or on a result button: never
      // hijack Enter or the arrows once Tab moved focus to Clear, nav or Close.
      const focusTarget = event.target instanceof Element ? event.target : null;
      const inSearch = Boolean(focusTarget?.closest('.settings-search-wrap') || focusTarget?.closest('.search-result'));
      if (inSearch && searchQuery && searchResults.length) {
        if (event.key === 'ArrowDown') {
          event.preventDefault();
          setFocusedResultIdx(prev => {
            const next = prev < 0 ? 0 : Math.min(prev + 1, searchResults.length - 1);
            // focus the button element
            requestAnimationFrame(() => {
              const btn = mainRef.current?.querySelectorAll('.search-result')[next] as HTMLElement | undefined;
              btn?.focus();
            });
            return next;
          });
          return;
        }
        if (event.key === 'ArrowUp') {
          event.preventDefault();
          setFocusedResultIdx(prev => {
            const next = prev <= 0 ? searchResults.length - 1 : prev - 1;
            requestAnimationFrame(() => {
              const btn = mainRef.current?.querySelectorAll('.search-result')[next] as HTMLElement | undefined;
              btn?.focus();
            });
            return next;
          });
          return;
        }
        if (event.key === 'Enter' && focusedResultIdx >= 0) {
          event.preventDefault();
          const entry = searchResults[focusedResultIdx];
          if (entry) navigateToResult(entry);
          return;
        }
      }
      if (event.key === 'Escape' && !event.defaultPrevented) {
        if (searchQuery) {
          event.preventDefault();
          setSearchQuery('');
          setSearchResults([]);
          setFocusedResultIdx(-1);
          searchRef.current?.focus();
          return;
        }
        // Close the disclosure that actually holds focus, not the first one on the page.
        const focusedEl = document.activeElement instanceof Element ? document.activeElement : null;
        const candidate = focusedEl && mainRef.current?.contains(focusedEl) ? focusedEl.closest('details[open]') : null;
        const openDetails = candidate instanceof HTMLDetailsElement ? candidate : null;
        if (openDetails) {
          event.preventDefault();
          openDetails.open = false;
          (openDetails.querySelector('summary') as HTMLElement)?.focus();
          return;
        }
        if (page) { event.preventDefault(); onSection(resolvedSection); return; }
        onClose();
      }
    };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [onClose, onSection, page, resolvedSection, searchQuery, searchResults, focusedResultIdx]);

  const handleSearch = useCallback((q: string) => {
    setSearchQuery(q);
    if (!q.trim()) { setSearchResults([]); setFocusedResultIdx(-1); return; }
    const results = catalogSearch(q, entries, visible, isWindows ? 'windows' : mac ? 'mac' : 'linux');
    setSearchResults(results);
    setFocusedResultIdx(results.length ? 0 : -1);
  }, [entries, visible, mac]);

  const navigateToResult = useCallback((entry: CatalogEntry) => {
    const target = entry.page ?? entry.section;
    if (target !== (page ?? resolvedSection)) onSection(target);
    setSearchQuery('');
    setSearchResults([]);
    setFocusedResultIdx(-1);
    setHighlightId(entry.anchorId);
    // Expand advanced if needed
    if (entry.advanced) {
      expandedAdvanced.current.add(entry.section + '-' + entry.id);
    }
    requestAnimationFrame(() => {
      // Try find element by id, or fallback to section
      let el = document.getElementById(entry.anchorId);
      if (!el) el = document.getElementById(entry.id);
      // Special: appearance chip style etc inside appearance page
      if (!el) el = mainRef.current?.querySelector(`[id="${entry.anchorId}"]`) as HTMLElement;
      if (el) {
        const details = el.closest('details');
        if (details) (details as HTMLDetailsElement).open = true;
        el.scrollIntoView({ block: 'center', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
        (el as HTMLElement).focus({ preventScroll: true });
        const target = el;
        target.classList.add('search-highlight');
        setTimeout(()=>target.classList.remove('search-highlight'), 2200);
      } else {
        mainRef.current?.focus();
      }
    });
  }, [onSection, page, resolvedSection]);

  // Search Deck asked for one setting: open it and mark it, once per request.
  const jumped = useRef(0);
  useEffect(() => {
    if (!jump || jump.nonce === jumped.current) return;
    jumped.current = jump.nonce;
    const entry = CATALOG_ENTRIES.find((e) => e.id === jump.id);
    if (entry) navigateToResult(entry);
  }, [jump, navigateToResult]);

  // Save feedback — tied to actual versioned persistence operations.
  // Never synthesize "Saved" from elapsed time (no timer-based success claim).
  useEffect(() => {
    const json = (() => { try { return JSON.stringify(settings); } catch { return ''; } })();
    if (lastSettingsJson.current === json) return;
    const isInitial = lastSettingsJson.current === '';
    lastSettingsJson.current = json;
    if (isInitial || json === '') return;
    // An edit occurred: enter saving state immediately until actual persistence ack or error arrives
    if (idleTimer.current) clearTimeout(idleTimer.current);
    setSaveState('saving');
  }, [settings]);

  // Listen for storage save errors or successful save events.
  useEffect(() => {
    const update = () => {
      if (idleTimer.current) clearTimeout(idleTimer.current);
      const states = [...pendingOps.current.values()].map(op => op.state);
      const state = states.includes('error') ? 'error' : states.includes('saving') ? 'saving' : 'saved';
      setSaveState(state);
      if (state === 'saved') idleTimer.current = setTimeout(() => {
        setSaveState(current => current === 'saved' ? 'idle' : current);
      }, 1800);
    };
    const detailOf = (e: Event) => {
      const detail = (e as CustomEvent).detail;
      return detail && typeof detail.source === 'string' && Number.isSafeInteger(detail.seq)
        ? detail as {source: string; seq: number} : null;
    };
    const onSavePending = (e: Event) => {
      const detail = detailOf(e);
      if (!detail) return;
      const current = pendingOps.current.get(detail.source);
      if (current && current.seq >= detail.seq) return;
      pendingOps.current.set(detail.source, {seq: detail.seq, state: 'saving'});
      update();
    };
    const finish = (e: Event, state: 'saved' | 'error') => {
      const detail = detailOf(e);
      if (!detail) return;
      const current = pendingOps.current.get(detail.source);
      if (!current || current.seq !== detail.seq || current.state !== 'saving') return;
      pendingOps.current.set(detail.source, {seq: detail.seq, state});
      update();
    };
    const onSaved = (e: Event) => finish(e, 'saved');
    const onStorageError = (e: Event) => finish(e, 'error');
    window.addEventListener('settings-save-pending', onSavePending);
    window.addEventListener('settings-saved', onSaved);
    window.addEventListener('settings-save-error', onStorageError);
    return () => {
      window.removeEventListener('settings-save-pending', onSavePending);
      window.removeEventListener('settings-saved', onSaved);
      window.removeEventListener('settings-save-error', onStorageError);
      if (idleTimer.current) clearTimeout(idleTimer.current);
    };
  }, []);

  const currentSec = CATALOG_SECTIONS.find(s=>s.id===resolvedSection) ?? CATALOG_SECTIONS[0];
  const currentPage = page && CATALOG_PAGES.find(p=>p.id===page);

  const searching = searchResults.length>0 || Boolean(searchQuery.trim());
  const studio = resolvedSection==='appearance' && !searching;

  return <div className={`settings settings-v2${resolvedSection==='appearance' ? ' appearance-neutral' : ''}`}>
    <aside className="settings-nav settings-nav-v2">
      <div className="settings-nav-head">
        <h1>Settings</h1>
        <button className="icon" onClick={onClose} aria-label="Close settings" title="Close settings (Esc)">×</button>
      </div>
      <div className="settings-search-wrap">
        <span aria-hidden="true" className="search-icon">⌕</span>
        <input ref={searchRef} type="search" aria-label="Search settings" placeholder="Search settings" value={searchQuery} onChange={e=>handleSearch(e.target.value)} />
        <kbd>{mac ? '⌘ F' : 'Ctrl+F'}</kbd>
        {searchQuery && <button className="icon search-clear" aria-label="Clear search" onClick={()=>handleSearch('')}>×</button>}
      </div>
      <nav ref={navFocusRef} aria-label="Settings sections">
        {groupSections().map(group => <div className="nav-group" key={group[0].id}>
          {group.map(s => (
            <button key={s.id} className={s.id===resolvedSection ? "active nav-item" : "nav-item"} aria-current={s.id===resolvedSection ? "page" : undefined} onClick={()=>{ setSearchQuery(''); setSearchResults([]); setFocusedResultIdx(-1); onSection(s.id); }}>
              <span className="nav-icon" aria-hidden="true"><Glyph name={ICONS[s.id]} size={17} /></span>
              <span className="nav-label">{s.label}</span>
              {s.id==='appearance' && appearanceStudio.pending.length>0 && <span className="appearance-draft-count" aria-label={`${appearanceStudio.pending.length} unapplied`}>{appearanceStudio.pending.length}</span>}
            </button>
          ))}
        </div>)}
      </nav>
      <div className={`settings-nav-foot${saveState==='idle' ? " quiet" : ""}`}>
        <span className="save-state-inline" role="status" aria-live="polite">
          {saveState==='saving' ? 'Saving…' : saveState==='saved' ? '✓ Saved' : saveState==='error' ? 'Could not save' : ''}
        </span>
      </div>
    </aside>
    <main className={`settings-main${studio ? ' studio-main' : ''}`} ref={mainRef} tabIndex={-1}>
      {studio ? <AppearanceStudio studio={appearanceStudio} settings={settings} systemDark={systemDark} highlightId={highlightId} onHighlightUsed={()=>setHighlightId(null)} /> : <div className="settings-column">
        {searchResults.length>0 || searchQuery.trim() ? (
          <div className="settings-search-results">
            <div className="settings-head">
              <h2>Find a setting</h2>
              <p>{searchResults.length} {searchResults.length===1 ? 'result' : 'results'} for "{searchQuery}"</p>
            </div>
            <div className="settings-card search-results-card">
              {searchResults.length ? searchResults.map((r, i)=>(
                <button key={r.id + r.section} className={i===focusedResultIdx ? "search-result active" : "search-result"} data-result-index={i} onFocus={()=>setFocusedResultIdx(i)} onClick={()=>navigateToResult(r)}>
                  <strong>{r.label}</strong>
                  <span>{CATALOG_SECTIONS.find(s=>s.id===r.section)?.label}{r.page && r.page!==r.id ? ` › ${CATALOG_PAGES.find(p=>p.id===r.page)?.label}` : ''}</span>
                </button>
              )) : <div className="settings-empty"><strong>No settings found</strong><span>Try voice, dark, SSH, API key or cursor.</span></div>}
            </div>
          </div>
        ) : (
          <>
            <header className="settings-head">
              {currentPage && <button type="button" className="settings-back" onClick={()=>onSection(resolvedSection)}><Glyph name="chevLeft" size={14} />{currentSec.label}</button>}
              <h2>{currentPage ? currentPage.label : currentSec.label}</h2>
            </header>

            {!page && resolvedSection==='general' && <General settings={settings} onChange={onChange} backend={backend} />}
            {!page && resolvedSection==='voice' && <CallsSection settings={settings} onChange={onChange} backend={backend} highlightId={highlightId} onKeys={()=>navigateToResult(CATALOG_ENTRIES.find(e=>e.id==='api-key')!)} />}
            {!page && resolvedSection==='providers' && <>
              <ProvidersSection settings={settings} onChange={onChange} agents={agents} profiles={profiles} backend={backend} highlightId={highlightId} />
              {visible.has('gateway') && <div className="settings-card"><PageRow page="gateway" onOpen={onSection} /></div>}
            </>}
            {!page && resolvedSection==='agents' && <AgentsSection settings={settings} profiles={profiles} onChange={onChange} backend={backend} highlightId={highlightId} />}
            {!page && resolvedSection==='skills' && <ExtensionsSection backend={backend} highlightId={highlightId} skills={skills} profiles={profiles} disabledProviders={settings.disabledProviders ?? NO_PROVIDERS} />}
            {!page && resolvedSection==='code' && <>
              <TerminalSection settings={settings} onChange={onChange} highlightId={highlightId} />
              <div className="settings-card">
                <PageRow page="worktrees" onOpen={onSection} />
                <PageRow page="shortcuts" onOpen={onSection} />
              </div>
            </>}
            {!page && resolvedSection==='machines' && <MachinesSection backend={backend} onHostsChanged={onHostsChanged} visible={visible} onOpen={onSection} />}
            {!page && resolvedSection==='about' && <AboutSection backend={backend} updates={updates} onRestartToUpdate={onRestartToUpdate} highlightId={highlightId} />}

            {page==='gateway' && <GatewaySection backend={backend} highlightId={highlightId} />}
            {page==='worktrees' && <WorktreeSettings backend={backend} settings={settings} onChange={onChange} />}
            {page==='shortcuts' && <ShortcutsSection highlightId={highlightId} />}
            {page==='computer' && <ComputerSection backend={backend} highlightId={highlightId} />}
            {page==='phones' && visible.has('phones') && <div className="settings-card" id="paired"><PhonesSettings backend={backend} /></div>}
            {page==='print-grants' && visible.has('print-grants') && <PrintGrantSettings backend={backend} highlight={highlightId === 'print-grants'} />}
          </>
        )}
      </div>}
    </main>
  </div>;
}

/** A row that opens a page of its own. */
function PageRow({ page, onOpen }: { page: SettingsPageId; onOpen: (page: SettingsPageId) => void }) {
  return <button type="button" className="settings-row settings-page-row" id={`open-${page}`} onClick={()=>onOpen(page)}>
    <span className="settings-label"><strong>{CATALOG_PAGES.find(p=>p.id===page)!.label}</strong></span>
    <Glyph name="chevRight" size={15} />
  </button>;
}

type SitePermissionRow = { origin: string; kind: string; allowed: boolean };

function permissionKindLabel(kind: string) {
  return kind === "camera" ? "Camera" : kind === "microphone" ? "Microphone" : kind;
}

/** Sites the docked browser remembers an answer for; removing one asks again next time. */
function SitePermissions() {
  const browser = window.apexDeck?.browser;
  const [rows, setRows] = useState<SitePermissionRow[]>([]);
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  const [error, setError] = useState("");
  const [removing, setRemoving] = useState<string | null>(null);
  const [removeError, setRemoveError] = useState("");
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!browser) return;
    let alive = true;
    setStatus("loading");
    setError("");
    browser.sitePermissions().then(
      (next) => { if (!alive) return; setRows(next); setStatus("ready"); },
      (err: unknown) => { if (!alive) return; setStatus("error"); setError(errorMessage(err)); },
    );
    return () => { alive = false; };
  }, [browser, attempt]);

  if (!browser) return null;
  if (status === "loading") return <div className="settings-card" role="status"><p className="settings-note">Checking site permissions…</p></div>;
  if (status === "error") return <div className="settings-card">
    <p className="settings-note" role="alert">Could not read site permissions. {error}</p>
    <Row label="Site permissions"><button type="button" onClick={() => setAttempt((n) => n + 1)}>Retry</button></Row>
  </div>;
  if (!rows.length) return null;

  const remove = (row: SitePermissionRow) => {
    const key = `${row.origin} ${row.kind}`;
    setRemoving(key);
    setRemoveError("");
    browser.forgetSitePermission(row.origin, row.kind).then(
      () => { setRows((all) => all.filter((other) => other !== row)); setRemoving(null); },
      (err: unknown) => { setRemoving(null); setRemoveError(`Could not remove ${permissionKindLabel(row.kind)} for ${row.origin}. ${errorMessage(err)}`); },
    );
  };

  return <div className="settings-card">
    {removeError && <p className="settings-note" role="alert">{removeError}</p>}
    {rows.map((row) => <Row key={`${row.origin} ${row.kind}`} id={`site-${row.origin}-${row.kind}`} label={row.origin} note={`${permissionKindLabel(row.kind)}: ${row.allowed ? "allowed" : "denied"}`}>
      <button
        type="button"
        aria-label={`Remove ${permissionKindLabel(row.kind)} permission for ${row.origin}`}
        disabled={removing === `${row.origin} ${row.kind}`}
        onClick={() => remove(row)}
      >{removing === `${row.origin} ${row.kind}` ? "Removing…" : "Remove"}</button>
    </Row>)}
  </div>;
}

function errorMessage(err: unknown) {
  if (err instanceof Error && err.message) return err.message;
  if (typeof err === "string" && err) return err;
  return "Try again.";
}

function General({ settings, onChange, backend: _backend }: { settings: AppSettings; onChange: (s: AppSettings)=>void; backend: Backend }) {
  const [autoOpen, setAutoOpen] = useState(artifactAutoOpen);
  return <>
    <div className="settings-card">
      <Row id="user-name" label="Name">
        <input aria-label="Name" maxLength={60} value={settings.userName} onChange={e=>onChange({ ...settings, userName: e.target.value })} />
      </Row>
      <Row id="user-nickname" label="Nickname">
        <input aria-label="Nickname" maxLength={60} value={settings.userNickname} onChange={e=>onChange({ ...settings, userNickname: e.target.value })} />
      </Row>
    </div>
    <div className="settings-card">
      <div className="settings-row" id="reply-suggestions" tabIndex={-1}>
        <ReplySuggestionsSetting backend={_backend} />
      </div>
      <div className="settings-row" id="telemetry-layer" tabIndex={-1}>
        <TelemetryLayerSetting backend={_backend} />
      </div>
      <Row id="run-buttons" label="Run buttons on code">
        <SettingsSwitch label="Run buttons on code" on={settings.codeRunButtons} onChange={on=>onChange({ ...settings, codeRunButtons: on })} />
      </Row>
      <Row id="reply-names" label="Name above replies">
        <select aria-label="Name above replies" value={settings.replyNames} onChange={e=>onChange({ ...settings, replyNames: readReplyNames(e.target.value) })}>
          {REPLY_NAME_CHOICES.map(choice=><option key={choice.value} value={choice.value}>{choice.value==='both' ? 'Agent name and model' : choice.label}</option>)}
        </select>
      </Row>
      <Row id="artifacts" label="Open new files beside the chat">
        <SettingsSwitch label="Open new files beside the chat" on={autoOpen} onChange={on=>{ setArtifactAutoOpen(on); setAutoOpen(on); }} />
      </Row>
      <Row id="thread-pulls" label="Pull requests under thread titles">
        <SettingsSwitch label="Pull requests under thread titles" on={settings.threadPulls} onChange={on=>onChange({ ...settings, threadPulls: on })} />
      </Row>
    </div>
  </>;
}

function MachinesSection({ backend, onHostsChanged, visible, onOpen }: Pick<Props, "backend" | "onHostsChanged"> & { visible: ReadonlySet<SettingsSectionId | SettingsPageId>; onOpen: (page: SettingsPageId) => void }) {
  return <>
    {backend.hosts && !backend.demo && <div id="connections"><HostsSettings backend={backend} hosts={backend.hosts} onHostsChanged={onHostsChanged} /></div>}
    <div className="settings-subhead"><h3>{LOCAL_HOST_NAME}</h3></div>
    <div className="settings-card">
      <PageRow page="computer" onOpen={onOpen} />
      {visible.has('phones') && <PageRow page="phones" onOpen={onOpen} />}
      {visible.has('print-grants') && <PageRow page="print-grants" onOpen={onOpen} />}
      <SavedWorkRow backend={backend} />
    </div>
    <SitePermissions />
  </>;
}

function ComputerSection({ backend, highlightId }: { backend: Backend; highlightId: string | null }) {
  return <>
    <div className={highlightId==='ucu-enable' || highlightId==='ucu-status' || highlightId==='ucu-app-prompts' ? 'search-highlight' : ''} id="ucu-enable"><ComputerUseSettings backend={backend} /></div>
  </>;
}

function GatewaySection({ backend, highlightId }: { backend: Backend; highlightId: string | null }) {
  return <div className={highlightId?.startsWith('gateway') ? 'search-highlight' : ''} id="gateway-endpoint"><ModelGatewaySettings backend={backend} /></div>;
}

const NO_PROVIDERS: string[] = [];
const NO_PROFILES: ParticipantConfig[] = [];

function ExtensionsSection({ backend, highlightId, skills, profiles, disabledProviders }: { backend: Backend; highlightId: string | null; skills?: SkillsTarget; profiles: ParticipantConfig[]; disabledProviders: readonly string[] }) {
  const host = skills?.machines.some(machine => machine.id === skills.host) ? skills.host : "local";
  const local = host === "local";
  const name = local ? LOCAL_HOST_REFERENCE : skills!.machines.find(machine => machine.id === host)!.name;
  const skillsBackend = local ? backend : skills!.backend;
  return <>
    <div className={highlightId==='extension-list' || highlightId==='extension-manage' ? 'search-highlight' : ''} id="extension-list"><ModsSettings backend={backend} /></div>
    <div className={highlightId==='extension-skills' ? 'search-highlight' : ''} id="extension-skills">
      <div className="dsk-machine">
        <h3>Deck skills</h3>
        {skills && skills.machines.length > 1 && <select aria-label="Machine for skills" value={host} onChange={event => skills.onHost(event.target.value)}>
          {skills.machines.map(machine => <option key={machine.id} value={machine.id}>{machine.name}</option>)}
        </select>}
      </div>
      {skillsBackend
        ? <DeckSkillsSettings key={host} backend={skillsBackend} profiles={local ? profiles : NO_PROFILES} disabledProviders={disabledProviders} machine={name} links={local} />
        : <p className="settings-note" role="status">{name} isn't connected.</p>}
    </div>
    <div className={highlightId==='extension-mcp' ? 'search-highlight' : ''} id="extension-mcp"><ExtensionsToolsSettings backend={backend} /></div>
  </>;
}

function SavedWorkRow({ backend }: { backend: Backend }) {
  const [folder, setFolder] = useState("");
  const [folderState, setFolderState] = useState<"loading" | "ready" | "error">("loading");
  const [folderError, setFolderError] = useState("");
  const [openError, setOpenError] = useState("");
  const [folderAttempt, setFolderAttempt] = useState(0);
  useEffect(()=>{
    let alive = true;
    setFolderState("loading");
    setFolderError("");
    backend.dataFolder().then(
      (path) => { if (!alive) return; setFolder(path); setFolderState("ready"); },
      (err: unknown) => { if (!alive) return; setFolder(""); setFolderState("error"); setFolderError(errorMessage(err)); },
    );
    return () => { alive = false; };
  }, [backend, folderAttempt]);
  return <>
      <Row id="storage" label="Saved work">
        {folderState === "loading" && <span className="mono small">Checking…</span>}
        {folderState === "error" && <button type="button" onClick={()=>setFolderAttempt((n)=>n+1)}>Retry</button>}
        {folderState === "ready" && <>
          <span className="mono small" style={{maxWidth:380,overflow:'hidden',textOverflow:'ellipsis'}}>{folder || "…"}</span>
          {!backend.demo && <button disabled={!folder} onClick={()=>{ setOpenError(""); backend.openTarget(folder,null,false).catch((err: unknown)=>setOpenError(`Could not open the folder. ${errorMessage(err)}`)); }}>{showInFileManagerLabel()}</button>}
        </>}
      </Row>
      {folderState === "error" && <p className="settings-note" role="alert">Could not find the saved work folder. {folderError}</p>}
      {openError && <p className="settings-note" role="alert">{openError}</p>}
  </>;
}

function AboutSection({ backend, updates, onRestartToUpdate, highlightId }: { backend: Backend; updates: UpdateStatus | null; onRestartToUpdate?: ()=>void; highlightId: string | null }) {
  const [remembered, setRemembered] = useState(()=>Object.values(rememberedModels()).filter((list)=>Array.isArray(list) && list.length>0).length);
  const [importing, setImporting] = useState(false);
  return <>
    <div className={`settings-card ${highlightId==='updates' ? 'search-highlight' : ''}`} id="updates">
      {updates ? <VersionRow updates={updates} onRestart={onRestartToUpdate} /> : <Row label="Apex Deck" note={typeof __APP_VERSION__!=='undefined' ? __APP_VERSION__ : undefined} />}
    </div>
    <div className="settings-card">
      <Row id="older-records" label="Older records">
        <button onClick={()=>setImporting(true)}>Review…</button>
      </Row>
      {importing && <LegacyImportPanel backend={backend} startOpen onClose={()=>setImporting(false)} />}
      <Row id="remembered" label="Remembered models" note={remembered===0 ? undefined : `${remembered} ${remembered===1 ? "provider" : "providers"}`}>
        <button disabled={remembered===0} onClick={()=>{ forgetModels(); setRemembered(0); }}>Clear</button>
      </Row>
    </div>
  </>;
}

function VersionRow({ updates, onRestart, compact }: { updates: UpdateStatus; onRestart?: ()=>void; compact?: boolean }) {
  const [now, setNow] = useState(()=>Date.now());
  useEffect(()=>{ const t=setInterval(()=>setNow(Date.now()),60000); return ()=>clearInterval(t); }, []);
  const working = ["checking","downloading","verifying","installing"].includes(updates.state);
  return <Row label={compact ? "Version" : "Apex Deck"} note={<span role="status">{updateNote(updates, now)}</span>}>
    {updates.state==="ready" && onRestart ? <button className="primary" onClick={onRestart}>Restart to update</button> : updates.state!=="disabled" && <button disabled={working} onClick={()=>void updateActions.check()}>{updates.state==="checking" ? "Checking…" : "Check now"}</button>}
  </Row>;
}

/** Keys that voice calls and pictures use, listed even before an agent names them. */
const SHARED_KEYS = ["OPENAI_API_KEY", "META_API_KEY", "XAI_API_KEY", "VENICE_API_KEY"];
const KEY_STATE_LABEL: Record<KeyState, string> = { saved: "Saved", environment: "From environment", missing: "Missing" };
function KeyPill({ state }: { state: KeyState }) {
  return <span className={state==="missing" ? "key-state missing" : "key-state found"}><span className="dot" aria-hidden="true"/>{KEY_STATE_LABEL[state]}</span>;
}

function KeyRow({ name, label = name, status, backend, onChanged, onRetry }: { name: string; label?: string; status: CredentialStatus; backend: Backend; onChanged: ()=>void; onRetry: ()=>void }) {
  const [editing,setEditing]=useState(false);
  const [draft,setDraft]=useState("");
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const fail=(e:unknown)=>setError(e instanceof Error ? e.message : String(e));
  const save=async()=>{
    const value=draft.trim(); if(!value||busy) return;
    setDraft(""); setBusy(true); setError("");
    try{ await backend.apiKeySave(name,value); setEditing(false); onChanged(); } catch(e){ fail(e); } finally{ setBusy(false); }
  };
  const remove=async()=>{
    setBusy(true); setError("");
    try{ await backend.apiKeyRemove(name); onChanged(); } catch(e){ fail(e); } finally{ setBusy(false); }
  };
  const state = status.phase === "ready" ? status.state : undefined;
  return <>
    <Row label={label} note={error || credentialNote(status, () => "") || undefined}>
      {!backend.demo && status.phase === "ready" && <KeyPill state={status.state} />}
      {!editing && canOfferAddKey(status) && <button className="ghost" disabled={busy} aria-label={`${state==="saved" || state==="environment" ? "Replace" : "Add"} ${name} key`} onClick={()=>{ setError(""); setEditing(true); }}>{state==="saved" || state==="environment" ? "Replace" : "Add key"}</button>}
      {!editing && status.phase === "error" && <button className="ghost" disabled={busy} onClick={onRetry}>Retry</button>}
      {state==="saved" && !editing && <button className="ghost" disabled={busy} aria-label={`Remove ${name} key`} onClick={remove}>Remove</button>}
    </Row>
    {editing && <Row label="New key">
      <input type="password" aria-label={`${name} value`} autoComplete="off" spellCheck={false} disabled={busy} value={draft} autoFocus onChange={e=>setDraft(e.target.value)} onKeyDown={e=>{ if(e.key==="Enter"){ e.preventDefault(); save(); } else if(e.key==="Escape"){ setDraft(""); setEditing(false); } }} />
      <button disabled={!draft.trim()||busy} onClick={save}>{busy ? "Saving…" : "Save"}</button>
      <button className="ghost" disabled={busy} onClick={()=>{ setDraft(""); setEditing(false); }}>Cancel</button>
    </Row>}
  </>;
}

const EXTRAS = [
  { key: "deepseek", label: "DeepSeek" },
  { key: "ollama", label: "Ollama" },
  { key: "api", label: "Other API" },
  { key: "command", label: "Custom command" },
  { key: "scripted", label: "Scripted" },
];
/** The ways that a machine with API providers lists by provider instead. */
const API_EXTRAS = ["deepseek", "ollama", "api"];

/** What the shared keys are for, on machines where they aren't an API provider's own. */
const SHARED_LABEL: Record<string, string> = { OPENAI_API_KEY: "OpenAI", META_API_KEY: "Meta", XAI_API_KEY: "xAI", VENICE_API_KEY: "Venice" };

function ProvidersSection({ settings, onChange, agents, profiles, backend, highlightId }: { settings: AppSettings; onChange: (s:AppSettings)=>void; agents: AgentInfo[]; profiles: ParticipantConfig[]; backend: Backend; highlightId: string | null }) {
  const disabled=settings.disabledProviders;
  const setDisabled=(next:string[])=>onChange({ ...settings, disabledProviders: next });
  const providers=useProviders(backend);
  const [editing,setEditing]=useState<ProviderConnection | "new" | null>(null);
  const logins=useProviderLogins(backend);
  const [signingIn,setSigningIn]=useState<{ on: Backend; tool: LoginTool; stores: ProviderLogin["store"][] } | null>(null);
  const signIn=(tool:LoginTool)=>{
    const login=loginSummary(logins.list, tool);
    if(!login) return null;
    // Signing in again switches the account, so it stays quiet beside one that works.
    return <>
      {login.state==="signed_in" && <span className="key-state found"><span className="dot" aria-hidden="true"/>Signed in</span>}
      <button type="button" className={login.state==="signed_in" ? "ghost sm" : "sm"} onClick={()=>setSigningIn({ on: backend, tool, stores: login.missing.length ? login.missing : login.stores })}>{login.state==="signed_in" ? "Switch account" : "Sign in"}</button>
    </>;
  };
  const shown=(key:string,label:string,note?:string,logo=key,extra?:React.ReactNode)=><div key={key} className="settings-row">
    <div className="provider-row-name"><ProviderLogo preset={logo} label="" /><div className="settings-label"><strong>{label}</strong>{note && <small>{note}</small>}</div></div>
    <span className="provider-row-state">{extra}<SettingsSwitch label={label} on={providerEnabled(key, disabled)} onChange={on=>setDisabled(on ? disabled.filter(id=>id!==key) : [...disabled, key])} /></span>
  </div>;
  // A provider's own key is changed on its row, so only the others are listed by name.
  const own=new Set((providers.list ?? []).flatMap(item=>item.keyName ? [item.keyName] : []));
  const names=useMemo(()=>[...new Set([...(providers.supported ? [] : keyNamesIn(profiles).map(k=>k.name)), ...SHARED_KEYS])].sort((a,b)=>a.localeCompare(b)),[profiles,providers.supported]);
  const [statuses,setStatuses]=useState<Record<string,CredentialStatus>>({});
  const refresh=useCallback(()=>{
    if(names.length===0){ setStatuses({}); return; }
    setStatuses(Object.fromEntries(names.map(n=>[n,CREDENTIAL_LOADING])));
    void statusesFromLookup(names, ()=>backend.apiKeyStatus(names)).then(setStatuses);
  },[backend,names]);
  useEffect(()=>{ refresh(); },[refresh]);
  const listed=names.filter(name=>!own.has(name));
  return <>
    <div className="settings-subhead"><h3>Subscriptions</h3></div>
    <div className={`settings-card ${highlightId==='provider-list' ? 'search-highlight' : ''}`} id="provider-list">
      {agents.map(agent=>shown(agent.key, agent.label, agent.found ? undefined : "Not installed", agent.key==="claude" ? "claude_code" : agent.key, signIn((agent.key==="claude" ? "claude_code" : agent.key) as LoginTool)))}
    </div>
    {providers.supported && <>
      <div className="settings-subhead settings-subhead-row"><h3>API providers</h3><button type="button" className="sm" disabled={!providers.list} onClick={()=>setEditing("new")}>+ Add provider</button></div>
      <div className={`settings-card ${highlightId==='api-providers' ? 'search-highlight' : ''}`} id="api-providers">
        {providers.list?.map(item=><button type="button" key={item.id} className="settings-row settings-page-row" onClick={()=>setEditing(item)}>
          <span className="provider-row-name"><ProviderLogo preset={providerLogoFor(item.baseUrl) ?? "api"} label="" /><span className="settings-label"><strong>{item.name}</strong></span></span>
          <span className="provider-row-state">
            {item.agents.length>0 && <span>{agentsLine(item.agents.length)}</span>}
            {item.key && <KeyPill state={item.key} />}
          </span>
          <Glyph name="chevRight" size={15} />
        </button>)}
        {providers.list?.length===0 && <Row label="No API providers yet" />}
        {!providers.list && !providers.error && <Row label="Loading…" />}
        {providers.error && <Row label="Could not read the providers" note={<span role="alert">{providers.error}</span>}><button onClick={providers.reload}>Retry</button></Row>}
      </div>
    </>}
    {listed.length>0 && <>
      <div className="settings-subhead"><h3>{providers.supported ? "Keys for calls and pictures" : "API keys"}</h3></div>
      <div className={`settings-card ${highlightId==='api-key' ? 'search-highlight' : ''}`} id="api-key">
        {listed.map(name=><KeyRow key={name} name={name} label={providers.supported ? SHARED_LABEL[name] : undefined} status={statuses[name] ?? CREDENTIAL_LOADING} backend={backend} onChanged={refresh} onRetry={refresh} />)}
      </div>
    </>}
    {!backend.demo && typeof backend.financeSnapshot === "function" && <PlaidSettingsCard backend={backend} highlight={highlightId==='plaid-keys'} />}
    <div className="settings-subhead"><h3>Other ways to run an agent</h3></div>
    <div className="settings-card" id="provider-others">
      {(providers.supported ? EXTRAS.filter(extra=>!API_EXTRAS.includes(extra.key)) : EXTRAS).map(extra=>shown(extra.key, extra.label))}
    </div>
    {signingIn && <SignInDialog backend={signingIn.on} tool={signingIn.tool} stores={signingIn.stores} onDone={logins.reload} onClose={()=>setSigningIn(null)} />}
    {editing && <ProviderDialog backend={backend} provider={editing==="new" ? undefined : editing} onClose={()=>{ setEditing(null); providers.reload(); refresh(); }} />}
  </>;
}

export function PlaidSettingsCard({ backend, highlight }: { backend: Backend; highlight: boolean }) {
  const [snap, setSnap] = useState<import("./types").FinanceSnapshot | null>(null);
  const [editing, setEditing] = useState(false);
  const [clientId, setClientId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loadError, setLoadError] = useState("");
  useEffect(() => {
    let cancelled = false;
    let off: (() => void) | undefined;
    const reload = () => {
      backend.financeSnapshot?.().then(
        (next) => {
          if (!cancelled) { setSnap(next); setLoadError(""); }
        },
        (e) => {
          if (!cancelled) setLoadError(e instanceof Error ? e.message : String(e));
        },
      );
    };
    reload();
    backend.onFinanceChanged?.(reload).then(
      (u) => {
        if (cancelled) u();
        else off = u;
      },
      () => {},
    );
    return () => {
      cancelled = true;
      off?.();
    };
  }, [backend]);
  const save = async () => {
    if (!backend.financeKeysSave || !clientId.trim() || !secret.trim() || busy) return;
    setBusy(true); setError("");
    try {
      const next = await withFinanceTimeout(backend.financeKeysSave(clientId.trim(), secret.trim()), "this Mac");
      setSnap(next); setClientId(""); setSecret(""); setEditing(false);
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  const remove = async () => {
    if (!backend.financeKeysRemove || busy) return;
    setBusy(true); setError("");
    try { const next = await withFinanceTimeout(backend.financeKeysRemove(), "this Mac"); setSnap(next); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  const openInApp = typeof window !== "undefined" ? window.apexDeck?.shell.openBankSignIn : undefined;
  const inApp = !!openInApp && typeof backend.financeLinkComplete === "function";
  const openLink = async () => {
    if (!backend.financeLinkBegin || busy) return;
    setBusy(true); setError("");
    try {
      if (inApp && openInApp && backend.financeLinkComplete) {
        const session = await withFinanceTimeout(backend.financeLinkBegin(false, { inAppReturn: true }), "this Mac");
        if (session.hostedLinkUrl && session.linkToken) {
          const { outcome } = await openInApp(session.hostedLinkUrl);
          if (outcome === "busy") return; // the open sign-in window was brought forward
          // Plaid also returns here when the person exits Link, and a closed window may
          // have finished just before: the daemon's answer decides, never the window.
          try {
            const reply = await withFinanceTimeout(backend.financeLinkComplete(session.linkToken), "this Mac");
            setSnap(reply.snapshot);
          } catch (e) {
            if (outcome === "completed") throw e;
          }
          return;
        }
      }
      // No in-app window (older shell) or no Hosted Link URL: today's browser hand-off.
      await withFinanceTimeout(backend.financeLinkBegin(true), "this Mac");
    }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  const statusNote = error || loadError || (snap?.configured
    ? `Client ID ${snap.clientIdHint ?? "saved"} · ${snap.items.length} ${snap.items.length === 1 ? "bank" : "banks"} linked · ${snap.lifetimeSlotsUsed} of ${snap.trialSlotLimit} Trial slots used in Deck.`
    : undefined);
  return <>
    <div className="settings-subhead"><h3>Finance (Plaid)</h3></div>
    <div className={`settings-card ${highlight ? 'search-highlight' : ''}`} id="plaid-keys">
      <Row label="Plaid Trial keys" note={statusNote}>
        {snap && <span className={snap.configured ? "key-state found" : "key-state missing"}><span className="dot" aria-hidden="true"/>{snap.configured ? (snap.keySource === "environment" ? "From environment" : "Saved") : "Missing"}</span>}
        {snap?.configured && !editing && <button className="ghost" disabled={busy} onClick={openLink}>{inApp ? "Link a bank" : "Link bank in browser"}</button>}
        {!editing && <button className="ghost" disabled={busy} onClick={()=>{ setError(""); setEditing(true); }}>{snap?.configured ? "Replace" : "Add keys"}</button>}
        {snap?.configured && snap.keySource === "saved" && snap.items.length === 0 && !editing && <button className="ghost" disabled={busy} onClick={remove}>Remove</button>}
      </Row>
      {editing && <Row label="Client ID & Production secret">
        <input type="text" aria-label="Plaid Client ID" placeholder="Client ID" autoComplete="off" spellCheck={false} disabled={busy} value={clientId} onChange={e=>setClientId(e.target.value)} />
        <input type="password" aria-label="Plaid Production secret" placeholder="Production / Trial secret" autoComplete="off" spellCheck={false} disabled={busy} value={secret} onChange={e=>setSecret(e.target.value)} onKeyDown={e=>{ if(e.key==="Enter"){ e.preventDefault(); void save(); } else if(e.key==="Escape"){ setEditing(false); } }} />
        <button disabled={!clientId.trim() || !secret.trim() || busy} onClick={save}>{busy ? "Checking…" : "Test & save"}</button>
        <button className="ghost" disabled={busy} onClick={()=>{ setClientId(""); setSecret(""); setEditing(false); }}>Cancel</button>
      </Row>}
    </div>
  </>;
}

function AgentsSection({ settings, profiles, onChange, backend, highlightId }: { settings: AppSettings; profiles: ParticipantConfig[]; onChange: (s:AppSettings)=>void; backend: Backend; highlightId: string | null }) {
  const thread=settings.newThread;
  // Keep the saved default and the per-thread copy in step. New threads take
  // the copy; threads already open keep what they were made with.
  const setStatusEmojis=(enabled:boolean)=>onChange({ ...settings, statusEmojis: enabled, newThread: { ...thread, status_emojis: enabled } });
  return <>
    <div className="settings-subhead"><h3>New agents</h3></div>
    <div className="settings-card">
    <Row id="access" label="Access" highlight={highlightId==='access'}>
      <select aria-label="Access for new agents" value={settings.newBotAccess} onChange={e=>onChange({ ...settings, newBotAccess: e.target.value as Access })}>
        <option value="read">Read only</option>
        <option value="ask">Ask first</option>
        <option value="edits">Can edit files</option>
        <option value="full">Full access</option>
      </select>
    </Row>
    {isWindows && (settings.newBotAccess==='full' || profiles.some(agent=>agent.access==='full')) && <p className="settings-note" role="note">⚠ On Windows, an agent with Full access could approve its own commands. Use it only with agents you trust.</p>}
    <Row id="agent-copies" label="Copies of one agent">
      <AgentCopiesControl backend={backend} />
    </Row>
    </div>
    <div className="settings-subhead"><h3>New threads</h3></div>
    <div className="settings-card">
    <Row id="answers" label="Who answers" highlight={highlightId==='answers'}>
      <select aria-label="Who answers" value={thread.policy} onChange={e=>onChange({ ...settings, newThread: { ...thread, policy: e.target.value as TurnPolicy } })}>
        <option value="mention">Whoever I addressed last</option>
        <option value="everyone">Everyone at once</option>
        <option value="round_robin">Everyone in turn</option>
      </select>
    </Row>
    <Row id="rounds" label="Agent-to-agent rounds" highlight={highlightId==='rounds'}>
      <span className="stepper">
        <button type="button" aria-label="Less rounds" disabled={thread.max_bot_hops!==null && thread.max_bot_hops<=0} onClick={()=>onChange({ ...settings, newThread: { ...thread, max_bot_hops: thread.max_bot_hops===null ? MAX_ROUNDS : thread.max_bot_hops-1 } })}>−</button>
        <output aria-label="rounds">{thread.max_bot_hops ?? "∞"}</output>
        <button type="button" aria-label="More rounds" disabled={thread.max_bot_hops===null} onClick={()=>onChange({ ...settings, newThread: { ...thread, max_bot_hops: thread.max_bot_hops!==null && thread.max_bot_hops>=MAX_ROUNDS ? null : (thread.max_bot_hops ?? 0)+1 } })}>+</button>
      </span>
    </Row>
    <Row id="steer" label="Ask before interrupting" highlight={highlightId==='steer'}>
      <SettingsSwitch label="Ask before interrupting" on={settings.confirmSteer} onChange={on=>onChange({ ...settings, confirmSteer: on })} />
    </Row>
    <Row id="status-emojis" label="Status emoji" highlight={highlightId==='status-emojis'}>
      <SettingsSwitch label="Status emoji" on={settings.statusEmojis} onChange={setStatusEmojis} />
    </Row>
  </div>
    <div className="settings-subhead"><h3>Work</h3></div>
    <div className="settings-card">
      <div className="settings-row" id="auto-compact" tabIndex={-1}>
        <AutoCompactSetting backend={backend} />
      </div>
      <Row id="apex-code-mode" label="Apex Code Mode">
        <CodeModeControl backend={backend} />
      </Row>
      {(!backend.supports || backend.supports("git_settings_v1")) && <div className="settings-row" id="agents-open-pull-requests" tabIndex={-1}>
        <AgentsOpenPullRequestsSetting backend={backend} />
      </div>}
    </div>
  </>;
}

function TerminalSection({ settings, onChange, highlightId }: { settings: AppSettings; onChange: (s:AppSettings)=>void; highlightId: string | null }) {
  const terminal=settings.terminal;
  const set=(next: Partial<AppSettings["terminal"]>)=>onChange({ ...settings, terminal: { ...terminal, ...next } });
  return <>
    <div className="settings-card">
      <Row id="terminal-font" label="Terminal text size" highlight={highlightId==='terminal-font'}>
        <Stepper label="font size" unit="px" value={terminal.fontSize} min={FONT_SIZES.min} max={FONT_SIZES.max} onChange={n=>set({ fontSize: n })} />
      </Row>
      <Row id="scrollback" label="Terminal scrollback" highlight={highlightId==='scrollback'}>
        <select aria-label="Scrollback" value={terminal.scrollback} onChange={e=>set({ scrollback: Number(e.target.value) })}>
          {SCROLLBACK_CHOICES.map(n=><option key={n} value={n}>{n.toLocaleString("en-US")} lines</option>)}
        </select>
      </Row>
    </div>
  </>;
}

function CallsSection({ settings, onChange, backend, highlightId, onKeys }: { settings: AppSettings; onChange: (s:AppSettings)=>void; backend: Backend; highlightId: string | null; onKeys: ()=>void }) {
  const voice=readVoiceSettings(settings.voice);
  const [keyState,setKeyState]=useState<KeyState|null>(null);
  const [metaKeyState,setMetaKeyState]=useState<KeyState|null>(null);
  useEffect(()=>{
    backend.apiKeyStatus(["OPENAI_API_KEY", "META_API_KEY"]).then(([openai, meta])=>{ setKeyState(openai); setMetaKeyState(meta); }, ()=>{ setKeyState(null); setMetaKeyState(null); });
  },[backend]);
  const canRealtime=keyState==="saved" || keyState==="environment";
  const canMeta=metaKeyState==="saved" || metaKeyState==="environment";
  const setEngine=(engine:"local"|"realtime"|"live"|"meta")=>onChange({ ...settings, voice: { ...voice, engine } });
  const setRealtimeVoice=(v:string)=>onChange({ ...settings, voice: { ...voice, realtimeVoice: v } });
  const setLiveVoice=(v:string)=>onChange({ ...settings, voice: { ...voice, liveVoice: v } });
  return <div className="settings-card">
    <Row id="engine" label="Call engine" highlight={highlightId==='engine'}>
      <span className="voice-seg" role="group" aria-label="Call engine">
        <button type="button" aria-pressed={voice.engine==="local"} onClick={()=>setEngine("local")}>Local</button>
        <button type="button" aria-pressed={voice.engine==="realtime"} disabled={!canRealtime} title={!canRealtime ? "Add an OpenAI Platform API key first" : undefined} onClick={()=>setEngine("realtime")}>GPT-Live</button>
        <button type="button" aria-pressed={voice.engine==="live"} disabled={!canRealtime} title={!canRealtime ? LIVE_SUBSCRIPTION_NOTICE : "GPT-Live-1.2 via OpenAI Platform API key (ChatGPT/Codex subscriptions rejected)"} onClick={()=>setEngine("live")}>GPT-Live-1.2</button>
        <button type="button" aria-pressed={voice.engine==="meta"} disabled={!canMeta} title={!canMeta ? "Add a Meta API key first" : undefined} onClick={()=>setEngine("meta")}>Meta Voice</button>
      </span>
    </Row>
    {voice.engine==="live" && <Row id="live-1-2-voice" label="GPT-Live-1.2 voice" highlight={highlightId==='live-1-2-voice'}>
      <select aria-label="GPT-Live-1.2 voice" value={voice.liveVoice ?? DEFAULT_REALTIME_VOICE} onChange={e=>setLiveVoice(e.target.value)}>
        {REALTIME_VOICES.map(v=><option key={v} value={v}>{realtimeVoiceLabel(v)}</option>)}
      </select>
    </Row>}
    {voice.engine==="live" && <Row label="GPT-Live-1.2 model">
      <select aria-label="GPT-Live-1.2 model" value={voice.liveModel ?? DEFAULT_LIVE_MODEL} onChange={e=>onChange({ ...settings, voice: { ...voice, liveModel: e.target.value } })}>
        {LIVE_MODELS.map(m=><option key={m.id} value={m.id}>{m.label}</option>)}
      </select>
    </Row>}
    {voice.engine==="realtime" && <Row id="live-voice" label="GPT-Live voice" highlight={highlightId==='live-voice'}>
      <select aria-label="GPT-Live voice" value={voice.realtimeVoice ?? DEFAULT_REALTIME_VOICE} onChange={e=>setRealtimeVoice(e.target.value)}>
        {REALTIME_VOICES.map(v=><option key={v} value={v}>{realtimeVoiceLabel(v)}</option>)}
      </select>
    </Row>}
    {voice.engine==="realtime" && <Row label="GPT-Live model">
      <select aria-label="GPT-Live model" value={voice.realtimeModel ?? DEFAULT_REALTIME_MODEL} onChange={e=>onChange({ ...settings, voice: { ...voice, realtimeModel: e.target.value } })}>
        {REALTIME_MODELS.map(m=><option key={m.id} value={m.id}>{m.label}</option>)}
      </select>
    </Row>}
    {voice.engine==="meta" && <Row label="Meta model">
      <select aria-label="Meta model" value={voice.metaModel ?? DEFAULT_META_MODEL} onChange={e=>onChange({ ...settings, voice: { ...voice, metaModel: e.target.value } })}>
        {META_MODELS.map(m=><option key={m.id} value={m.id}>{m.label}</option>)}
      </select>
    </Row>}
    <button type="button" className="settings-row settings-page-row" onClick={onKeys}>
      <span className="settings-label"><strong>API keys</strong></span>
      {keyState && metaKeyState && <KeyPill state={canRealtime || canMeta ? "saved" : "missing"} />}
      <Glyph name="chevRight" size={15} />
    </button>
    <Row id="voice" label="Default local voice" highlight={highlightId==='voice'}>
      <span className="voice-pick">
        <select aria-label="Voice for calls" value={defaultVoiceOf(voice)} onChange={e=>onChange({ ...settings, voice: { ...voice, defaultVoice: e.target.value } })}>
          {[...new Set([defaultVoiceOf(voice), ...CALL_VOICES])].map(v=><option key={v} value={v}>{voiceLabel(v)}</option>)}
        </select>
        <VoiceSampleButton voice={defaultVoiceOf(voice)} />
      </span>
    </Row>
    <Row id="pause" label="Pause before reply" highlight={highlightId==='pause'}>
      <input type="range" aria-label="Pause before reply" aria-valuetext={`${voice.silenceMs} milliseconds`} min={300} max={2000} step={50} value={voice.silenceMs} onChange={e=>onChange({ ...settings, voice: { ...voice, silenceMs: e.target.valueAsNumber } })} />
      <span>{voice.silenceMs} ms</span>
    </Row>
    <Row id="call-controls" label="Call controls" highlight={highlightId==='call-controls'}>
      <span className="voice-seg" role="group" aria-label="Call controls">
        {CALL_LOOKS.map(l=><button type="button" key={l.id} aria-pressed={l.id===voice.look} onClick={()=>onChange({ ...settings, voice: { ...voice, look: l.id as any } })}>{l.label}</button>)}
      </span>
    </Row>
  </div>;
}

function ShortcutsSection({ highlightId }: { highlightId: string | null }) {
  const mac=/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const all=shortcutList(mac);
  const groups=[
    { title: 'Navigation', items: all.filter(s=>['Agents','Code','Threads','Open Assistant','Settings','Dashboard'].some(k=>s.label.includes(k))) },
    { title: 'Threads', items: all.filter(s=>['New thread','Next thing','Rename thread','Pin','Mark','Archive','Change thread project'].some(k=>s.label.includes(k))) },
    { title: 'Panes & composer', items: all.filter(s=>['pane','Maximize','Full-screen','terminal tool','Steer','New terminal'].some(k=>s.label.toLowerCase().includes(k.toLowerCase()))) },
  ];
  return <>
    {groups.map((g,i)=><div key={g.title}>
      <div className="section-title">{g.title}</div>
      <div className={`settings-card ${highlightId==='shortcut-list' && i===0 ? 'search-highlight' : ''}`} id={i===0 ? 'shortcut-list' : undefined}>
        {(g.items.length?g.items:all.slice(i*3,(i+1)*3)).map(s=><div key={s.label} className="settings-row compact"><span>{s.label}</span><kbd>{s.keys}</kbd></div>)}
      </div>
    </div>)}
  </>;
}
