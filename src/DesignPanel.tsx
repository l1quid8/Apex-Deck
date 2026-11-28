// src/DesignPanel.tsx
// The Design tab: which design it is showing, and the canvas that goes here.
// One tab, switched by path: opening another design changes the path instead
// of adding a tab, so the right sidebar never grows a second canvas.
//
// This commit is the identity and the opening; the canvas renderer, the edit
// commands and prototype playback land on top of it.

import { designName, designWhere, type PanelTab } from "./rightPanelModel";

export function DesignPanel({ tab }: { tab: PanelTab }) {
  const designPath = tab.designPath ?? "";
  if (!designPath) {
    return (
      <div className="design-panel">
        <div className="design-empty">
          <p>No design open.</p>
          <p className="design-hint">Open one from Artifacts, or from the message that made it.</p>
        </div>
      </div>
    );
  }
  return (
    <div className="design-panel">
      <div className="design-head">
        <div>
          <span className="design-title" title={designPath}>{designName(designPath)}</span>
          <span className="design-path" title={designPath}>{designWhere(designPath)}</span>
        </div>
      </div>
      <div className="design-stage" role="region" aria-label={`Design canvas: ${designName(designPath)}`}>
        <p className="design-hint">This design opens here.</p>
      </div>
    </div>
  );
}
