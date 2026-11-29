import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent } from "react";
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
  parseColor,
  snapPoint,
} from "./designLayerGeometry.ts";
import type { MeasuredLayer } from "./designLayerGeometry.ts";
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
// Recently picked colours, kept for the session so a palette is a click away.
let recentColors: string[] = [];
const presetColors = ["#ffffff", "#181818", "#635bdb", "#80ceca", "#e0533d", "#f2b705"];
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
}: {
  label: string;
  value: string;
  apply: (value: string) => void;
}) {
  const parsed = parseColor(value);
  const [hex, setHex] = useState(parsed?.hex ?? "#000000");
  const [alpha, setAlpha] = useState(String(Math.round(parsed?.alpha ?? 100)));
  const [text, setText] = useState(value);
  useEffect(() => {
    const next = parseColor(value);
    setHex(next?.hex ?? "#000000");
    setAlpha(String(Math.round(next?.alpha ?? 100)));
    setText(value);
  }, [value]);
  const commit = (nextHex: string, nextAlpha: string) => {
    const a = Number.parseFloat(nextAlpha);
    const value = colorValue(nextHex, Number.isFinite(a) ? a : 100);
    setText(value);
    apply(value);
    recentColors = [nextHex, ...recentColors.filter((c) => c !== nextHex)].slice(0, 6);
  };
  // Picking a swatch or colour on a transparent/unset layer (such as a heading
  // whose computed background-color is rgba(0, 0, 0, 0) or an SVG paint of
  // none) paints at full opacity instead of silently writing alpha 0.
  const pickHex = (nextHex: string) => {
    const nextAlpha = Number.parseFloat(alpha) > 0 ? alpha : "100";
    setHex(nextHex);
    if (nextAlpha !== alpha) setAlpha(nextAlpha);
    commit(nextHex, nextAlpha);
  };
  const isClear = !parsed || parsed.alpha === 0;
  return (
    <div className={"dl-field dl-color" + (isClear ? " is-unset" : "")}>
      <span>{label}</span>
      <div className="dl-color-row">
        <input
          type="color"
          aria-label={label + " swatch"}
          value={hex}
          onChange={(e) => pickHex(e.target.value)}
        />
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
              setText("");
              apply("");
              return;
            }
            const next = parseColor(typed);
            if (next) commit(next.hex, String(next.alpha));
            else setText(value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              setText(value);
              e.stopPropagation();
            }
          }}
        />
        <input
          type="range"
          min="0"
          max="100"
          step="1"
          aria-label={label + " opacity"}
          title="Opacity %"
          value={alpha}
          onChange={(e) => {
            setAlpha(e.target.value);
            commit(hex, e.target.value);
          }}
        />
        <output aria-label={label + " opacity value"}>{Math.round(Number(alpha) || 0)}%</output>
      </div>
      <div className="dl-swatches">
        {Array.from(new Set([...recentColors, ...presetColors])).map((c) => (
          <button
            type="button"
            key={c}
            aria-label={label + " " + c}
            title={c}
            aria-pressed={c === hex && text !== "" && Number(alpha) > 0}
            style={{ background: c }}
            onClick={() => pickHex(c)}
          />
        ))}
        <button
          type="button"
          className="dl-swatch-none"
          aria-label={label + " none"}
          title="None"
          aria-pressed={text === "" || isClear}
          onClick={() => {
            setText("");
            apply("");
          }}
        >
          ⊘
        </button>
      </div>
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
  // Colours read from computed style so a value inherited from a rule shows up
  // as a swatch instead of an empty text box. Opacity is part of the colour, so
  // picking writes exactly one declaration.
  function setColor(property: string, value: string) {
    update((el) => el.style.setProperty(property, value));
  }
  function styles(keys: string[]) {
    return keys.map((k) => {
      const value = selectedNode?.style.getPropertyValue(k) || css[k] || "";
      // Only show the colour picker when the property is unset or parses into
      // hex + alpha; leave oklch(), var(), gradients, and multi-side shorthands
      // as plain text fields so touching opacity cannot overwrite them with black.
      if (colorSlot(k) && (value === "" || parseColor(value) !== null))
        return (
          <ColorField
            key={k}
            label={k}
            value={value}
            apply={(v) => setColor(k, v)}
          />
        );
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
    Array.from(source.matchAll(/(--[\w-]+)\s*:\s*([^;}]+)/g))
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
            <small>Colour variables get a swatch and an opacity slider.</small>
          </p>
          {variables.map((k) => {
            const value = themeValue(k);
            // A value that already parses as a colour always gets the picker; an
            // unset one only when its name says colour, so `--line-height` stays
            // a text field.
            const picker = parseColor(value) !== null || (value === "" && colorVariable(k));
            return picker ? (
              <ColorField key={k} label={k} value={value} apply={themeApply(k)} />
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
              {!selectedNode.children.length && (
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
