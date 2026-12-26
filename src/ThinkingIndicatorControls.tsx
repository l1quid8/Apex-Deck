// The Thinking indicator controls on the Appearance page's Chips & effects tab.
//
// The preview and the thumbnails draw from the same module the chat row and
// the phone draw from, so what a person picks here is exactly what they get.

import { useEffect, useRef, useState } from "react";

import { STAGES, type Stage } from "./particleShapes";
import { ThinkingGlyph } from "./ThinkingGlyph";
import {
  CYCLE_COLORS,
  DEFAULT_THINKING_INDICATOR,
  SHAPE_NAMES,
  THINKING_SHAPES,
  drawShape,
  fitCanvas,
  parseHex,
  type ThinkingIndicator,
  type ThinkingShape,
} from "./thinkingMotion";

const TILE_SIZE = 44;

/** One still shape for a tile. */
function ShapeTileArt({ shape, ink }: { shape: ThinkingShape; ink: string }) {
  const canvas = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    const node = canvas.current;
    if (!node) return;
    fitCanvas(node, TILE_SIZE);
    drawShape(node, shape, 0, ink, true);
  }, [shape, ink]);
  return <canvas ref={canvas} aria-hidden="true" />;
}

/** Shape, color and cycling for the busy indicator. The parent owns persistence. */
export function ThinkingIndicatorControls({ value, onChange, switchId, phone = false }: {
  value: ThinkingIndicator;
  onChange: (next: ThinkingIndicator) => void;
  switchId?: string;
  phone?: boolean;
}) {
  const [stage, setStage] = useState<Stage>("Thinking");
  const [hexText, setHexText] = useState(value.hex);
  const [hexBad, setHexBad] = useState(false);
  useEffect(() => { setHexText(value.hex); setHexBad(false); }, [value.hex]);
  const patch = (next: Partial<ThinkingIndicator>) => onChange({ ...value, ...next });
  const commitHex = () => {
    const hex = parseHex(hexText);
    if (!hex) { setHexBad(true); return; }
    setHexText(hex);
    setHexBad(false);
    if (hex !== value.hex) patch({ hex });
  };
  const random = value.random;
  const cycle = value.cycle;
  // Cycling paints every tile in the first stop, so the shapes stay easy to compare.
  const tileInk = cycle ? CYCLE_COLORS[0] : value.hex;
  const surprise = () => {
    const pool = THINKING_SHAPES.filter((one) => one !== value.shape);
    patch({ shape: pool[Math.floor(Math.random() * pool.length)] ?? value.shape });
  };
  return <section className="appearance-section" aria-labelledby="appearance-thinking-title">
    <div className="appearance-section-heading"><div><h3 id="appearance-thinking-title">Thinking indicator</h3><p>A small moving shape beside a working agent. {phone ? "Saved on this phone." : "Your phone has its own setting."}</p></div></div>
    <div className="thinking-preview">
      <span className="thinking-preview-frame"><ThinkingGlyph prefs={value} stage={stage} /></span>
      <span className="thinking-preview-copy"><strong>{random ? "A new shape each turn" : SHAPE_NAMES[value.shape]}</strong><br />{cycle ? "Colors cycling" : value.hex}</span>
    </div>
    <div className="appearance-controls">
      <label className="appearance-option">
        <span className="appearance-control-copy"><strong>Preview activity</strong><small>In chat, motion follows the agent automatically.</small></span>
        <select value={stage} onChange={(event) => setStage(event.currentTarget.value as Stage)}>
          {STAGES.map((name) => <option key={name}>{name}</option>)}
        </select>
      </label>
      <label className="appearance-option">
        <span className="appearance-control-copy"><strong>New shape each turn</strong><small>Drawn from a shuffled bag, so all {THINKING_SHAPES.length} shapes appear before any repeats.</small></span>
        <input id={switchId} type="checkbox" role="switch" checked={random} onChange={(event) => patch({ random: event.currentTarget.checked })} />
      </label>
      <div className="appearance-option">
        <div className="appearance-control-copy"><strong>Shape</strong><small>{random ? "Turn off “New shape each turn” to pick one." : "The shape beside every working agent."}</small></div>
        <button type="button" disabled={random} onClick={surprise}>Random shape</button>
      </div>
      <div className="thinking-tile-grid" role="group" aria-label="Thinking shape">
        {THINKING_SHAPES.map((shape) => <button key={shape} type="button" className="thinking-tile" aria-pressed={!random && shape === value.shape} disabled={random} onClick={() => patch({ shape })}>
          <ShapeTileArt shape={shape} ink={tileInk} />
          {SHAPE_NAMES[shape]}
        </button>)}
      </div>
      <div className="appearance-option appearance-color">
        <div className="appearance-control-copy"><label htmlFor="appearance-thinking-color">Color</label><small>Pick any color or enter its hex value.{cycle ? " Cycling overrides it." : ""}</small></div>
        <div className="appearance-color-inputs">
          <input id="appearance-thinking-color" type="color" value={value.hex} disabled={cycle} onChange={(event) => { setHexBad(false); patch({ hex: event.currentTarget.value.toUpperCase() }); }} />
          <input aria-label="Thinking indicator hex color" type="text" value={hexText} spellCheck={false} disabled={cycle} aria-invalid={hexBad} aria-describedby={hexBad ? "appearance-thinking-color-error" : undefined}
            onChange={(event) => { setHexText(event.currentTarget.value); setHexBad(false); }}
            onBlur={commitHex}
            onKeyDown={(event) => { if (event.key === "Enter") event.currentTarget.blur(); }} />
        </div>
      </div>
      {hexBad && <p id="appearance-thinking-color-error" role="alert">Enter a hex color such as #35aabb.</p>}
      <label className="appearance-option">
        <span className="appearance-control-copy"><strong>Cycle colors</strong><small>Slides through mint, blue, violet, pink, amber and lime, then repeats.</small></span>
        <input type="checkbox" role="switch" checked={cycle} onChange={(event) => patch({ cycle: event.currentTarget.checked })} />
      </label>
      <div className="appearance-actions">
        <button type="button" onClick={() => { setHexText(DEFAULT_THINKING_INDICATOR.hex); setHexBad(false); onChange({ ...DEFAULT_THINKING_INDICATOR }); }}>Reset defaults</button>
      </div>
    </div>
  </section>;
}
