import { SettingsSwitch } from "./SettingsSwitch";
import { nextSettingsSaveSequence } from "./settingsSaveSequence";
import { useCallback, useEffect, useRef, useState } from 'react';
import type { Backend } from './backend';

type CursorOverlayPrefs = {
  preset: 'default' | 'simple' | 'ring-only' | 'custom' | string;
  size: number;
  fill?: string | null;
  rim?: string | null;
  accent?: string | null;
  ripple: boolean;
  highlight: boolean;
  labelsEnabled: boolean;
  motion: {
    travelMinMs: number;
    travelMaxMs: number;
    dwellMs: number;
    bow: number;
    overshoot: number;
    tremor: number;
  };
  customImage?: { path: string; hotspotX: number; hotspotY: number } | null;
};

type ComputerStatus = {
  available: boolean;
  enabled: boolean;
  accessibilityTrusted?: boolean;
  listenEventAccess?: boolean;
  screenCaptureAccess?: boolean;
  /** Host OS. Older hosts omit it; that means macOS. */
  platform?: 'windows' | 'macos' | string;
  /** This Mac's App permissions choice: Full-access agents skip app prompts. */
  skipAppPrompts?: boolean;
  appPromptsWarning?: string | null;
  cursorOverlayLabelsEnabled?: boolean;
  /** Keep working while I'm away. Switched only from the helper's menu bar menu. */
  awayMode?: { enabled: boolean; holding: boolean; shielded: boolean; shieldDelaySeconds: number };
  cursorOverlay?: CursorOverlayPrefs;
  cursorOverlayFromHelper?: any;
  reason?: string;
};

const DEFAULT_PREFS: CursorOverlayPrefs = {
  preset: 'default',
  size: 1.0,
  fill: null,
  rim: '#111318',
  accent: '#4299FF',
  ripple: true,
  highlight: true,
  labelsEnabled: false,
  motion: { travelMinMs: 90, travelMaxMs: 320, dwellMs: 0, bow: 1.0, overshoot: 0.035, tremor: 1.1 },
  customImage: null,
};

function isHex(s: string) {
  const h = s.startsWith('#') ? s.slice(1) : s;
  return (h.length === 3 || h.length === 6) && /^[0-9a-fA-F]+$/.test(h);
}

function toHexColor(input: string | null | undefined, fallback: string) {
  if (!input) return fallback;
  return isHex(input) ? (input.startsWith('#') ? input : `#${input}`) : fallback;
}

export function ComputerUseSettings({ backend }: { backend: Backend }) {
  const [status, setStatus] = useState<ComputerStatus | null>(null);
  const [prefs, setPrefs] = useState<CursorOverlayPrefs>(DEFAULT_PREFS);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [confirmSkip, setConfirmSkip] = useState(false);
  // Kept apart from `error`: a later look at the host must not hide that Ask was not saved.
  const [promptsError, setPromptsError] = useState('');
  const fileRef = useRef<HTMLInputElement>(null);

  const refresh = useCallback(async () => {
    try {
      const s = await backend.call<ComputerStatus>('computer_status');
      setStatus(s);
      // Prefer authoritative host cursorOverlay; offline prefs survive reconnect
      const p = s.cursorOverlay ?? (s.cursorOverlayFromHelper as CursorOverlayPrefs) ?? DEFAULT_PREFS;
      // normalize
      const merged: CursorOverlayPrefs = {
        ...DEFAULT_PREFS,
        ...p,
        motion: { ...DEFAULT_PREFS.motion, ...(p.motion ?? {}) },
        preset: (p.preset as any) ?? 'default',
        fill: p.fill ?? null,
        rim: p.rim ?? DEFAULT_PREFS.rim,
        accent: p.accent ?? DEFAULT_PREFS.accent,
        customImage: p.customImage ?? null,
        labelsEnabled: s.cursorOverlayLabelsEnabled ?? p.labelsEnabled ?? false,
      };
      setPrefs(merged);
      setError('');
      return s;
    } catch {
      setError('Unified Computer Use is unavailable on this host. Update the desktop app and try again.');
    }
  }, [backend]);

  useEffect(() => {
    if (backend.demo) {
      setStatus({ available: false, enabled: false, reason: 'Available in the macOS desktop app.' });
      return;
    }
    void refresh();
    const focus = () => { void refresh(); };
    window.addEventListener('focus', focus);
    return () => window.removeEventListener('focus', focus);
  }, [backend.demo, refresh]);

  const act = async (...request: import("./daemon/requests").HostCommandArgs<Extract<import("./generated/protocol").CommandName, `computer_${string}`>>) => {
    const seq = nextSettingsSaveSequence();
    try { window.dispatchEvent(new CustomEvent('settings-save-pending', { detail: { seq, source: 'cursor' } })); } catch {}
    setBusy(true); setError('');
    try {
      const s = await backend.call<ComputerStatus>(...request);
      setStatus(s);
      const p = s.cursorOverlay ?? (s.cursorOverlayFromHelper as CursorOverlayPrefs) ?? DEFAULT_PREFS;
      setPrefs({
        ...DEFAULT_PREFS,
        ...p,
        motion: { ...DEFAULT_PREFS.motion, ...(p.motion ?? {}) },
        preset: (p.preset as any) ?? prefs.preset,
        labelsEnabled: (s.cursorOverlayLabelsEnabled ?? p.labelsEnabled) as any ?? prefs.labelsEnabled,
      });
      try { window.dispatchEvent(new CustomEvent('settings-saved', { detail: { seq, source: 'cursor' } })); } catch {}
    } catch (e: any) {
      try { window.dispatchEvent(new CustomEvent('settings-save-error', { detail: { seq, source: 'cursor', error: e?.message } })); } catch {}
      // Off takes effect on the Mac even when it could not be saved, so show
      // what the host says now, then the error (a refresh clears the old one).
      await refresh();
      setError(e?.message || `The request could not finish. Open Unified Computer Use from the ${status?.platform === 'windows' ? 'system tray' : 'menu bar'} and check its status.`);
    } finally { setBusy(false); }
  };

  // The choice shown is always the host's. A failed change is followed by a
  // fresh status: Ask takes effect on the Mac even when it could not be saved.
  const setAppPrompts = async (skip: boolean) => {
    setConfirmSkip(false);
    const seq = nextSettingsSaveSequence();
    try { window.dispatchEvent(new CustomEvent('settings-save-pending', { detail: { seq, source: 'computer' } })); } catch {}
    setBusy(true); setPromptsError('');
    try {
      setStatus(await backend.call<ComputerStatus>('computer_set_app_prompts', { skip }));
      try { window.dispatchEvent(new CustomEvent('settings-saved', { detail: { seq, source: 'computer' } })); } catch {}
    } catch (e: any) {
      try { window.dispatchEvent(new CustomEvent('settings-save-error', { detail: { seq, source: 'computer', error: e?.message } })); } catch {}
      const current = await refresh();
      if (!current?.appPromptsWarning) setPromptsError(e?.message || 'App permissions could not be changed.');
    } finally { setBusy(false); }
  };

  const commitPrefs = async (next: CursorOverlayPrefs) => {
    const seq = nextSettingsSaveSequence();
    try { window.dispatchEvent(new CustomEvent('settings-save-pending', { detail: { seq, source: 'cursor' } })); } catch {}
    const prev = prefs;
    setPrefs(next);
    setBusy(true); setError('');
    try {
      const s = await backend.call<ComputerStatus>('computer_set_cursor_overlay', { prefs: next as any });
      setStatus(s);
      // Prefer authoritative host cursorOverlay; offline prefs survive reconnect
      const hp = s.cursorOverlay ?? (s.cursorOverlayFromHelper as CursorOverlayPrefs);
      if (hp) {
        setPrefs({
          ...DEFAULT_PREFS,
          ...hp,
          motion: { ...DEFAULT_PREFS.motion, ...(hp.motion ?? {}) },
          preset: (hp.preset as any) ?? next.preset,
          labelsEnabled: (s.cursorOverlayLabelsEnabled ?? hp.labelsEnabled) as any ?? next.labelsEnabled,
          customImage: (hp as any).customImage ?? next.customImage ?? null,
        });
      }
      try { window.dispatchEvent(new CustomEvent('settings-saved', { detail: { seq, source: 'cursor' } })); } catch {}
    } catch (e: any) {
      try { window.dispatchEvent(new CustomEvent('settings-save-error', { detail: { seq, source: 'cursor', error: e?.message } })); } catch {}
      setError(e?.message || 'Could not save cursor settings. Helper acknowledgement failed; host prefs kept but helper may be offline.');
      // rollback optimistic to previous validated state if save failed
      setPrefs(prev);
      // refresh status to get ground truth
      try { const s = await backend.call<ComputerStatus>('computer_status'); setStatus(s); } catch {}
    } finally { setBusy(false); }
  };

  const setActionLabels = async (enabled: boolean) => {
    setPrefs({ ...prefs, labelsEnabled: enabled });
    await act('computer_set_action_labels', { enabled });
  };

  const handlePreset = (preset: CursorOverlayPrefs['preset']) => {
    let next = { ...prefs, preset };
    if (preset === 'simple') next = { ...next, ripple: false, highlight: false };
    else if (preset === 'ring-only') next = { ...next, ripple: true, highlight: true, size: Math.max(next.size, 0.8) };
    else if (preset === 'default') next = { ...next, ripple: true, highlight: true };
    void commitPrefs(next);
  };

  const handleImage = async (file: File) => {
    if (!file.type.includes('png')) { setError('Custom cursor must be PNG.'); return; }
    if (file.size > 2 * 1024 * 1024) { setError('PNG must be ≤2 MiB (upstream limit).'); return; }
    // client-side dimension check
    const checkDim = await new Promise<{ w: number; h: number } | null>((resolve) => {
      const url = URL.createObjectURL(file);
      const img = new Image();
      img.onload = () => { resolve({ w: img.naturalWidth, h: img.naturalHeight }); URL.revokeObjectURL(url); };
      img.onerror = () => { resolve(null); URL.revokeObjectURL(url); };
      img.src = url;
    });
    if (!checkDim) { setError('Could not read PNG dimensions.'); return; }
    if (checkDim.w > 1024 || checkDim.h > 1024) { setError(`PNG must be ≤1024 per side (upstream limit). Got ${checkDim.w}×${checkDim.h}.`); return; }
    if (checkDim.w === 0 || checkDim.h === 0) { setError('PNG has zero size.'); return; }

    const base64 = await new Promise<string>((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve((r.result as string).split(',')[1] ?? '');
      r.onerror = () => reject(new Error('read failed'));
      r.readAsDataURL(file);
    });
    const seq = nextSettingsSaveSequence();
    try { window.dispatchEvent(new CustomEvent('settings-save-pending', { detail: { seq, source: 'cursor' } })); } catch {}
    setBusy(true); setError('');
    try {
      // Send only canonical key imageBase64 to prevent serde duplicate-field rejection
      const s = await backend.call<ComputerStatus>('computer_set_cursor_image', { imageBase64: base64 });
      setStatus(s);
      const hp = s.cursorOverlay ?? (s.cursorOverlayFromHelper as CursorOverlayPrefs);
      if (hp) {
        setPrefs({
          ...DEFAULT_PREFS,
          ...hp,
          motion: { ...DEFAULT_PREFS.motion, ...(hp.motion ?? {}) },
          preset: (hp.preset as any) ?? 'custom',
          labelsEnabled: (s.cursorOverlayLabelsEnabled ?? hp.labelsEnabled) as any ?? prefs.labelsEnabled,
        });
      } else {
        setPrefs(prev => ({ ...prev, preset: 'custom' }));
      }
      try { window.dispatchEvent(new CustomEvent('settings-saved', { detail: { seq, source: 'cursor' } })); } catch {}
    } catch (e: any) {
      try { window.dispatchEvent(new CustomEvent('settings-save-error', { detail: { seq, source: 'cursor', error: e?.message } })); } catch {}
      setError(e?.message || 'Could not save custom cursor. Falls back to built-in.');
    } finally { setBusy(false); }
  };

  // Windows hosts still hide the Mac privacy rows, cursor indicator and away mode.
  const windows = status?.platform === 'windows';
  const skip = status?.skipAppPrompts === true;
  const promptsLocked = busy || backend.demo || !status?.available || !status.enabled;
  // The host's own reason covers both "no helper on this host" and "the helper isn't answering".
  const unavailable = backend.demo ? 'Available in the macOS desktop app.' : !status ? 'Checking this host…' : status.reason || (status.available ? '' : 'The bundled helper is unavailable on this host.');
  // A confirmation never outlives the choice being locked, so it can't
  // reappear by itself when Unified Computer Use is switched on again.
  useEffect(() => { if (promptsLocked || skip) setConfirmSkip(false); }, [promptsLocked, skip]);

  const permission = (value: boolean | undefined) => value === true ? 'Allowed' : value === false ? 'Not allowed' : 'Open the helper to check';

  const previewStyle: React.CSSProperties = {
    width: 18 + prefs.size * 8,
    height: 18 + prefs.size * 8,
    background: prefs.fill || prefs.accent || '#4299FF',
    border: `2px solid ${prefs.rim || '#111318'}`,
    borderRadius: prefs.preset === 'simple' ? 0 : 2,
    boxShadow: prefs.ripple ? `0 0 0 3px ${prefs.accent || '#4299FF'}33` : 'none',
    display: 'inline-block',
  };

  return <>
    <div className="settings-card">
      <div className="settings-row">
        <div className="settings-label"><strong>Enable Unified Computer Use</strong>
          {unavailable && <small role="status">{unavailable}</small>}</div>
        <SettingsSwitch label="Enable Unified Computer Use" on={status?.enabled ?? false} disabled={busy || backend.demo || !status?.available} onChange={on => { void act('computer_set_enabled', { enabled: on }); }} />
      </div>
      <div className="settings-row stacked" id="ucu-app-prompts">
        <div className="settings-row-top">
          <div className="settings-label"><strong>App permissions</strong>{!status?.enabled && status?.available && <small role="status">Unified Computer Use is off</small>}</div>
          <div className="inline-options" role="group" aria-label="App permissions">
            <button type="button" aria-pressed={!skip} disabled={promptsLocked} onClick={() => { if (skip) void setAppPrompts(false); else setConfirmSkip(false); }}>Ask for each app</button>
            <button type="button" aria-pressed={skip} disabled={promptsLocked} onClick={() => { if (!skip) setConfirmSkip(true); }}>Skip prompts for Full-access agents</button>
          </div>
        </div>
        {confirmSkip && !skip && !promptsLocked && <div className="settings-confirm" role="group" aria-label="Confirm skipping app prompts">
          <strong>Skip app prompts for all Full-access agents on this {windows ? 'PC' : 'Mac'}?</strong>
          <p>Any agent with Full access can open and control {windows ? 'Windows' : 'Mac'} apps without asking first, including typing, shortcuts and clicks. Password fields it recognizes stay off limits, but {windows ? 'sign-in windows and security apps don’t' : 'System Settings, Keychain, Passwords and sign-in windows don’t'}. Stopping an agent&rsquo;s output stops its computer use. App content goes to that agent&rsquo;s model provider.</p>
          <div className="settings-confirm-actions">
            <button type="button" onClick={() => setConfirmSkip(false)}>Cancel</button>
            <button type="button" className="danger" onClick={() => { void setAppPrompts(true); }}>Skip prompts</button>
          </div>
        </div>}
        {(status?.appPromptsWarning || promptsError) && <p role="alert" className="danger-text">{status?.appPromptsWarning || promptsError}</p>}
      </div>
      {!windows && <div className="settings-row" id="ucu-status" tabIndex={-1}>
        <div className="settings-label"><strong>Mac permissions</strong><small>Accessibility: {permission(status?.accessibilityTrusted)}<br />Input Monitoring: {permission(status?.listenEventAccess)}<br />Screen Recording: {permission(status?.screenCaptureAccess)}</small></div>
        <button disabled={busy || backend.demo || !status?.available} onClick={() => { void act('computer_setup'); }}>Open Unified Computer Use</button>
      </div>}
    </div>

    {!windows && <>
    <div className="section-title">Cursor indicator</div>
    <div className="settings-card" id="cursor">
      <div className="settings-row">
        <div className="settings-label"><strong>Cursor style</strong></div>
        <div className="inline-options" role="group" aria-label="Cursor preset">
          <button aria-pressed={prefs.preset==='default'} onClick={()=>handlePreset('default')} disabled={busy}>Default</button>
          <button aria-pressed={prefs.preset==='simple'} onClick={()=>handlePreset('simple')} disabled={busy}>Simple pointer</button>
          <button aria-pressed={prefs.preset==='ring-only'} onClick={()=>handlePreset('ring-only')} disabled={busy} title="Displays click ripple and highlight rings without drawing an arrow pointer">Click ring only</button>
          <button aria-pressed={prefs.preset==='custom'} onClick={()=>handlePreset('custom')} disabled={busy}>Custom image</button>
        </div>
      </div>

      <div className="settings-row">
        <div className="settings-label"><strong>Preview</strong><small><span style={previewStyle} aria-hidden="true" /> <span style={{ marginLeft: 8 }}>{prefs.size.toFixed(1)}× · {prefs.accent} · {prefs.preset}</span>{prefs.customImage && <><br />Custom: {prefs.customImage.path.split('/').pop()}</>}</small></div>
        <div className="settings-label"><strong>Size</strong></div>
        <input type="range" aria-label="Cursor size" aria-valuetext={`${prefs.size.toFixed(1)}×`} min={0.5} max={4.0} step={0.1} value={prefs.size} disabled={busy} onChange={e=>{ const v=parseFloat(e.target.value); void commitPrefs({ ...prefs, size: v }); }} />
      </div>

      <div className="settings-row">
        <div className="settings-label"><strong>Colors</strong></div>
        <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', alignItems: 'center' }}>
          <label>Fill <input type="color" value={toHexColor(prefs.fill, '#ffffff')} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, fill: e.target.value })} /></label>
          <label>Accent <input type="color" value={toHexColor(prefs.accent, '#4299ff')} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, accent: e.target.value })} /></label>
          <label>Rim/outline <input type="color" value={toHexColor(prefs.rim, '#111318')} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, rim: e.target.value })} /></label>
          <button disabled={busy} onClick={()=>void commitPrefs({ ...prefs, fill: null, rim: '#111318', accent: '#4299FF' })}>Reset colors</button>
        </div>
      </div>

      <div className="settings-row">
        <div className="settings-label"><strong>Effects</strong></div>
        <div style={{ display: 'flex', gap: 16 }}>
          <label><input type="checkbox" checked={prefs.ripple} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, ripple: e.target.checked })} /> Ripple</label>
          <label><input type="checkbox" checked={prefs.highlight} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, highlight: e.target.checked })} /> Target highlight</label>
        </div>
      </div>

      <div className="settings-row">
        <div className="settings-label"><strong>Show action labels</strong></div>
        <SettingsSwitch label="Show action labels" on={prefs.labelsEnabled} disabled={busy || backend.demo || !status?.available} onChange={on => { void setActionLabels(on); }} />
      </div>

      <div className="settings-row">
        <div className="settings-label"><strong>Custom PNG cursor</strong></div>
        <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
          <input ref={fileRef} type="file" accept=".png,image/png" style={{ display: 'none' }} onChange={e=>{ const f=e.target.files?.[0]; if (f) void handleImage(f); if (fileRef.current) fileRef.current.value=''; }} />
          <button disabled={busy} onClick={()=>fileRef.current?.click()}>Choose PNG…</button>
          {prefs.customImage && <button disabled={busy} onClick={()=>void commitPrefs({ ...prefs, customImage: null, preset: 'default' })}>Clear image</button>}
          <button disabled={busy} onClick={()=>void act('computer_reset_cursor_overlay', {})}>Reset to default</button>
        </div>
      </div>

      <div className="settings-row" id="cursor-customize" tabIndex={-1}>
        <div className="settings-label"><strong>Linger after an action</strong></div>
        <input type="range" aria-label="Linger after an action" min={0} max={300} step={5} value={prefs.motion.dwellMs} disabled={busy} onChange={e=>void commitPrefs({ ...prefs, motion: { ...prefs.motion, dwellMs: parseInt(e.target.value) } })} />
        <output>{prefs.motion.dwellMs} ms</output>
      </div>
    </div>

    {status?.available && status.awayMode && <div className="settings-card">
      <div className="settings-row" id="ucu-away" tabIndex={-1}><div className="settings-label"><strong>Keep working while I&rsquo;m away</strong></div>
        <span className="mono small">{!status.awayMode.enabled ? 'Off' : status.awayMode.shielded ? 'On · Shield is up' : status.awayMode.holding ? 'On · Keeping this Mac awake' : 'On'}</span>
        <button disabled={busy} onClick={() => { void act('computer_setup'); }}>Change…</button>
      </div>
    </div>}
    </>}

    {error && <p role="alert" className="danger-text">{error}</p>}
  </>;
}
