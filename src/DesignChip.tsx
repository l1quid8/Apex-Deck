import { designName } from "./rightPanelModel";

// The design a turn wrote, opened from chat in the same tab the Artifacts row
// uses. A design has no code block to hang a badge on, so this sits where the
// turn's changed files sit. Only a person's click opens it.

interface Props {
  /** The design's `canvas.json`, which is what names its artboards. */
  path: string;
  onOpen: (designPath: string) => void;
}

export function DesignChip({ path, onOpen }: Props) {
  const name = designName(path);
  return (
    <div className="turn-files design-chip-row">
      <button type="button" className="design-chip" title={`Open ${name} in the Design tab`} onClick={() => onOpen(path)}>
        <span className="design-chip-mark" aria-hidden="true">▤</span>
        <span className="design-chip-name">{name}</span>
        <span className="design-chip-what">Design</span>
      </button>
    </div>
  );
}
