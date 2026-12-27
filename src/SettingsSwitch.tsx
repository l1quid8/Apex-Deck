import "./settings-switch.css";

/** The one on/off control in Settings. `label` is the row's own words, for screen readers. */
export function SettingsSwitch({ label, on, disabled, busy, onChange, id }: { label: string; on: boolean; disabled?: boolean; busy?: boolean; onChange: (on: boolean) => void; id?: string }) {
  return <input id={id} type="checkbox" role="switch" className="settings-switch" aria-label={label} aria-busy={busy || undefined} checked={on} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />;
}
