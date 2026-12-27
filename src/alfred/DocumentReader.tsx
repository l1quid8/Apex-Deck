import { useState } from 'react';
import type { PersonalTask } from '../personalAssistant.ts';

function documentText(text: string) {
  const escaped = text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
  return '<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; form-action \'none\'; base-uri \'none\'">'
    + '<meta name="format-detection" content="telephone=no,email=no,address=no,date=no,url=no"><style>body{color-scheme:light dark;white-space:pre-wrap;overflow-wrap:anywhere;font:16px/1.5 system-ui;margin:8px}</style></head><body>'
    + escaped + '</body></html>';
}

export function DocumentReader({ task }: { task: PersonalTask }) {
  const [view, setView] = useState<string>();
  const receipt = task.receipts.at(-1);
  const operation = task.operation;
  if (operation?.tool !== 'document.read' || task.deletedAt != null || task.status !== 'done') return null;
  if (receipt?.phase !== 'verified' || (receipt.exitCode ?? 0) !== 0 || !receipt.outputExcerpt?.trim()) {
    return <p role="status">No verified document text is available.</p>;
  }
  const key = JSON.stringify([operation.host, task.id, receipt.opId, operation.argv[0]]);
  const open = view === key;
  return <section aria-label="Document reader">
    <button type="button" className="apex-agent-task-link" aria-expanded={open} onClick={() => setView(open ? undefined : key)}>
      {open ? 'Close document reader' : 'Open document reader'}
    </button>
    {open && <>
      <p style={{ overflowWrap: 'anywhere' }}>Saved text excerpt · {operation.argv[0]}</p>
      <iframe title="Isolated document text" sandbox="" referrerPolicy="no-referrer"
        style={{ width: '100%', height: 'min(50vh, 24rem)', border: 'none' }} srcDoc={documentText(receipt.outputExcerpt)} />
    </>}
  </section>;
}
