import type { ReactNode } from 'react';

export function WorkingReplyActions({ name, time, title, disabled, onStop }: {
  name: string;
  time?: ReactNode;
  title?: string;
  disabled?: boolean;
  onStop?: () => void;
}) {
  return <span className="working-right">
    {time != null && <span className="working-time">{time}</span>}
    {onStop && <button type="button" className="bubble-stop" aria-label={`Stop ${name}`} title={title ?? `Stop ${name}`} disabled={disabled} onClick={onStop}>
      <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x="1" y="1" width="8" height="8" rx="1.5" fill="currentColor" /></svg> Stop
    </button>}
  </span>;
}
