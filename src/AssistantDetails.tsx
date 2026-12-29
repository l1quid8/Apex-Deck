// The assistant's Details tab: who it is, what needs you, what it has been
// doing, what it made for you, and the way into its sections. It renders in the
// app's one side panel — nothing here opens a second sidebar or a pop-up.

import { useMemo, useState } from 'react';
import type { Backend } from './backend';
import type { PersonalLane } from './personalAssistant';
import { assistantAppearance } from './assistantIdentity';
import { createAssistantAvatarApi } from './assistantAvatar';
import { Avatar } from './Avatar';
import { AssistantAvatarEditor } from './AssistantAvatarEditor';
import { AssistantRuntimeSettings } from './AssistantRuntimeSettings';
import { OUTPUT_LABEL, OUTPUT_MARK, outputsLine, previewSource, type AssistantOutput } from './assistantOutputs';
import type { AssistantSection } from './assistantWorkspaceModel';
import type { ParticipantConfig } from './types';
import './assistant-details.css';

/** "Access · 2 projects" for the folded Model & access line. */
export function accessSummary(access?: string, projects?: number): string {
  const level = access === 'full' ? 'Full access' : access === 'read' ? 'Read only' : access === 'edits' ? 'Allow edits' : 'Ask first';
  const count = typeof projects === 'number' && projects > 0 ? projects : 0;
  return `${level} · ${count === 1 ? '1 project' : `${count} projects`}`;
}

export function AssistantDetails({ lane, backend, profiles = [], outputs, outputsLoading = false, outputsProblem = '', onClose, onNavigate, onOpenBrowser, onOpenBrowserTab, onOpenFile, onStartCall }: {
  lane: PersonalLane;
  backend?: Backend;
  profiles?: ParticipantConfig[];
  outputs: AssistantOutput[];
  outputsLoading?: boolean;
  outputsProblem?: string;
  onClose: () => void;
  onNavigate: (section: AssistantSection) => void;
  onOpenBrowser?: () => void;
  /** Opens the assistant's browser as a tab in this same sidebar (§5.3). */
  onOpenBrowserTab?: () => void;
  onOpenFile?: (path: string, cwd: string | null) => void;
  onStartCall?: () => void;
}) {
  const record = lane.assistant;
  const ref = lane.ref ?? { hostId: record?.hostId ?? lane.hostName, assistantId: record?.id ?? lane.name };
  const look = assistantAppearance(ref, record?.look);
  const avatarApi = useMemo(() => (backend ? createAssistantAvatarApi(backend) : undefined), [backend]);
  /** Which folds are closed. Model & access starts folded; the rest start open. */
  const [folded, setFolded] = useState<Record<string, boolean>>({ model: true });
  /** The one output whose text is showing. */
  const [shownOutput, setShownOutput] = useState<string | null>(null);
  /** Whether the pencil's avatar editor is showing. */
  const [avatarOpen, setAvatarOpen] = useState(false);
  const [avatarError, setAvatarError] = useState('');
  const toggle = (name: string) => setFolded((now) => ({ ...now, [name]: !now[name] }));

  const runtimeReady = !!backend && !!record?.profile;
  const modelName = record?.profile?.backend?.kind === 'agent' || record?.profile?.backend?.kind === 'open_ai_compatible' ? record.profile.backend.model ?? 'Provider default' : 'Provider default';

  const applyAvatar = async (selection: Parameters<NonNullable<React.ComponentProps<typeof AssistantAvatarEditor>['onApply']>>[0]) => {
    if (!lane.configureWorkspace || !record) return;
    setAvatarError('');
    try {
      await lane.configureWorkspace({ expectedRevision: record.revision, avatar: selection });
      setAvatarOpen(false);
    } catch (cause) {
      setAvatarError(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <div className="assistant-details">
      <header className="assistant-details-head">
        <div className="assistant-details-portrait">
          <Avatar seed={look.seed} color={look.color} image={look.kind === 'image' ? look.image : undefined} assistant={ref} avatarApi={avatarApi} size="lg" />
          {!lane.home && <button
            type="button"
            className="assistant-details-pencil"
            aria-label={`Change ${lane.name}’s avatar`}
            aria-expanded={!lane.settingsReadOnly && avatarOpen}
            disabled={!!lane.settingsReadOnly}
            aria-controls="assistant-details-avatar"
            title={lane.settingsReadOnly || "Change avatar"}
            onClick={() => setAvatarOpen((open) => !open)}
          >
            <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true"><path d="M4 20h4L19 9l-4-4L4 16v4Z" /></svg>
          </button>}
        </div>
        <div className="assistant-details-id">
          <h2 className="assistant-details-name" title={lane.name}>{lane.name}</h2>
          <p className="assistant-details-role">{lane.offline ? "Offline" : record?.paused ? "Paused" : "Connected"}</p>
        </div>
        <button type="button" className="assistant-details-close" aria-label="Close details" onClick={onClose}>×</button>
      </header>

      {!lane.home && !lane.settingsReadOnly && avatarOpen ? (
        <div id="assistant-details-avatar" className="assistant-details-avatar-editor">
          <AssistantAvatarEditor
            owner={{ kind: 'assistant', assistant: ref }}
            api={avatarApi}
            appearance={look}
            onAppearanceChange={() => {}}
            onApply={(selection) => void applyAvatar(selection)}
            disabled={lane.offline}
          />
          {avatarError ? <p className="assistant-details-note" role="alert">{avatarError}</p> : null}
          <button type="button" className="assistant-details-action" onClick={() => setAvatarOpen(false)}>Close editor</button>
        </div>
      ) : null}

      <div className="assistant-details-body">
        <div className="assistant-details-row">
          <button type="button" className="assistant-details-action" disabled={!onStartCall} title={onStartCall ? undefined : 'Calling needs this machine connected.'} onClick={() => onStartCall?.()}>Call</button>
        </div>
        <section className="assistant-details-card">
          <h3 className="assistant-details-card-title">Browser</h3>
          <p className="assistant-details-note">{onOpenBrowserTab || onOpenBrowser ? 'Ready · Opens as a tab beside Details.' : 'This machine does not show the assistant browser.'}</p>
          {onOpenBrowserTab || onOpenBrowser ? <button type="button" className="assistant-details-action" onClick={() => (onOpenBrowserTab ?? onOpenBrowser)?.()}>Open browser</button> : null}
        </section>
        {!lane.home && <section className="assistant-details-fold">
          <button type="button" className="assistant-details-fold-head" aria-expanded={!folded.model} aria-controls="assistant-model" onClick={() => toggle('model')}>
            <span className="assistant-details-fold-name">Model &amp; access</span>
            <span className="assistant-details-fold-count" title={runtimeReady ? `${modelName} · ${accessSummary(record?.profile?.access, record?.projects?.length)}` : undefined}>
              {runtimeReady ? `· ${accessSummary(record?.profile?.access, record?.projects?.length)}` : 'Not ready'}
            </span>
            <span className="assistant-details-fold-arrow" aria-hidden="true">{folded.model ? '▸' : '▾'}</span>
          </button>
          <div id="assistant-model" className="assistant-details-fold-body" hidden={!!folded.model}>
            {folded.model ? null : runtimeReady ? (
              <AssistantRuntimeSettings inline lane={lane} backend={backend} profiles={profiles} close={() => setFolded((now) => ({ ...now, model: true }))} onSettings={() => onNavigate('settings')} />
            ) : (
              <p className="assistant-details-note">{backend ? 'Open Settings to choose a compatible text provider.' : 'Reconnect this machine to configure the runtime.'}</p>
            )}
          </div>
        </section>}
        <section className="assistant-details-fold">
          <button type="button" className="assistant-details-fold-head" aria-expanded={!folded.outputs} aria-controls="assistant-outputs" onClick={() => toggle('outputs')}>
            <span className="assistant-details-fold-name">Outputs</span>
            <span className="assistant-details-fold-count">{outputsLine(outputs)}</span>
            <span className="assistant-details-fold-arrow" aria-hidden="true">{folded.outputs ? '▸' : '▾'}</span>
          </button>
          <div id="assistant-outputs" className="assistant-details-fold-body" hidden={!!folded.outputs}>
            {outputsLoading ? <p className="assistant-details-note" role="status">Reading this session’s outputs…</p> : null}
            {outputsProblem ? <p className="assistant-details-note" role="status">{outputsProblem}</p> : null}
            {!outputsLoading && !outputsProblem && outputs.length === 0 ? (
              <p className="assistant-details-note">Files from your conversations appear here.</p>
            ) : null}
            {outputs.map((output) => {
              const open = shownOutput === output.id;
              return (
                <div className="assistant-output" key={output.id}>
                  <button
                    type="button"
                    className="assistant-output-row"
                    aria-expanded={output.artifact ? open : undefined}
                    title={output.path ?? output.name}
                    onClick={() => {
                      if (output.artifact) setShownOutput(open ? null : output.id);
                      else if (output.path && onOpenFile) onOpenFile(output.path, output.cwd ?? null);
                    }}
                  >
                    <span className={`assistant-output-mark is-${output.kind}`} aria-hidden="true">{OUTPUT_MARK[output.kind]}</span>
                    <span className="assistant-output-text">
                      <span className="assistant-output-name">{output.name}</span>
                      <span className="assistant-output-where">
                        {output.folder ? `${output.folder} · ` : ''}
                        {OUTPUT_LABEL[output.kind]}
                        {output.artifact ? ` · v${output.artifact.versions.length}` : ''}
                      </span>
                    </span>
                  </button>
                  {open && output.artifact ? (
                    <pre className="assistant-output-source" aria-label={`${output.name} content`}>{previewSource(output.artifact)}</pre>
                  ) : null}
                </div>
              );
            })}
            <p className="assistant-details-footnote">From this chat and its linked threads.</p>
          </div>
        </section>
      </div>

      <footer className="assistant-details-links">
        <button type="button" onClick={() => onNavigate('memory')}>Memory</button>
        {!lane.home && <button type="button" onClick={() => onNavigate('projects')}>Projects &amp; access</button>}
        <button type="button" onClick={() => onNavigate('settings')}>Settings</button>
      </footer>
    </div>
  );
}
