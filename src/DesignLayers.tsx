import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent, PointerEvent } from "react";
import { createPortal } from "react-dom";
import {
  copyLayer,
  drawingBounds,
  insertLayer,
  layerFrame,
  layerLabel,
  layerSelector,
  layerNodes,
  layerTools,
  readLayerDocument,
  serializeLayers,
} from "./designLayerSource.ts";
import type { LayerBox, LayerPoint } from "./designLayerSource.ts";
import {
  arrangeLayers,
  arrangementActions,
  colorSlot,
  colorValue,
  colorVariable,
  hexToHsv,
  hsvToHex,
  parseColor,
  snapPoint,
} from "./designLayerGeometry.ts";
import type { MeasuredLayer } from "./designLayerGeometry.ts";
import {
  describeEmbeddedImage,
  extractImageDataUrl,
  formatImageValue,
  isImageStyleProperty,
  isImageThemeVariable,
  isStandaloneEmbeddedImage,
  readImageAsDataUrl,
  validateImageFile,
} from "./designImage.ts";
import "./designLayers.css";

type Layer = HTMLElement | SVGElement;
type Props = {
  source: string;
  onChange: (source: string) => void;
  tool: string;
  zoom: number;
  width: number;
  height: number;
  onNavigate: (file: string) => void;
  onSelection: (label: string, path?: string) => void;
  /** Pinch or ⌘/Ctrl+scroll over the artboard, in editor client coordinates. */
  onZoomGesture?: (clientX: number, clientY: number, deltaY: number) => void;
  snap?: number;
  inspectorHost?: HTMLElement | null;
  title?: string;
};
type Gesture = { mode: string; points: LayerPoint[]; initial: LayerBox | null };
const tabs = ["Properties", "Outline", "Code", "Tweaks", "Theme"];
const appearance = [
  "font-size",
  "font-family",
  "font-weight",
  "padding",
  "border-radius",
  "border",
  "opacity",
  "box-shadow",
];
const layout = [
  "scale",
  "rotate",
  "clip-path",
  "object-fit",
  "object-position",
  "display",
  "gap",
  "letter-spacing",
  "line-height",
  "width",
  "height",
  "position",
  "left",
  "top",
  "transform",
  "flex-direction",
  "align-items",
  "justify-content",
  "grid-template-columns",
  "margin",
  "overflow",
  "z-index",
];
const propertyGroups = {
  "Fill and effects": ["background-image", "background-size", "mix-blend-mode", "filter", "backdrop-filter", "mask-image", "text-shadow"],
  "Typography": ["font-style", "text-align", "text-decoration", "text-transform", "white-space"],
  "Spacing and borders": ["top", "right", "bottom", "left"].flatMap(side => [
    `padding-${side}`, `margin-${side}`, `border-${side}-color`, `border-${side}-style`, `border-${side}-width`,
  ]).concat(["border-top-left-radius", "border-top-right-radius", "border-bottom-left-radius", "border-bottom-right-radius"]),
  "Grid and alignment": ["grid-template-rows", "grid-column", "grid-row", "align-self", "justify-self", "flex-wrap"],
};
let copiedLayer: Element | null = null;
// Recently picked colours shared across all Properties and Theme pickers and
// remembered across restarts. Only committed picks land here (not drag frames).
const RECENT_COLORS_KEY = "apex-design-recent-colors";
const MAX_RECENT_COLORS = 8;
const recentListeners = new Set<() => void>();
let recentColorsMemory: string[] = [];
let recentColorsRaw: string | null | undefined = undefined;

function readRecentColors(): string[] {
  try {
    const raw = window.localStorage.getItem(RECENT_COLORS_KEY);
    if (raw === recentColorsRaw) return recentColorsMemory;
    recentColorsRaw = raw;
    if (!raw) {
      recentColorsMemory = [];
      return recentColorsMemory;
    }
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      recentColorsMemory = Array.from(
        new Set(
          parsed
            .filter((v): v is string => typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v))
            .map((v) => v.toLowerCase()),
        ),
      ).slice(0, MAX_RECENT_COLORS);
      return recentColorsMemory;
    }
    recentColorsMemory = [];
  } catch {
    // Storage unavailable; keep the in-memory list.
  }
  return recentColorsMemory;
}

function recordRecentColor(hex: string) {
  const clean = /^#[0-9a-f]{6}$/i.test(hex) ? hex.toLowerCase() : null;
  if (!clean) return;
  const current = readRecentColors();
  const next = [clean, ...current.filter((c) => c !== clean)].slice(0, MAX_RECENT_COLORS);
  if (next.length === current.length && next.every((c, i) => c === current[i])) return;
  recentColorsMemory = next;
  try {
    const serialized = JSON.stringify(next);
    window.localStorage.setItem(RECENT_COLORS_KEY, serialized);
    recentColorsRaw = serialized;
  } catch {
    // Ignore storage quota / privacy errors.
  }
  recentListeners.forEach((fn) => fn());
}

function useRecentColors(): string[] {
  const [colors, setColors] = useState<string[]>(() => readRecentColors());
  useEffect(() => {
    const sync = () => setColors(readRecentColors());
    recentListeners.add(sync);
    sync();
    return () => {
      recentListeners.delete(sync);
    };
  }, []);
  return colors;
}
let copiedStyle: string | null = null;

function Field({
  label,
  value,
  apply,
  multiline = false,
}: {
  label: string;
  value: string;
  apply: (value: string) => void;
  multiline?: boolean;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => {
    setDraft(value);
  }, [value]);
  const common = {
    "aria-label": label,
    value: draft,
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setDraft(e.target.value),
    onBlur: () => {
      if (draft !== value) apply(draft);
    },
    onKeyDown: (e: KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      if (e.key === "Enter" && (!multiline || e.metaKey || e.ctrlKey)) e.currentTarget.blur();
      if (e.key === "Escape") {
        setDraft(value);
        e.stopPropagation();
      }
    },
  };
  return (
    <label className="dl-field">
      <span>{label}</span>
      {multiline ? <textarea {...common} /> : <input {...common} />}
    </label>
  );
}

function ColorField({
  label,
  value,
  apply,
  open,
  onToggle,
  onClose,
}: {
  label: string;
  value: string;
  apply: (value: string) => void;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
}) {
  const parsed = parseColor(value);
  const recents = useRecentColors();
  const fieldRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const systemRef = useRef<HTMLInputElement>(null);
  const draggingPad = useRef(false);
  const pendingRecent = useRef<string | null>(null);
  const [hex, setHex] = useState(parsed?.hex ?? "#000000");
  const [alpha, setAlpha] = useState(String(Math.round(parsed?.alpha ?? 100)));
  const [text, setText] = useState(value);
  const [hsv, setHsv] = useState(() =>
    parsed && parsed.alpha > 0 ? hexToHsv(parsed.hex) : { h: 210, s: 75, v: 85 },
  );
  const flushRecent = useCallback(() => {
    if (!pendingRecent.current) return;
    recordRecentColor(pendingRecent.current);
    pendingRecent.current = null;
  }, []);
  useEffect(() => {
    const next = parseColor(value);
    const nextHex = next?.hex ?? "#000000";
    setHex(nextHex);
    setAlpha(String(Math.round(next?.alpha ?? 100)));
    setText(value);
    if (!draggingPad.current && next && next.alpha > 0) {
      const converted = hexToHsv(nextHex);
      setHsv((prev) => ({
        h: converted.s > 0 && converted.v > 0 ? converted.h : prev.h,
        s: converted.s,
        v: converted.v,
      }));
    }
  }, [value]);
  useEffect(() => {
    if (!open) {
      flushRecent();
      return;
    }
    popoverRef.current?.scrollIntoView({ block: "nearest" });
    const onPointerDown = (e: globalThis.PointerEvent) => {
      if (!fieldRef.current?.contains(e.target as Node)) {
        flushRecent();
        onClose();
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open, onClose, flushRecent]);
  useEffect(() => {
    const input = systemRef.current;
    if (!input) return;
    const onNativeChange = () => flushRecent();
    input.addEventListener("change", onNativeChange);
    return () => input.removeEventListener("change", onNativeChange);
  }, [open, flushRecent]);
  useEffect(() => () => flushRecent(), [flushRecent]);
  const commit = (nextHex: string, nextAlpha: string, record: "now" | "defer" | "none") => {
    const a = Number.parseFloat(nextAlpha);
    const nextValue = colorValue(nextHex, Number.isFinite(a) ? a : 100);
    setText(nextValue);
    apply(nextValue);
    if (record === "now") {
      pendingRecent.current = null;
      recordRecentColor(nextHex);
    } else if (record === "defer") {
      pendingRecent.current = nextHex;
    }
  };
  // Picking a colour on a transparent/unset layer (such as a heading whose
  // computed background-color is rgba(0, 0, 0, 0) or an SVG paint of none)
  // paints at full opacity instead of silently writing alpha 0.
  const pickHex = (nextHex: string, record: "now" | "defer") => {
    const clean = nextHex.toLowerCase();
    const nextAlpha = Number.parseFloat(alpha) > 0 ? alpha : "100";
    setHex(clean);
    if (nextAlpha !== alpha) setAlpha(nextAlpha);
    commit(clean, nextAlpha, record);
  };
  const pickHsv = (nextH: number, nextS: number, nextV: number, record: "now" | "defer") => {
    const clampedH = ((nextH % 360) + 360) % 360;
    const clampedS = Math.max(0, Math.min(100, nextS));
    const clampedV = Math.max(0, Math.min(100, nextV));
    setHsv({ h: clampedH, s: clampedS, v: clampedV });
    pickHex(hsvToHex(clampedH, clampedS, clampedV), record);
  };
  const updatePadFromPointer = (el: HTMLDivElement, clientX: number, clientY: number) => {
    const rect = el.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const s = Math.max(0, Math.min(100, ((clientX - rect.left) / rect.width) * 100));
    const v = Math.max(0, Math.min(100, (1 - (clientY - rect.top) / rect.height) * 100));
    pickHsv(hsv.h, s, v, "defer");
  };
  const parsedAlpha = Number.parseFloat(alpha);
  const liveAlpha = Number.isFinite(parsedAlpha) ? parsedAlpha : 100;
  const isClear = !parsed || liveAlpha === 0;
  const alphaNum = Math.round(liveAlpha);
  return (
    <div
      ref={fieldRef}
      className={"dl-field dl-color" + (isClear ? " is-unset" : "") + (open ? " is-open" : "")}
      onKeyDown={(e) => {
        if (open && e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          flushRecent();
          onClose();
          triggerRef.current?.focus();
        }
      }}
    >
      <span>{label}</span>
      <div className="dl-color-row">
        <button
          ref={triggerRef}
          type="button"
          className="dl-color-trigger"
          aria-label={label + " swatch"}
          aria-expanded={open}
          aria-haspopup="dialog"
          title={isClear ? "Pick " + label : text}
          onClick={onToggle}
        >
          <span
            className={"dl-color-chip" + (isClear ? " is-unset" : "")}
            style={
              isClear
                ? undefined
                : ({ "--chip": colorValue(hex, liveAlpha) } as CSSProperties)
            }
            aria-hidden="true"
          />
          <span className="dl-color-caret" aria-hidden="true">▾</span>
        </button>
        <input
          type="text"
          aria-label={label}
          spellCheck={false}
          placeholder="not set"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onBlur={(e) => {
            // Read the field itself: a blur can arrive before React has
            // re-rendered the state set by the last keystroke.
            const typed = e.currentTarget.value;
            if (typed === value) return;
            if (!typed.trim()) {
              pendingRecent.current = null;
              setText("");
              apply("");
              return;
            }
            const next = parseColor(typed);
            if (next) {
              const converted = hexToHsv(next.hex);
              if (next.alpha > 0) {
                setHsv((prev) => ({
                  h: converted.s > 0 && converted.v > 0 ? converted.h : prev.h,
                  s: converted.s,
                  v: converted.v,
                }));
              }
              commit(next.hex, String(next.alpha), next.alpha > 0 ? "now" : "none");
            } else {
              setText(value);
            }
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              setText(value);
              e.stopPropagation();
            }
          }}
        />
        {!isClear && (
          <output className="dl-color-pct" aria-label={label + " opacity summary"}>
            {alphaNum}%
          </output>
        )}
      </div>
      {open && (
        <div
          ref={popoverRef}
          className="dl-color-popover"
          role="dialog"
          aria-label={label + " picker"}
        >
          <div
            className="dl-sv-pad"
            tabIndex={0}
            aria-label={label + " saturation and brightness"}
            style={{ backgroundColor: `hsl(${hsv.h}, 100%, 50%)` }}
            onPointerDown={(e) => {
              e.preventDefault();
              e.currentTarget.focus();
              e.currentTarget.setPointerCapture(e.pointerId);
              draggingPad.current = true;
              updatePadFromPointer(e.currentTarget, e.clientX, e.clientY);
            }}
            onPointerMove={(e) => {
              if (!draggingPad.current) return;
              updatePadFromPointer(e.currentTarget, e.clientX, e.clientY);
            }}
            onPointerUp={(e) => {
              if (!draggingPad.current) return;
              draggingPad.current = false;
              if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                e.currentTarget.releasePointerCapture(e.pointerId);
              }
              flushRecent();
            }}
            onPointerCancel={() => {
              draggingPad.current = false;
              flushRecent();
            }}
            onKeyDown={(e) => {
              const step = e.shiftKey ? 1 : 5;
              if (e.key === "ArrowLeft") {
                e.preventDefault();
                pickHsv(hsv.h, hsv.s - step, hsv.v, "defer");
              } else if (e.key === "ArrowRight") {
                e.preventDefault();
                pickHsv(hsv.h, hsv.s + step, hsv.v, "defer");
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                pickHsv(hsv.h, hsv.s, hsv.v + step, "defer");
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                pickHsv(hsv.h, hsv.s, hsv.v - step, "defer");
              }
            }}
            onKeyUp={flushRecent}
            onBlur={flushRecent}
          >
            <span
              className="dl-sv-thumb"
              style={{
                left: `${hsv.s}%`,
                top: `${100 - hsv.v}%`,
                background: hsvToHex(hsv.h, hsv.s, hsv.v),
              }}
              aria-hidden="true"
            />
          </div>
          <label className="dl-slider-row">
            <span>Hue</span>
            <input
              type="range"
              className="dl-slider dl-hue-slider"
              min="0"
              max="360"
              step="1"
              aria-label={label + " hue"}
              value={String(Math.round(hsv.h))}
              onChange={(e) => pickHsv(Number(e.target.value), hsv.s, hsv.v, "defer")}
              onPointerUp={flushRecent}
              onKeyUp={flushRecent}
              onBlur={flushRecent}
            />
            <output>{Math.round(hsv.h)}°</output>
          </label>
          <label className="dl-slider-row">
            <span>Opacity</span>
            <input
              type="range"
              className="dl-slider dl-alpha-slider"
              min="0"
              max="100"
              step="1"
              aria-label={label + " opacity"}
              title="Opacity %"
              style={{ "--alpha-color": hex } as CSSProperties}
              value={alpha}
              onChange={(e) => {
                setAlpha(e.target.value);
                commit(hex, e.target.value, "none");
              }}
            />
            <output aria-label={label + " opacity value"}>{alphaNum}%</output>
          </label>
          {recents.length > 0 && (
            <div className="dl-recents">
              <span className="dl-recents-label">Recent</span>
              <div className="dl-swatches">
                {recents.map((c) => (
                  <button
                    type="button"
                    key={c}
                    className="dl-swatch"
                    aria-label={label + " recent " + c}
                    title={c}
                    aria-pressed={c === hex && !isClear}
                    style={{ "--swatch": c } as CSSProperties}
                    onClick={() => {
                      const next = hexToHsv(c);
                      setHsv((prev) => ({
                        h: next.s > 0 && next.v > 0 ? next.h : prev.h,
                        s: next.s,
                        v: next.v,
                      }));
                      setHex(c);
                      setAlpha("100");
                      commit(c, "100", "now");
                    }}
                  />
                ))}
              </div>
            </div>
          )}
          <div className="dl-picker-footer">
            <label className="dl-system-picker">
              <input
                ref={systemRef}
                type="color"
                aria-label={label + " system picker"}
                value={hex}
                onChange={(e) => {
                  const picked = e.target.value.toLowerCase();
                  const next = hexToHsv(picked);
                  setHsv((prev) => ({
                    h: next.s > 0 && next.v > 0 ? next.h : prev.h,
                    s: next.s,
                    v: next.v,
                  }));
                  pickHex(picked, "defer");
                }}
                onBlur={flushRecent}
              />
              <span>System</span>
            </label>
            <button
              type="button"
              className="dl-color-clear"
              aria-label={label + " none"}
              title="Clear colour"
              onClick={() => {
                pendingRecent.current = null;
                setText("");
                apply("");
              }}
            >
              Clear
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function ImageField({
  label,
  value,
  apply,
  cssUrl = false,
  artboardBytes,
}: {
  label: string;
  value: string;
  apply: (v: string) => void;
  cssUrl?: boolean;
  artboardBytes: number;
}) {
  const embeddedUrl = extractImageDataUrl(value, cssUrl);
  const standaloneEmbedded = isStandaloneEmbeddedImage(value, cssUrl);
  const [text, setText] = useState(standaloneEmbedded ? "" : value);
  const [dirty, setDirty] = useState(false);
  const [error, setError] = useState("");
  const fileInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setText(isStandaloneEmbeddedImage(value, cssUrl) ? "" : value);
    setDirty(false);
    setError("");
  }, [value, cssUrl]);

  const commitText = () => {
    if (!dirty) return;
    setDirty(false);
    setError("");
    apply(text.trim());
  };

  const handleFile = async (file: File | undefined) => {
    if (!file) return;
    const problem = validateImageFile(file, artboardBytes, value.length);
    if (problem) {
      setError(problem);
      return;
    }
    try {
      const dataUrl = await readImageAsDataUrl(file);
      setError("");
      setDirty(false);
      apply(formatImageValue(dataUrl, cssUrl));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const summary = embeddedUrl ? describeEmbeddedImage(embeddedUrl) : "";
  const hasValue = value.trim() !== "" && value.trim().toLowerCase() !== "none";
  const placeholder = standaloneEmbedded
    ? summary
    : cssUrl
      ? "Image or CSS gradient"
      : "Image URL or upload…";

  return (
    <div className="dl-field dl-image">
      <span className="dl-field-label">{label}</span>
      <div className="dl-image-row">
        <span
          className={"dl-image-preview" + (embeddedUrl ? "" : " is-empty")}
          title={summary || undefined}
          aria-hidden="true"
        >
          {embeddedUrl ? (
            <img src={embeddedUrl} alt="" />
          ) : (
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <rect x="3" y="5" width="18" height="14" rx="2" />
              <circle cx="8.5" cy="10" r="1.5" />
              <path d="M21 16l-5-5-4 4-2-2-5 5" />
            </svg>
          )}
        </span>
        <input
          type="text"
          aria-label={label}
          value={text}
          placeholder={placeholder}
          title={standaloneEmbedded ? summary : undefined}
          onChange={(e) => {
            setText(e.target.value);
            setDirty(true);
            setError("");
          }}
          onBlur={commitText}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              commitText();
            }
          }}
        />
        <input
          ref={fileInput}
          type="file"
          accept="image/*"
          hidden
          aria-label={label + " image file"}
          onChange={(e) => {
            const file = e.currentTarget.files?.[0];
            e.currentTarget.value = "";
            void handleFile(file);
          }}
        />
        <button
          type="button"
          className="dl-image-upload"
          aria-label={"Upload " + label}
          title="Choose an image from your computer"
          onClick={() => fileInput.current?.click()}
        >
          Upload…
        </button>
        {hasValue && (
          <button
            type="button"
            className="dl-image-clear"
            aria-label={"Clear " + label}
            title="Clear image"
            onClick={() => {
              setError("");
              setDirty(false);
              setText("");
              apply("");
            }}
          >
            ×
          </button>
        )}
      </div>
      {error && (
        <span className="dl-image-error" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}

function validBox(box: LayerBox) {
  return box && [box.x, box.y, box.width, box.height].every((n) => Number.isFinite(n) && Math.abs(n) < 1e6);
}

function moveLayer(el: Layer, dx: number, dy: number, css: Record<string, string>) {
  const raw = css.translate || el.style.translate || "none";
  const parts = raw === "none" ? [] : raw.match(/(?:[^\s(]+\([^)]*\)|[^\s]+)/g) || [];
  // Keep existing percentage/calc translations and independent rotate/scale.
  const add = (base: string | undefined, delta: number) => {
    if (!base) return delta + "px";
    if (/^-?[\d.]+px$/.test(base)) return Number.parseFloat(base) + delta + "px";
    return `calc(${base} + ${delta}px)`;
  };
  el.style.translate = [add(parts[0], dx), add(parts[1], dy), ...parts.slice(2)].join(" ");
}

export function DesignLayers({
  source,
  onChange,
  tool,
  width,
  height,
  zoom,
  onSelection,
  onNavigate,
  onZoomGesture,
  inspectorHost,
  title,
  snap = 0,
}: Props) {
  const root = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const expectedSource = useRef(source);
  const [currentGesture, setCurrentGesture] = useState<Gesture | null>(null);
  const [selected, select] = useState("");
  const [measurements, setMeasurements] = useState<MeasuredLayer[]>([]);
  const [multiple, setMultiple] = useState<string[]>([]);
  const [inlineText, setInlineText] = useState<string | null>(null);
  const pinRequest = useRef("");
  const [anchor, setAnchor] = useState<{ id: string; x: number; y: number; position: string } | null>(null);
  const [box, setBox] = useState<LayerBox | null>(null);
  const [css, setCss] = useState<Record<string, string>>({});
  const [tab, setTab] = useState(tabs[0]);
  const [openPicker, setOpenPicker] = useState<string | null>(null);
  const closePicker = useCallback(() => setOpenPicker(null), []);
  useEffect(() => {
    setOpenPicker(null);
  }, [selected, tab]);
  const [comment, setComment] = useState("");
  const [pin, setPin] = useState<LayerPoint | null>(null);
  const [hasStyle, setHasStyle] = useState(copiedStyle !== null);
  const doc = useMemo(() => readLayerDocument(source), [source]);
  const nodes = useMemo(() => layerNodes(doc), [doc]);
  const selectedNode = selected === "" ? undefined : nodes[Number(selected)];
  const name = selectedNode ? layerLabel(selectedNode) : "";
  const generation = useMemo(() => crypto.randomUUID(), [doc]);
  const framed = useMemo(() => layerFrame(source, generation), [source, generation]);
  const isDrawing = layerTools.includes(tool);
  const choose = useCallback(
    (id: string, extend = false) => {
      if (!/^\d+$/.test(id) || !nodes[Number(id)]) return;
      setMultiple((prev) =>
        extend ? Array.from(new Set([...prev, ...(selected ? [selected] : []), id])) : [],
      );
      setInlineText(null);
      select(id);
      onSelection(layerLabel(nodes[Number(id)]), layerSelector(nodes[Number(id)]));
    },
    [nodes, selected, onSelection],
  );
  useLayoutEffect(() => {
    if (source === expectedSource.current) return;
    // Undo, reload, or a raw source edit can replace an element at the same
    // numeric index. The next interaction must explicitly select its target.
    expectedSource.current = source;
    select("");
    setMultiple([]);
    setInlineText(null);
    setPin(null);
    if (selected) onSelection("");
  }, [source, selected, onSelection]);
  const measure = useCallback(
    (id: string) => frame.current?.contentWindow?.postMessage({ designMeasure: 1, id }, "*"),
    [],
  );
  useEffect(() => {
    setMeasurements([]);
    if (multiple.length > 1)
      frame.current?.contentWindow?.postMessage({ designMeasure: 1, id: "", ids: multiple }, "*");
  }, [multiple, generation]);
  useLayoutEffect(() => {
    setBox(null);
    setCss({});
    measure(selected);
  }, [generation, selected, measure]);
  useEffect(() => {
    setPin(null);
    setInlineText(null);
  }, [tool]);
  useEffect(() => {
    const receive = (e: MessageEvent) => {
      const m = e.data;
      if (e.source !== frame.current?.contentWindow || m?.generation !== generation || m.designLayer !== 1)
        return;
      if (m.type === "zoom") {
        const rect = frame.current?.getBoundingClientRect();
        // The point is in the frame's own coordinates; only a point on this
        // artboard may anchor the canvas zoom.
        if (
          rect &&
          onZoomGesture &&
          zoom > 0 &&
          [m.x, m.y, m.delta].every(Number.isFinite) &&
          m.x >= 0 &&
          m.y >= 0 &&
          m.x * zoom <= rect.width &&
          m.y * zoom <= rect.height
        )
          onZoomGesture(rect.left + m.x * zoom, rect.top + m.y * zoom, m.delta);
        return;
      }
      if (m.type === "navigate") {
        if (
          (tool === "play" || tool === "select") &&
          typeof m.file === "string"
        )
          onNavigate(m.file);
        return;
      }
      if (
        m.type === "anchor" &&
        tool === "comment" &&
        m.request === pinRequest.current &&
        typeof m.id === "string" &&
        /^\d+$/.test(m.id) &&
        nodes[Number(m.id)] &&
        Number.isFinite(m.x) &&
        Number.isFinite(m.y)
      ) {
        setAnchor({ id: m.id, x: m.x, y: m.y, position: String(m.position) });
        return;
      }
      if (m.type === "multiple" && Array.isArray(m.values)) {
        setMeasurements(
          m.values
            .slice(0, 500)
            .filter(
              (v: MeasuredLayer) =>
                v &&
                multiple.includes(v.id) &&
                validBox(v.box) &&
                typeof v.translate === "string" &&
                v.translate.length < 200,
            ),
        );
        return;
      }
      if (m.type === "ready") {
        measure(selected);
        if (multiple.length > 1)
          frame.current?.contentWindow?.postMessage({ designMeasure: 1, id: "", ids: multiple }, "*");
        return;
      }
      if (typeof m.id !== "string" || !/^\d+$/.test(m.id) || !nodes[Number(m.id)]) return;
      if (m.type === "geometry" && m.id === selected && validBox(m.box)) {
        setBox(m.box);
        setCss(
          Object.fromEntries(
            Object.entries(m.css || {}).filter(
              ([k, v]) => k.length < 40 && typeof v === "string" && v.length < 2000,
            ),
          ) as Record<string, string>,
        );
      }
      if (tool === "select" && (m.type === "select" || m.type === "edit")) {
        choose(m.id, m.extend === true);
        if (!m.interactive) root.current?.focus({ preventScroll: true });
        if (m.type === "edit" && !nodes[Number(m.id)].children.length) {
          setInlineText(nodes[Number(m.id)].textContent || "");
          setTab("Properties");
        }
      }
    };
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [generation, nodes, tool, selected, multiple, choose, measure, onNavigate, onZoomGesture, zoom]);

  function change(fn: (next: Document, el?: Layer) => Layer | undefined) {
    const next = readLayerDocument(source);
    const nextNodes = layerNodes(next);
    const target = fn(next, selected === "" ? undefined : nextNodes[Number(selected)]);
    const id = target ? layerNodes(next).indexOf(target) : -1;
    const result = serializeLayers(next, source);
    if (result !== source) {
      expectedSource.current = result;
      onChange(result);
    }
    select(id < 0 ? "" : String(id));
    setMultiple([]);
    onSelection(target ? layerLabel(target) : "", target ? layerSelector(target) : undefined);
  }
  function update(fn: (el: Layer) => void) {
    if (selectedNode)
      change((_next, el) => {
        if (el) fn(el);
        return el;
      });
  }
  function action(kind: string) {
    if (kind === "Paste" && copiedLayer) {
      change((next, el) => {
        const copy = copyLayer(next, copiedLayer!);
        if (el) el.after(copy);
        else next.body.append(copy);
        return copy;
      });
      return;
    }
    if (!selectedNode) return;
    if (kind === "Cut" || kind === "Copy") {
      copiedLayer = selectedNode.cloneNode(true) as Element;
      if (kind === "Copy") return;
      kind = "Delete";
    }
    if (arrangementActions.includes(kind) && multiple.length > 1) {
      change((next, el) => {
        const all = layerNodes(next);
        for (const delta of arrangeLayers(measurements, kind))
          moveLayer(all[Number(delta.id)], delta.dx, delta.dy, { translate: delta.translate });
        return el;
      });
      setMultiple(multiple);
      return;
    }
    if (kind === "Group") {
      change((next) => {
        const all = layerNodes(next);
        const members = multiple.map((i) => all[Number(i)]);
        const ordered = all.filter((el) => members.includes(el));
        if (!ordered.length || !ordered.every((el) => el.parentElement === ordered[0].parentElement))
          return all[Number(selected)];
        const group =
          ordered[0].namespaceURI === "http://www.w3.org/2000/svg"
            ? next.createElementNS("http://www.w3.org/2000/svg", "g")
            : next.createElement("div");
        group.setAttribute("data-layer-name", "Group");
        group.setAttribute("data-layer-group", "");
        group.style.display = "contents";
        ordered[0].before(group);
        group.append(...ordered);
        return group;
      });
      return;
    }
    if (kind === "Ungroup") {
      change((_next, el) => {
        if (!el || !el.hasAttribute("data-layer-group")) return el;
        const first = el.firstElementChild as Layer | null;
        el.replaceWith(...el.childNodes);
        return first ?? undefined;
      });
      return;
    }
    if (kind === "Copy styles") {
      copiedStyle = selectedNode.style.cssText;
      setHasStyle(true);
      return;
    }
    change((next, el) => {
      if (!el) return;
      if (kind === "Delete") {
        el.remove();
        return;
      }
      if (kind === "Duplicate") {
        const copy = copyLayer(next, el);
        el.after(copy);
        return copy;
      }
      if (kind === "Forward") el.nextElementSibling?.after(el);
      if (kind === "Backward") el.previousElementSibling?.before(el);
      if (kind === "Paste styles" && copiedStyle !== null) el.style.cssText = copiedStyle;
      return el;
    });
  }
  function key(e: KeyboardEvent) {
    if (tool !== "select" || (e.target as Element).closest("input,textarea,select,button,[contenteditable]"))
      return;
    const command = e.metaKey || e.ctrlKey;
    if (command && !e.shiftKey && ["c", "v", "x"].includes(e.key.toLowerCase())) {
      const clipboardAction = { c: "Copy", v: "Paste", x: "Cut" }[e.key.toLowerCase()]!;
      if (clipboardAction === "Paste" ? copiedLayer : selectedNode) {
        e.preventDefault();
        action(clipboardAction);
      }
    } else if (command && e.key.toLowerCase() === "d") {
      e.preventDefault();
      action("Duplicate");
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      action("Delete");
    } else if (e.key === "Escape") {
      select("");
      setBox(null);
      onSelection("");
    } else if (e.key.startsWith("Arrow")) {
      const amount = e.shiftKey ? 10 : 1;
      const dx = e.key === "ArrowRight" ? amount : e.key === "ArrowLeft" ? -amount : 0;
      const dy = e.key === "ArrowDown" ? amount : e.key === "ArrowUp" ? -amount : 0;
      e.preventDefault();
      update((el) => moveLayer(el, dx, dy, css));
    }
  }
  function point(e: PointerEvent) {
    const bounds = root.current!.getBoundingClientRect();
    const step = e.altKey ? 0 : snap;
    return {
      x: snapPoint((e.clientX - bounds.left) / zoom, step),
      y: snapPoint((e.clientY - bounds.top) / zoom, step),
    };
  }
  function start(e: PointerEvent, mode: string) {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    root.current?.setPointerCapture(e.pointerId);
    gesture.current = { mode, points: [point(e)], initial: box };
    setCurrentGesture({ ...gesture.current });
    root.current?.focus({ preventScroll: true });
  }
  function move(e: PointerEvent) {
    const g = gesture.current;
    if (!g) return;
    const p = point(e);
    if (g.mode === "pencil") g.points.push(p);
    else g.points = [g.points[0], p];
    setCurrentGesture({ ...g });
  }
  function end(e: PointerEvent) {
    const g = gesture.current;
    if (!g) return;
    gesture.current = null;
    setCurrentGesture(null);
    const first = g.points[0],
      last = point(e);
    const dx = last.x - first.x,
      dy = last.y - first.y;
    if (g.mode === "move") {
      if (dx || dy) {
        if (measurements.length > 1) {
          change((next, el) => {
            const all = layerNodes(next);
            for (const m of measurements) moveLayer(all[Number(m.id)], dx, dy, { translate: m.translate });
            return el;
          });
          setMultiple(multiple);
        } else update((el) => moveLayer(el, dx, dy, css));
      }
      return;
    }
    if (g.mode === "resize" && g.initial) {
      const size = g.initial;
      const content = css["box-sizing"] === "content-box";
      const dimension = (keys: string[]) =>
        content ? keys.reduce((sum, k) => sum + (parseFloat(css[k]) || 0), 0) : 0;
      update((el) => {
        el.style.width =
          Math.max(
            1,
            size.width +
              dx -
              dimension(["padding-left", "padding-right", "border-left-width", "border-right-width"]),
          ) + "px";
        el.style.height =
          Math.max(
            1,
            size.height +
              dy -
              dimension(["padding-top", "padding-bottom", "border-top-width", "border-bottom-width"]),
          ) + "px";
      });
      return;
    }
    if (g.mode === "comment") {
      onSelection(name || "Comment", selectedNode ? layerSelector(selectedNode) : undefined);
      pinRequest.current = crypto.randomUUID();
      setAnchor(null);
      setPin(last);
      setComment("");
      frame.current?.contentWindow?.postMessage(
        { designMeasure: 1, id: "", hit: pinRequest.current, ...last },
        "*",
      );
      return;
    }
    change((next) => insertLayer(next, g.mode, [...g.points, last]));
    if (g.mode === "text" || g.mode === "note") {
      setInlineText(g.mode === "text" ? "Text" : "Note");
      setTab("Properties");
    }
  }
  function finishComment() {
    if (!pin || !comment.trim()) return;
    const p = anchor ? { x: pin.x - anchor.x, y: pin.y - anchor.y } : pin;
    change((next) =>
      insertLayer(
        next,
        "comment",
        [p],
        comment.trim(),
        anchor ? layerNodes(next)[Number(anchor.id)] : undefined,
        anchor?.position,
      ),
    );
    setPin(null);
  }
  const delta = currentGesture
    ? {
        x: currentGesture.points.at(-1)!.x - currentGesture.points[0].x,
        y: currentGesture.points.at(-1)!.y - currentGesture.points[0].y,
      }
    : { x: 0, y: 0 };
  const activeBox = box && {
    x: box.x + (currentGesture?.mode === "move" ? delta.x : 0),
    y: box.y + (currentGesture?.mode === "move" ? delta.y : 0),
    width: box.width + (currentGesture?.mode === "resize" ? delta.x : 0),
    height: box.height + (currentGesture?.mode === "resize" ? delta.y : 0),
  };
  const drawBox = currentGesture && isDrawing ? drawingBounds(currentGesture.points) : null;
  // HTML layers get text, border and background colour in one place. SVG keeps
  // its paints in Vector paint below, so the picker is not offered twice.
  const colorProperties =
    selectedNode?.namespaceURI === "http://www.w3.org/2000/svg"
      ? []
      : ["color", "background-color", "border-color"];
  const sourceBytes = useMemo(() => new TextEncoder().encode(source).length, [source]);
  // Colours read from computed style so a value inherited from a rule shows up
  // as a swatch instead of an empty text box. Opacity is part of the colour, so
  // picking writes exactly one declaration.
  function setColor(property: string, value: string) {
    update((el) => el.style.setProperty(property, value));
  }
  function styles(keys: string[]) {
    return keys.map((k) => {
      const inlineValue = selectedNode?.style.getPropertyValue(k) || "";
      const computedValue = css[k] || "";
      const value = inlineValue || computedValue;
      // Only show the colour picker when the property is unset or parses into
      // hex + alpha; leave oklch(), var(), gradients, and multi-side shorthands
      // as plain text fields so touching opacity cannot overwrite them with black.
      if (colorSlot(k) && (value === "" || parseColor(value) !== null)) {
        const pickerId = "prop:" + k;
        return (
          <ColorField
            key={k}
            label={k}
            value={value}
            apply={(v) => setColor(k, v)}
            open={openPicker === pickerId}
            onToggle={() => setOpenPicker((cur) => (cur === pickerId ? null : pickerId))}
            onClose={closePicker}
          />
        );
      }
      if (isImageStyleProperty(k)) {
        const imageValue = inlineValue || (computedValue === "none" ? "" : computedValue);
        return (
          <ImageField
            key={k}
            label={k}
            value={imageValue}
            cssUrl
            artboardBytes={sourceBytes}
            apply={(v) =>
              update((el) => {
                if (v) el.style.setProperty(k, v);
                else if (inlineValue) el.style.removeProperty(k);
                else el.style.setProperty(k, "none");
              })
            }
          />
        );
      }
      return (
        <Field
          key={k}
          label={k}
          value={value}
          apply={(v) => update((el) => el.style.setProperty(k, v))}
        />
      );
    });
  }
  const themeTarget =
    doc.body.firstElementChild?.localName === "svg" && /^\s*(?:<\?xml[^>]*>\s*)?<svg\b/i.test(source)
      ? (doc.body.firstElementChild as SVGElement)
      : doc.documentElement;
  const variables = Array.from(
    new Set([
      "--accent",
      "--background",
      "--foreground",
      ...Array.from(source.matchAll(/(--[\w-]+)\s*:/g), (m) => m[1]),
    ]),
  ).slice(0, 80);
  // The Theme tab edits CSS variables on the artboard root. Anything that names
  // a colour gets the swatch and opacity slider; a value that is not a literal
  // colour (an alias like var(--brand)) stays a text field so it is not lost.
  const themeValue = (k: string) =>
    themeTarget.style.getPropertyValue(k) ||
    Array.from(source.matchAll(/(?:^|[;{\s])(--[\w-]+)\s*:\s*((?:url\([^)]*\)|"[^"]*"|'[^']*'|[^;}])+)/g))
      .find((m) => m[1] === k)?.[2]
      ?.trim() ||
    "";
  const themeApply = (k: string) => (v: string) =>
    change((next, el) => {
      (themeTarget === doc.documentElement
        ? next.documentElement
        : (next.body.firstElementChild as SVGElement)
      ).style.setProperty(k, v);
      return el;
    });
  const inspector = (
    <div className="dl-inspector" aria-label="Layer inspector">
      <nav aria-label="Inspector tabs">
        {tabs.map((t) => (
          <button type="button" key={t} aria-pressed={t === tab} onClick={() => setTab(t)}>
            {t}
          </button>
        ))}
      </nav>
      {tab === "Outline" ? (
        <div className="dl-outline">
          {nodes.map((el, i) => {
            let depth = 0;
            for (let parent = el.parentElement; parent && parent !== doc.body; parent = parent.parentElement)
              depth++;
            return (
              <button
                type="button"
                aria-pressed={selected === String(i) || multiple.includes(String(i))}
                key={i}
                style={{ paddingLeft: 8 + Math.min(12, depth) * 10 }}
                onClick={(e) => {
                  choose(String(i), e.shiftKey || e.metaKey || e.ctrlKey);
                  measure(String(i));
                }}
              >
                <small>{el.localName}</small>
                {layerLabel(el)}
              </button>
            );
          })}
        </div>
      ) : tab === "Code" ? (
        <Field label="Artboard HTML" multiline value={source} apply={onChange} />
      ) : tab === "Theme" ? (
        <>
          <p>
            <small>Click a swatch to open the colour picker and recent picks.</small>
          </p>
          {variables.map((k) => {
            const value = themeValue(k);
            // A value that already parses as a colour always gets the picker; an
            // unset one only when its name says colour, so `--line-height` stays
            // a text field.
            const picker = parseColor(value) !== null || (value === "" && colorVariable(k));
            const imagePicker = !picker && isImageThemeVariable(k, value);
            const pickerId = "theme:" + k;
            return picker ? (
              <ColorField
                key={k}
                label={k}
                value={value}
                apply={themeApply(k)}
                open={openPicker === pickerId}
                onToggle={() => setOpenPicker((cur) => (cur === pickerId ? null : pickerId))}
                onClose={closePicker}
              />
            ) : imagePicker ? (
              <ImageField
                key={k}
                label={k}
                value={value}
                cssUrl
                artboardBytes={sourceBytes}
                apply={themeApply(k)}
              />
            ) : (
              <Field key={k} label={k} value={value} apply={themeApply(k)} />
            );
          })}
        </>
      ) : selectedNode ? (
        <div key={selected}>
          <header>
            {multiple.length > 1 ? multiple.length + " layers selected" : name}{" "}
            <small>{selectedNode.localName}</small>
          </header>
          {tab === "Properties" ? (
            <>
              <Field
                label="Layer name"
                value={selectedNode.getAttribute("data-layer-name") || ""}
                apply={(v) => update((el) => el.setAttribute("data-layer-name", v))}
              />
              {selectedNode.localName === "img" && (
                <ImageField
                  label="Image source"
                  value={selectedNode.getAttribute("src") || ""}
                  artboardBytes={sourceBytes}
                  apply={(v) =>
                    update((el) => {
                      if (v) el.setAttribute("src", v);
                      else el.removeAttribute("src");
                    })
                  }
                />
              )}
              {selectedNode.localName === "image" &&
                selectedNode.namespaceURI === "http://www.w3.org/2000/svg" && (
                  <ImageField
                    label="Image source"
                    value={
                      selectedNode.getAttribute("href") ||
                      selectedNode.getAttribute("xlink:href") ||
                      ""
                    }
                    artboardBytes={sourceBytes}
                    apply={(v) =>
                      update((el) => {
                        el.removeAttribute("xlink:href");
                        if (v) el.setAttribute("href", v);
                        else el.removeAttribute("href");
                      })
                    }
                  />
                )}
              {!selectedNode.children.length &&
                selectedNode.localName !== "img" &&
                !(selectedNode.localName === "image" && selectedNode.namespaceURI === "http://www.w3.org/2000/svg") && (
                <Field
                  label="Text"
                  multiline
                  value={selectedNode.textContent || ""}
                  apply={(v) =>
                    update((el) => {
                      el.textContent = v;
                    })
                  }
                />
              )}
              {colorProperties.length > 0 && (
                <fieldset className="dl-group dl-colors">
                  <legend>Colors</legend>
                  {styles(colorProperties)}
                </fieldset>
              )}
              {styles(appearance)}
              {Object.entries(propertyGroups).map(([group, keys]) => (
                <details key={group}><summary>{group}</summary>{styles(keys)}</details>
              ))}
              {selectedNode.namespaceURI === "http://www.w3.org/2000/svg" && (
                <details><summary>Vector paint</summary>{styles(["fill", "fill-opacity", "stroke", "stroke-width", "stroke-opacity", "stroke-dasharray", "stroke-linecap", "stroke-linejoin"])}</details>
              )}
              <details><summary>Links and accessibility</summary>
                {[
                  ["Prototype destination", "data-navigate"], ["Accessible name", "aria-label"], ["Tooltip", "title"],
                  ...(selectedNode.localName === "img" ? [["Alternative text", "alt"]] : []),
                  ...(selectedNode.localName === "a" ? [["Link destination", "href"]] : []),
                ].map(([label, attribute]) => (
                  <Field key={attribute} label={label} value={selectedNode.getAttribute(attribute) || ""}
                    apply={(value) => update(el => {
                      if (value || attribute === "alt") el.setAttribute(attribute, value);
                      else el.removeAttribute(attribute);
                    })} />
                ))}
              </details>
              <div className="dl-actions">
                {[
                  "Cut",
                  "Copy",
                  "Paste",
                  "Duplicate",
                  "Delete",
                  "Forward",
                  "Backward",
                  "Copy styles",
                  "Paste styles",
                  ...(measurements.length > 1
                    ? arrangementActions.filter((k) => !k.startsWith("Distribute") || measurements.length > 2)
                    : []),
                  ...(multiple.length > 1 &&
                  multiple.every((id) => nodes[Number(id)]?.parentElement === selectedNode.parentElement)
                    ? ["Group"]
                    : []),
                  ...(selectedNode.hasAttribute("data-layer-group") ? ["Ungroup"] : []),
                ].map((k) => (
                  <button
                    type="button"
                    key={k}
                    disabled={k === "Paste styles" && !hasStyle && copiedStyle === null}
                    onClick={() => action(k)}
                  >
                    {k}
                  </button>
                ))}
              </div>
            </>
          ) : (
            <>
              {styles(layout)}
              {selectedNode.hasAttribute("points") && (
                <Field
                  label="Vector points"
                  multiline
                  value={selectedNode.getAttribute("points") || ""}
                  apply={(v) => update((el) => el.setAttribute("points", v))}
                />
              )}
              {selectedNode.localName === "path" && (
                <Field
                  label="Path data"
                  multiline
                  value={selectedNode.getAttribute("d") || ""}
                  apply={(v) => update((el) => el.setAttribute("d", v))}
                />
              )}
              <Field
                label="Crop insets"
                value={selectedNode.style.clipPath.match(/^inset\((.*)\)$/)?.[1] || ""}
                apply={(v) =>
                  update((el) => {
                    el.style.clipPath = v.trim() ? "inset(" + v.trim() + ")" : "";
                  })
                }
              />
              <Field
                label="Inline CSS"
                multiline
                value={selectedNode.style.cssText}
                apply={(v) =>
                  update((el) => {
                    el.style.cssText = v;
                  })
                }
              />
            </>
          )}
        </div>
      ) : (
        <p>Select a layer on the artboard or in Outline.</p>
      )}
    </div>
  );
  return (
    <div
      className="dl-root"
      tabIndex={-1}
      ref={root}
      style={{ width: width * zoom, height: height * zoom }}
      onKeyDown={key}
      onPointerMove={move}
      onPointerUp={end}
      onPointerCancel={() => {
        gesture.current = null;
        setCurrentGesture(null);
      }}
    >
      <iframe
        ref={frame}
        title={title || "Editable artboard"}
        className="design-board-frame"
        sandbox="allow-scripts"
        referrerPolicy="no-referrer"
        srcDoc={framed}
        style={{
          width,
          height,
          transform: `scale(${zoom})`,
          pointerEvents: tool === "hand" || isDrawing || currentGesture ? "none" : undefined,
        }}
      />
      {isDrawing && <div className="dl-draw" onPointerDown={(e) => start(e, tool)} />}
      {drawBox && ["pencil", "line", "arrow"].includes(tool) && currentGesture && (
        <svg
          className="dl-stroke"
          width={width * zoom}
          height={height * zoom}
          viewBox={`0 0 ${width} ${height}`}
        >
          <polyline
            points={currentGesture.points.map((p) => p.x + "," + p.y).join(" ")}
            stroke="#635bdb"
            strokeWidth="3"
            strokeLinejoin="round"
            strokeLinecap="round"
            fill="none"
          />
        </svg>
      )}
      {drawBox && !["pencil", "line", "arrow"].includes(tool) && (
        <div
          className="dl-sketch"
          style={{
            left: drawBox.x * zoom,
            top: drawBox.y * zoom,
            width: drawBox.width * zoom,
            height: drawBox.height * zoom,
            borderRadius: tool === "oval" ? "50%" : 0,
          }}
        />
      )}
      {tool === "select" &&
        measurements
          .filter((m) => m.id !== selected)
          .map((m) => (
            <div
              key={m.id}
              className="dl-selection"
              style={{
                left: m.box.x * zoom,
                top: m.box.y * zoom,
                width: m.box.width * zoom,
                height: m.box.height * zoom,
              }}
            />
          ))}
      {tool === "select" && activeBox && selectedNode && (
        <div
          className="dl-selection"
          style={{
            left: activeBox.x * zoom,
            top: activeBox.y * zoom,
            width: Math.max(1, activeBox.width * zoom),
            height: Math.max(1, activeBox.height * zoom),
          }}
        >
          {(["move", "resize"] as const).map((mode) => (
            <button
              type="button"
              key={mode}
              className={"dl-" + mode}
              title={mode === "move" ? "Move layer" : "Resize layer"}
              aria-label={mode === "move" ? "Move layer" : "Resize layer"}
              onPointerDown={(e) => start(e, mode)}
            >
              {mode === "move" ? "✥" : ""}
            </button>
          ))}
        </div>
      )}
      {inlineText !== null && box && (
        <textarea
          className="dl-inline"
          aria-label="Edit layer text"
          value={inlineText}
          style={{
            left: box.x * zoom,
            top: box.y * zoom,
            width: Math.max(65, box.width * zoom),
            height: Math.max(28, box.height * zoom),
            fontSize: Math.max(12, (parseFloat(css["font-size"]) || 16) * zoom),
          }}
          autoFocus
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => setInlineText(e.target.value)}
          onBlur={() => {
            if (inlineText !== selectedNode?.textContent)
              update((el) => {
                el.textContent = inlineText;
              });
            setInlineText(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.stopPropagation();
              setInlineText(null);
            } else if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              e.currentTarget.blur();
            }
          }}
        />
      )}
      {pin && (
        <form
          className="dl-pin"
          style={{
            left: Math.max(0, Math.min(pin.x * zoom, width * zoom - 172)),
            top: Math.max(0, Math.min(pin.y * zoom, height * zoom - 78)),
          }}
          onSubmit={(e) => {
            e.preventDefault();
            finishComment();
          }}
        >
          <input
            aria-label="Comment text"
            placeholder="Add a comment"
            value={comment}
            autoFocus
            onChange={(e) => setComment(e.target.value)}
          />
          <button type="submit" disabled={!comment.trim()}>
            Add comment
          </button>
          <button type="button" onClick={() => setPin(null)}>
            Cancel
          </button>
        </form>
      )}
      {inspectorHost
        ? createPortal(inspector, inspectorHost)
        : inspectorHost === undefined && selectedNode && <div className="dl-fallback">{inspector}</div>}
    </div>
  );
}
