import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent } from "react";
import { designName, designWhere } from "./rightPanelModel";
import {
  artboardPath,
  artboardsOnPage,
  canvasBounds,
  designFolder,
  fitZoom,
  parseCanvas,
  resolveArtboardLink,
  ZOOM_MAX,
  ZOOM_MIN,
  wheelZoom,
} from "./designCanvas";
import { designManifest, designTools } from "./designManifest";
import { useDesignWorkspace, type DesignBackend } from "./designWorkspace";
import { DesignToolIcon } from "./DesignToolIcon";
import { DesignHistory } from "./DesignHistory";
import { DesignLayers } from "./DesignLayers";
import { publishDesignContext } from "./designContext";
import "./design-editor.css";

type Props = {
  designPath?: string;
  cwd?: string | null;
  host?: string;
  active?: boolean;
  backend?: DesignBackend | null;
  pinned?: boolean;
};

// Open/closed is a user preference, not a reaction to selection: selecting a
// layer never opens the Inspector, and closing it keeps it closed.
const INSPECTOR_OPEN_KEY = "apex-design-inspector-open";
// At this stage width the Inspector becomes a right-hand column instead of a
// bottom sheet. Either way it overlays the canvas, so Fit and zoom never move.
export const INSPECTOR_SIDE_MIN_WIDTH = 600;
// Sizes the person drags are remembered per layout and clamped to the stage so
// the canvas never disappears behind the panel.
const INSPECTOR_SHEET_KEY = "apex-design-inspector-sheet";
const INSPECTOR_SIDE_KEY = "apex-design-inspector-side";
export const INSPECTOR_SHEET_MIN = 136;
export const INSPECTOR_SIDE_MIN = 200;
export const INSPECTOR_SIDE_MAX = 480;
function readSize(key: string, min: number, max: number) {
  try {
    const n = Number(localStorage.getItem(key));
    return Number.isFinite(n) && n >= min && n <= max ? Math.round(n) : 0;
  } catch {
    return 0;
  }
}
function saveSize(key: string, value: number) {
  try {
    if (value > 0) localStorage.setItem(key, String(Math.round(value)));
    else localStorage.removeItem(key);
  } catch {
    // The panel still resizes for this session when storage is unavailable.
  }
}
function readInspectorOpen() {
  try {
    return localStorage.getItem(INSPECTOR_OPEN_KEY) === "true";
  } catch {
    return false;
  }
}

export function DesignPanel(props: Props) {
  if (!props.designPath)
    return (
      <section className="design-panel">
        <div className="design-empty">
          <p>No design open.</p>
          <p className="design-hint">
            Open one from Artifacts, or from the message that made it.
          </p>
        </div>
      </section>
    );
  return (
    <Editor
      key={JSON.stringify([props.host, props.cwd, props.designPath])}
      {...props}
      designPath={props.designPath}
    />
  );
}

function Editor({
  designPath,
  cwd = null,
  backend,
  pinned,
  host = "",
  active = true,
}: Props & { designPath: string }) {
  const work = useDesignWorkspace(designPath, cwd, host, backend);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [revision, setRevision] = useState<number | null>(null);
  const historical = work.revisions.find((row) => row.id === revision);
  const files = historical?.files ?? work.files;
  const raw = files["canvas.json"];
  const canvas = useMemo(() => parseCanvas(raw ?? "{}"), [raw]);
  const [pageId, setPage] = useState("");
  const page = canvas.pages.find((p) => p.id === pageId) ?? canvas.pages[0];
  const boards = useMemo(
    () => artboardsOnPage(canvas, page?.id ?? ""),
    [canvas, page],
  );
  const [boardId, setBoard] = useState("");
  const board = boards.find((b) => b.id === boardId) ?? boards[0];
  const [playing, setPlaying] = useState("");
  const [fill, setFill] = useState(false);
  const [viewport, setViewport] = useState({ w: 1, h: 1 });
  const [spacePan, setSpacePan] = useState(false);
  const boardDrag = useRef<{
    id: string;
    x: number;
    y: number;
    boardX: number;
    boardY: number;
  } | null>(null);
  const [prototype, setPrototype] = useState(false);
  const [tool, setTool] = useState("select");
  const [selectedLayer, setSelectedLayer] = useState<{boardId: string; label: string; path: string} | null>(null);
  const selection = selectedLayer?.boardId === board?.id ? selectedLayer : null;
  const [inspect, setInspectState] = useState(readInspectorOpen);
  const setInspect = useCallback((open: boolean) => {
    setInspectState(open);
    try {
      localStorage.setItem(INSPECTOR_OPEN_KEY, String(open));
    } catch {
      // The panel still toggles for this session when storage is unavailable.
    }
  }, []);
  const [inspectorHost, setInspectorHost] = useState<HTMLElement | null>(null);
  const [cover, setCover] = useState({ w: 0, h: 0 });
  const [sheetSize, setSheetSize] = useState(() => readSize(INSPECTOR_SHEET_KEY, INSPECTOR_SHEET_MIN, 4000));
  const [sideSize, setSideSize] = useState(() => readSize(INSPECTOR_SIDE_KEY, INSPECTOR_SIDE_MIN, INSPECTOR_SIDE_MAX));
  const [frame, setFrame] = useState({ w: 0, h: 0 });
  const grip = useRef<{ kind: "sheet" | "side"; start: number; size: number } | null>(null);
  const [manage, setManage] = useState(false);
  const [menu, setMenu] = useState(false);
  const [notice, setNotice] = useState("");
  const [zoom, setZoom] = useState(0.5);
  const [fitView, setFitView] = useState(true);
  const [grid, setGrid] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const drag = useRef<{
    x: number;
    y: number;
    left: number;
    top: number;
  } | null>(null);
  const shown = prototype && board ? [board] : boards;
  const bounds = canvasBounds(shown);
  // Leading offset that keeps a zoom-out anchored once scrolling reaches the
  // start of the canvas. Fit clears it.
  const [pad, setPad] = useState({ x: 0, y: 0 });
  const fit = useCallback(() => {
    const el = stage.current;
    setPad({ x: 0, y: 0 });
    if (el)
      setZoom(
        fitZoom(
          { x: 0, y: 0, w: bounds.w, h: bounds.h },
          { w: el.clientWidth, h: el.clientHeight },
          48,
        ),
      );
  }, [bounds.w, bounds.h]);
  useEffect(() => {
    if (!stage.current) return;
    const resize = () => {
      const el = stage.current;
      if (!el) return;
      setFrame({ w: el.clientWidth, h: el.clientHeight });
      setViewport({
        w: Math.max(1, el.clientWidth - 32),
        h: Math.max(1, el.clientHeight - 56),
      });
      if (fitView) fit();
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(stage.current);
    return () => observer.disconnect();
  }, [fit, fitView]);
  const side = viewport.w + 32 >= INSPECTOR_SIDE_MIN_WIDTH;
  // Limits follow the stage, so a remembered size can never swallow the canvas
  // when the window or the pane gets smaller.
  const grips = {
    sheet: [INSPECTOR_SHEET_MIN, Math.max(INSPECTOR_SHEET_MIN, Math.round(frame.h * 0.9))] as const,
    side: [
      INSPECTOR_SIDE_MIN,
      Math.max(INSPECTOR_SIDE_MIN, Math.min(INSPECTOR_SIDE_MAX, Math.round(frame.w * 0.7))),
    ] as const,
  };
  const sheetPx = sheetSize && frame.h ? Math.min(sheetSize, grips.sheet[1]) : 0;
  const sidePx = sideSize && frame.w ? Math.min(sideSize, grips.side[1]) : 0;
  const resizeInspector = (kind: "sheet" | "side", px: number) => {
    const [lo, hi] = grips[kind];
    const next = Math.round(Math.min(hi, Math.max(lo, px)));
    if (kind === "sheet") setSheetSize(next);
    else setSideSize(next);
    saveSize(kind === "sheet" ? INSPECTOR_SHEET_KEY : INSPECTOR_SIDE_KEY, next);
  };
  const resetInspectorSize = () => {
    if (side) {
      setSideSize(0);
      saveSize(INSPECTOR_SIDE_KEY, 0);
    } else {
      setSheetSize(0);
      saveSize(INSPECTOR_SHEET_KEY, 0);
    }
  };
  // An unsized panel still has a real height or width; measure it so the first
  // drag continues from where the panel already is instead of jumping.
  const gripBase = () => {
    const rect = inspectorHost?.getBoundingClientRect();
    if (side) return sidePx || Math.round(rect?.width || 0);
    return sheetPx || Math.round(rect?.height || 0);
  };
  const gripDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture?.(e.pointerId);
    grip.current = {
      kind: side ? "side" : "sheet",
      start: side ? e.clientX : e.clientY,
      size: gripBase(),
    };
  };
  // The grip sits on the panel's inner edge, so dragging towards the canvas
  // (up or left) makes the panel bigger.
  const gripMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const g = grip.current;
    if (!g) return;
    resizeInspector(g.kind, g.size - ((g.kind === "side" ? e.clientX : e.clientY) - g.start));
  };
  const gripEnd = () => {
    grip.current = null;
  };
  const gripKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const kind = side ? "side" : "sheet";
    const step = e.shiftKey ? 64 : 16;
    const key = e.key;
    if (key === "ArrowUp" || key === "ArrowLeft" || key === "ArrowDown" || key === "ArrowRight") {
      e.preventDefault();
      const grow = key === "ArrowUp" || key === "ArrowLeft";
      resizeInspector(kind, gripBase() + (grow ? step : -step));
    } else if (key === "Home" || key === "End") {
      e.preventDefault();
      resizeInspector(kind, grips[kind][key === "Home" ? 0 : 1]);
    } else if (key === "Enter" || key === " ") {
      e.preventDefault();
      resetInspectorSize();
    }
  };
  const covering = inspect && !prototype && !!inspectorHost;
  useEffect(() => {
    if (!inspectorHost) return setCover({ w: 0, h: 0 });
    const measure = () =>
      setCover({ w: inspectorHost.offsetWidth, h: inspectorHost.offsetHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(inspectorHost);
    return () => observer.disconnect();
  }, [inspectorHost]);
  // The Inspector overlays the canvas. When it would hide the selected layer,
  // scroll just enough to show it; the extra scroll padding above makes room.
  useEffect(() => {
    if (!covering || !selection || !inspectorHost) return;
    const frame = requestAnimationFrame(() => {
      const el = scroll.current;
      const box = stage.current?.querySelector(
        ".design-board.selected .dl-selection",
      );
      if (!el || !box) return;
      const b = box.getBoundingClientRect();
      const p = inspectorHost.getBoundingClientRect();
      const s = el.getBoundingClientRect();
      const gap = 12;
      if (side) {
        const left = Math.min(b.right - (p.left - gap), b.left - (s.left + gap));
        if (b.right > p.left - gap && left > 0) el.scrollBy({ left });
      } else {
        const top = Math.min(b.bottom - (p.top - gap), b.top - (s.top + gap));
        if (b.bottom > p.top - gap && top > 0) el.scrollBy({ top });
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [covering, selection, inspectorHost, side, cover.w, cover.h]);
  // Pinch and ⌘/Ctrl+scroll zoom around the pointer. Several wheel events can
  // arrive before React renders, so track the target zoom in a ref and keep
  // the canvas point under the pointer fixed once the new zoom is laid out.
  const zoomTarget = useRef(zoom);
  const rendered = useRef(zoom);
  const zoomAnchor = useRef<{ x: number; y: number; px: number; py: number } | null>(null);
  const zoomAt = useCallback((clientX: number, clientY: number, deltaY: number) => {
    const canvasEl = scroll.current?.querySelector(".design-canvas");
    if (!canvasEl) return;
    const next = wheelZoom(zoomTarget.current, deltaY);
    if (next === zoomTarget.current) return;
    const r = canvasEl.getBoundingClientRect();
    zoomAnchor.current = {
      x: clientX,
      y: clientY,
      px: (clientX - r.left) / rendered.current,
      py: (clientY - r.top) / rendered.current,
    };
    zoomTarget.current = next;
    setFitView(false);
    setZoom(next);
  }, []);
  useLayoutEffect(() => {
    rendered.current = zoom;
    zoomTarget.current = zoom;
    const a = zoomAnchor.current;
    zoomAnchor.current = null;
    const el = scroll.current;
    const canvasEl = el?.querySelector(".design-canvas");
    if (!a || !el || !canvasEl) return;
    const r = canvasEl.getBoundingClientRect();
    // Positive shift moves content left/up: spend the offset first, then
    // scroll. Negative shift scrolls back first, then grows the offset.
    const settle = (shift: number, offset: number, scrolled: number) => {
      const fromOffset = shift > 0 ? Math.min(offset, shift) : Math.max(-scrolled, shift);
      return shift > 0
        ? { offset: offset - fromOffset, scroll: shift - fromOffset }
        : { offset: offset - (shift - fromOffset), scroll: fromOffset };
    };
    const h = settle(r.left + a.px * zoom - a.x, pad.x, el.scrollLeft);
    const v = settle(r.top + a.py * zoom - a.y, pad.y, el.scrollTop);
    el.scrollLeft += h.scroll;
    el.scrollTop += v.scroll;
    if (h.offset !== pad.x || v.offset !== pad.y) setPad({ x: h.offset, y: v.offset });
  }, [zoom, pad.x, pad.y]);
  const hasCanvas = work.ready && boards.length > 0;
  useEffect(() => {
    const el = scroll.current;
    if (!el) return;
    // React's onWheel is passive, so it can't stop the default scroll.
    const wheel = (e: WheelEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
      zoomAt(e.clientX, e.clientY, e.deltaY * unit);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [hasCanvas, zoomAt]);
  const zoomBy = (delta: number) => {
    setFitView(false);
    setZoom((z) =>
      Math.max(
        ZOOM_MIN,
        Math.min(ZOOM_MAX, Math.round((z + delta) * 100) / 100),
      ),
    );
  };
  useEffect(() => {
    if (!active || !work.ready) return;
    const referenced = new Set([
      "canvas.json",
      ...canvas.artboards.map((board) => board.file),
    ]);
    const snapshot = Object.fromEntries(
      Object.entries(files)
        .filter(([file]) => referenced.has(file))
        .map(([file, source]) => [
          file === "canvas.json"
            ? designPath
            : artboardPath(designFolder(designPath), file),
          source,
        ]),
    );
    return publishDesignContext({
      host,
      cwd,
      designPath,
      pageId: page?.id ?? "",
      artboardId: board?.id ?? null,
      selection: selection && { label: selection.label, path: selection.path },
      dirty: !historical && work.dirty,
      files: snapshot,
    });
  }, [
    active,
    host,
    cwd,
    designPath,
    files,
    historical,
    work.dirty,
    work.ready,
    canvas.artboards,
    page?.id,
    board?.id,
    selection,
  ]);

  function editManifest(
    change: (m: ReturnType<typeof designManifest>) => void,
    sources: Record<string, string> = {},
  ) {
    if (!raw || canvas.problems.length) return;
    const manifest = designManifest(raw);
    change(manifest);
    work.edit({ ...sources, "canvas.json": manifest.serialize() });
  }
  const valid =
    !historical &&
    work.ready &&
    work.capable &&
    !canvas.problems.length &&
    !!backend?.designSave &&
    !!cwd;
  function changeBoard(values: Record<string, unknown>, id = board?.id) {
    if (!board) return;
    editManifest((m) => {
      const entry = m.boards.find(
        (b, index) => (b.id || "board-" + (index + 1)) === id,
      );
      if (entry) Object.assign(entry, values);
    });
  }
  function addBoard() {
    const id = "board-" + crypto.randomUUID().slice(0, 8);
    const file = id + ".dc.html";
    editManifest(
      (m) =>
        m.boards.push({
          id,
          file,
          page: page.id,
          x: boards.length ? bounds.x + bounds.w + 80 : 0,
          y: 0,
          w: 390,
          h: 844,
          is_interactive: true,
        }),
      {
        [file]:
          '<!doctype html><html><head><meta charset="utf-8"><style>body{margin:0;background:white;color:#181818;font:16px system-ui;min-height:100vh}</style></head><body></body></html>',
      },
    );
    setBoard(id);
    setPlaying("");
    setPrototype(false);
    setTool("select");
    setManage(true);
  }
  function fitBoard() {
    if (!board || !stage.current || !scroll.current) return;
    const el = stage.current;
    const scale = fitZoom(board, { w: el.clientWidth, h: el.clientHeight }, 48);
    setFitView(false);
    setZoom(scale);
    requestAnimationFrame(() =>
      scroll.current?.scrollTo(
        (board.x - bounds.x) * scale,
        (board.y - bounds.y) * scale,
      ),
    );
  }
  const editView = useRef<{
    page: string;
    board: string;
    zoom: number;
    auto: boolean;
    x: number;
    y: number;
    pad: { x: number; y: number };
  } | null>(null);
  function rememberView() {
    if (editView.current) return;
    editView.current = {
      page: page?.id ?? "",
      board: board?.id ?? "",
      zoom,
      auto: fitView,
      x: scroll.current?.scrollLeft ?? 0,
      y: scroll.current?.scrollTop ?? 0,
      // Prototype fits, which clears the leading offset; bring it back too.
      pad,
    };
  }
  function returnToCanvas() {
    if (document.fullscreenElement === panel.current)
      void document.exitFullscreen().catch(() => {});
    setPrototype(false);
    setPlaying("");
    const view = editView.current;
    editView.current = null;
    if (!view) return;
    setPage(view.page);
    setBoard(view.board);
    setFitView(view.auto);
    setZoom(view.zoom);
    setPad(view.pad);
    requestAnimationFrame(() => scroll.current?.scrollTo(view.x, view.y));
  }
  function focusBoard(id: string) {
    rememberView();
    setBoard(id);
    setPrototype(true);
    setPlaying("");
    setFitView(true);
    if (panel.current?.requestFullscreen)
      void panel.current.requestFullscreen().catch(() => {});
  }
  function chooseTool(id: string) {
    if (id === "artboard") {
      if (canvas.artboards.length < 64) addBoard();
      return;
    }
    setPlaying("");
    setPrototype(false);
    setTool(id === tool ? "select" : id);
    if (id === "comment") setInspect(true);
  }
  function navigate(from: string, file: string) {
    const target = resolveArtboardLink(from, file);
    const next = canvas.artboards.find((b) => b.file.replaceAll("\\", "/") === target);
    if (!next || (!prototype && !playing)) return;
    setPage(next.page);
    setBoard(next.id);
    setPlaying(next.id);
    setSelectedLayer(null);
  }
  function panStart(e: ReactPointerEvent<HTMLDivElement>) {
    if ((!spacePan && tool !== "hand") || !scroll.current || prototype) return;
    // A board in Play keeps its own clicks even while Hand is the active tool.
    if ((e.target as HTMLElement).closest(".design-board.is-live")) return;
    drag.current = {
      x: e.clientX,
      y: e.clientY,
      left: scroll.current.scrollLeft,
      top: scroll.current.scrollTop,
    };
    e.currentTarget.setPointerCapture(e.pointerId);
  }
  function panMove(e: ReactPointerEvent<HTMLDivElement>) {
    if (drag.current && scroll.current)
      scroll.current.scrollTo(
        drag.current.left - e.clientX + drag.current.x,
        drag.current.top - e.clientY + drag.current.y,
      );
  }
  async function exportBoard(
    format: "html" | "pdf" | "png" | "jpeg",
    all: boolean,
  ) {
    const entries = all ? boards : board ? [board] : [];
    try {
      for (const item of entries) {
        const source = files[item.file];
        const shell = window.apexDeck?.shell;
        if (!source || !shell)
          throw new Error(
            "Export needs the desktop app and a loaded artboard.",
          );
        const name = item.file.replace(/\.dc\.html$/i, "") + "." + format;
        if (format === "html") await shell.exportFile(name, source);
        else await shell.exportDesign(name, source, format, item.w, item.h);
      }
      setNotice("Exported " + entries.length + " to Downloads.");
    } catch (e) {
      setNotice(String(e));
    }
    setMenu(false);
  }
  return (
    <section
      ref={panel}
      className="design-panel de-editor"
      aria-label="Design editor"
      tabIndex={-1}
      onKeyUp={(e) => {
        if (e.code === "Space") setSpacePan(false);
      }}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) setSpacePan(false);
      }}
      onKeyDown={(e) => {
        if (e.defaultPrevented) return;
        const target = e.target as HTMLElement;
        const key = e.key.toLowerCase(),
          mod = e.metaKey || e.ctrlKey;
        const input = target.closest("input") as HTMLInputElement | null;
        const nonTextInput =
          input && ["range", "color", "checkbox", "radio"].includes(input.type);
        if (
          target.closest("input,textarea,select,[contenteditable=true]")
        ) {
          if (!historical && mod && key === "z" && nonTextInput) {
            e.preventDefault();
            work.travel(e.shiftKey ? "redo" : "undo");
          }
          return;
        }
        if (e.code === "Space" && e.target === panel.current) {
          e.preventDefault();
          setSpacePan(true);
        } else if (mod && e.code === "Backslash") {
          e.preventDefault();
          setInspect(!inspect);
        } else if (e.shiftKey && e.code === "Digit2") {
          e.preventDefault();
          fitBoard();
        } else if (e.shiftKey && e.code === "Digit1") {
          e.preventDefault();
          setFitView(true);
          fit();
        } else if (mod && key === "s") {
          e.preventDefault();
          void work.save();
        } else if (!historical && mod && key === "z") {
          e.preventDefault();
          work.travel(e.shiftKey ? "redo" : "undo");
        } else if (mod && ["0", "=", "+", "-"].includes(key)) {
          e.preventDefault();
          if (key === "0") {
            setFitView(true);
            fit();
          } else zoomBy(key === "-" ? -0.1 : 0.1);
        } else if (key === "escape") {
          returnToCanvas();
          setMenu(false);
          setTool("select");
        } else if (!mod && valid) {
          const shortcut = (e.shiftKey ? "⇧" : "") + key.toUpperCase();
          const entry = designTools.find((t) => t[2] === shortcut);
          if (entry) {
            e.preventDefault();
            chooseTool(entry[0]);
          } else if (shortcut === "⇧G") setGrid(!grid);
        }
      }}
    >
      <div className="design-head">
        <div>
          <span className="design-title" title={designPath}>
            {designName(designPath)}
          </span>
          <span className="design-path">
            {designWhere(designPath)}{" "}
            {pinned && <span title={cwd ?? ""}>· pinned</span>}
          </span>
        </div>
        <button
          disabled={!work.ready}
          aria-expanded={historyOpen}
          onClick={() => {
            setHistoryOpen(!historyOpen);
            if (historyOpen) setRevision(null);
          }}
        >
          History
        </button>
        <button
          disabled={!work.ready}
          aria-expanded={menu}
          onClick={() => setMenu(!menu)}
          aria-label="Export design"
        >
          Export
        </button>
      </div>
      {historyOpen && (
        <DesignHistory
          files={files}
          revisions={work.revisions}
          selected={revision}
          choose={setRevision}
          restore={() => {
            if (historical) {
              work.edit(historical.files);
              setRevision(null);
            }
          }}
        />
      )}
      {menu && (
        <div className="de-menu">
          {(["png", "jpeg", "pdf", "html"] as const).map((format) => (
            <div key={format}>
              <button
                disabled={!board}
                onClick={() => void exportBoard(format, false)}
              >
                Artboard · {format.toUpperCase()}
              </button>
              <button
                disabled={!boards.length}
                onClick={() => void exportBoard(format, true)}
              >
                Page · {format.toUpperCase()}
              </button>
            </div>
          ))}
        </div>
      )}
      <div className="design-toolbar">
        <select
          aria-label="Page"
          value={page?.id ?? ""}
          onChange={(e) => {
            setPage(e.target.value);
            setBoard("");
            setSelectedLayer(null);
            setPlaying("");
          }}
        >
          {canvas.pages.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        <div className="de-segment">
          {["Canvas", "Prototype"].map((label, i) => (
            <button
              key={label}
              aria-pressed={prototype === !!i}
              disabled={!!i && !board}
              onClick={() => {
                if (i) {
                  rememberView();
                  setPrototype(true);
                  setPlaying("");
                  setFitView(true);
                } else returnToCanvas();
              }}
            >
              {label}
            </button>
          ))}
        </div>
        {prototype && (
          <>
            <button aria-pressed={fill} onClick={() => setFill(!fill)}>
              {fill ? "Fill" : "Fit to window"}
            </button>
            <button onClick={() => board && focusBoard(board.id)}>
              Full screen
            </button>
          </>
        )}
        <button
          aria-label="Artboards and pages"
          aria-expanded={manage}
          onClick={() => setManage(!manage)}
        >
          Pages & boards
        </button>
        <button
          aria-label="Properties and outline"
          disabled={!valid || prototype}
          aria-expanded={inspect}
          onClick={() => setInspect(!inspect)}
        >
          Inspector
        </button>
      </div>
      {manage && (
        <div className="de-manager">
          <label>
            Page name
            <input
              key={page?.id + page?.name}
              defaultValue={page?.name}
              disabled={!valid}
              onBlur={(e) => {
                const name = e.target.value.trim();
                if (name && name !== page.name)
                  editManifest((m) => {
                    m.pages.find((p) => p.id === page.id)!.name = name;
                  });
              }}
            />
          </label>
          <button
            disabled={!valid || canvas.pages.length >= 40}
            onClick={() => {
              const id = crypto.randomUUID();
              editManifest((m) =>
                m.pages.push({ id, name: "Page " + (m.pages.length + 1) }),
              );
              setPage(id);
              setPlaying("");
            }}
          >
            Add page
          </button>
          <button
            disabled={!valid || canvas.pages.length === 1 || boards.length > 0}
            title="Remove an empty page"
            onClick={() => {
              editManifest((m) =>
                m.pages.splice(
                  m.pages.findIndex((p) => p.id === page.id),
                  1,
                ),
              );
              setPage("");
            }}
          >
            Remove page
          </button>
          <select
            aria-label="Selected artboard"
            value={board?.id ?? ""}
            onChange={(e) => {
              setBoard(e.target.value);
              setSelectedLayer(null);
            }}
          >
            {boards.map((b) => (
              <option key={b.id} value={b.id}>
                {b.file}
              </option>
            ))}
          </select>
          <button
            disabled={!valid || canvas.artboards.length >= 64}
            onClick={addBoard}
          >
            Add artboard
          </button>
          {board && (
            <>
              <div className="de-geometry">
                {(["x", "y", "w", "h"] as const).map((field) => (
                  <label key={field}>
                    {field.toUpperCase()}
                    <input
                      type="number"
                      key={board.id + ":" + board[field]}
                      defaultValue={board[field]}
                      disabled={!valid}
                      onBlur={(e) => {
                        const n = e.target.valueAsNumber;
                        if (
                          Number.isFinite(n) &&
                          n !== board[field] &&
                          (field === "x" ||
                            field === "y" ||
                            (n >= 1 && n <= 8000))
                        )
                          changeBoard({ [field]: Math.round(n) });
                      }}
                    />
                  </label>
                ))}
              </div>
              <label>
                <input
                  type="checkbox"
                  checked={board.interactive}
                  disabled={!valid}
                  onChange={(e) =>
                    changeBoard({
                      is_interactive: e.target.checked,
                      interactive: e.target.checked,
                    })
                  }
                />
                Interactive
              </label>
              <button
                disabled={!valid}
                onClick={() =>
                  editManifest((m) => {
                    const i = m.boards.findIndex(
                      (b, j) => (b.id || "board-" + (j + 1)) === board.id,
                    );
                    if (i >= 0) m.boards.splice(i, 1);
                  })
                }
              >
                Remove artboard
              </button>
            </>
          )}
        </div>
      )}
      <div
        className={"design-stage is-canvas" + (grid ? " de-grid" : "")}
        ref={stage}
        role="region"
        aria-label={"Design canvas: " + designName(designPath)}
      >
        {!work.ready || !boards.length ? (
          <p className="design-hint">
            {!work.ready
              ? work.status
              : canvas.problems[0] || "This page has no artboards."}
          </p>
        ) : (
          <div
            ref={scroll}
            style={
              covering
                ? side
                  ? { paddingRight: cover.w + 16 }
                  : { paddingBottom: cover.h + 20 }
                : undefined
            }
            className={
              "design-scroll" +
              ((spacePan || tool === "hand") && !prototype ? " de-pan" : "")
            }
            onPointerDown={panStart}
            onPointerMove={panMove}
            onPointerUp={() => (drag.current = null)}
            onPointerCancel={() => (drag.current = null)}
          >
            <div
              className="design-canvas"
              style={{
                width: bounds.w * zoom,
                height: bounds.h * zoom,
                marginLeft: pad.x,
                marginTop: pad.y,
                // Once zoomed by hand, leave a viewport of slack past the
                // boards so zooming in can stay anchored on small canvases.
                boxSizing: "content-box",
                paddingRight: fitView ? 0 : viewport.w,
                paddingBottom: fitView ? 0 : viewport.h,
              }}
            >
              {shown.map((b) => {
                const responsive = prototype && fill;
                const scale = responsive ? 1 : zoom;
                const width = responsive ? viewport.w : b.w;
                const height = responsive ? viewport.h : b.h;
                const live = prototype || playing === b.id;
                const source = files[b.file];
                return (
                  <div
                    key={b.id}
                    className={
                      "design-board" +
                      (board?.id === b.id ? " selected" : "") +
                      (live ? " is-live" : "")
                    }
                    style={{
                      left: (b.x - bounds.x) * zoom,
                      top: (b.y - bounds.y) * zoom,
                      width: width * scale,
                      height: height * scale,
                    }}
                  >
                    <div className="design-board-label">
                      <button
                        onPointerDown={(e) => {
                          if (
                            !valid ||
                            prototype ||
                            playing === b.id ||
                            e.button !== 0
                          )
                            return;
                          e.currentTarget.setPointerCapture(e.pointerId);
                          boardDrag.current = {
                            id: b.id,
                            x: e.clientX,
                            y: e.clientY,
                            boardX: b.x,
                            boardY: b.y,
                          };
                        }}
                        onPointerCancel={() => (boardDrag.current = null)}
                        onPointerUp={(e) => {
                          const start = boardDrag.current;
                          boardDrag.current = null;
                          if (!start || start.id !== b.id) return;
                          const dx = e.clientX - start.x,
                            dy = e.clientY - start.y;
                          if (Math.hypot(dx, dy) > 3)
                            changeBoard(
                              {
                                x: start.boardX + Math.round(dx / zoom),
                                y: start.boardY + Math.round(dy / zoom),
                              },
                              b.id,
                            );
                        }}
                        onClick={() => {
                          setBoard(b.id);
                          setManage(true);
                        }}
                      >
                        {b.file}
                      </button>
                      {b.interactive && !prototype && (
                        <button
                          onClick={() => {
                            if (playing === b.id) returnToCanvas();
                            else {
                              rememberView();
                              setBoard(b.id);
                              setPlaying(b.id);
                            }
                          }}
                        >
                          {playing === b.id ? "Edit" : "Play"}
                        </button>
                      )}
                      {!prototype && (
                        <button
                          aria-label={"Open " + b.file + " full screen"}
                          onClick={() => focusBoard(b.id)}
                        >
                          ⛶
                        </button>
                      )}
                    </div>
                    <div className="design-board-clip">
                      {source === undefined ? (
                        <span className="design-board-note">
                          {b.file} is missing.
                        </span>
                      ) : (
                        <DesignLayers
                          source={source}
                          title={b.id + ": " + b.file}
                          tool={
                            live || !valid ? "play" : spacePan ? "hand" : tool
                          }
                          width={width}
                          height={height}
                          zoom={scale}
                          snap={grid ? 8 : 0}
                          inspectorHost={
                            inspect && valid && board?.id === b.id && !live
                              ? inspectorHost
                              : null
                          }
                          onChange={(s) => {
                            if (valid && !live) work.edit({ [b.file]: s });
                          }}
                          onNavigate={file => navigate(b.file, file)}
                          onZoomGesture={zoomAt}
                          onSelection={(label, path?: string) => {
                            setBoard(b.id);
                            setSelectedLayer(label ? { boardId: b.id, label, path: path ?? "" } : null);
                          }}
                        />
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
        {inspect && !prototype && valid && (
          <aside
            className={"de-inspector " + (side ? "is-side" : "is-sheet")}
            ref={setInspectorHost}
            style={
              side
                ? sidePx
                  ? { width: sidePx }
                  : undefined
                : sheetPx
                  ? { height: sheetPx }
                  : undefined
            }
            aria-label="Layer inspector"
          >
            <div
              className="de-grip"
              role="separator"
              tabIndex={0}
              aria-orientation={side ? "vertical" : "horizontal"}
              aria-label={side ? "Resize inspector width" : "Resize inspector height"}
              aria-valuemin={grips[side ? "side" : "sheet"][0]}
              aria-valuemax={grips[side ? "side" : "sheet"][1]}
              aria-valuenow={side ? cover.w || sidePx : cover.h || sheetPx}
              aria-valuetext={(side ? cover.w || sidePx : cover.h || sheetPx) + " pixels"}
              title="Drag to resize the inspector; double-click to reset"
              onPointerDown={gripDown}
              onPointerMove={gripMove}
              onPointerUp={gripEnd}
              onPointerCancel={gripEnd}
              onKeyDown={gripKey}
              onDoubleClick={resetInspectorSize}
            />
          </aside>
        )}
      </div>
      {!prototype && (
        <div className="de-rail" role="toolbar" aria-label="Drawing tools">
          {designTools.map(([id, label, key]) => (
            <button
              key={id}
              aria-label={label}
              title={label + " (" + key + ")"}
              aria-pressed={tool === id}
              disabled={
                !valid || (id === "artboard" && canvas.artboards.length >= 64)
              }
              onClick={() => chooseTool(id)}
            >
              <DesignToolIcon tool={id} />
            </button>
          ))}
        </div>
      )}
      <div className="de-footer">
        <button
          disabled={!!historical || !work.canUndo}
          onClick={() => work.travel("undo")}
        >
          Undo
        </button>
        <button
          disabled={!!historical || !work.canRedo}
          onClick={() => work.travel("redo")}
        >
          Redo
        </button>
        <button aria-pressed={grid} onClick={() => setGrid(!grid)}>
          Grid
        </button>
        <span className="design-zoom">
          <button aria-label="Zoom out" onClick={() => zoomBy(-0.1)}>
            −
          </button>
          <span>{Math.round(zoom * 100)}%</span>
          <button aria-label="Zoom in" onClick={() => zoomBy(0.1)}>
            +
          </button>
          <button
            aria-label="Fit artboards"
            onClick={() => {
              setFitView(true);
              fit();
            }}
          >
            Fit
          </button>
        </span>
      </div>
      <div className="de-status">
        <span role="status">
          {notice ||
            (work.ready && !work.capable
              ? "Read only · update this host to enable editing"
              : work.saving
                ? "Saving…"
                : work.status)}
          {canvas.problems.length && raw
            ? " · " + canvas.problems.join(" ")
            : ""}
        </span>
        <button
          disabled={work.saving || work.dirty}
          onClick={() => {
            setNotice("");
            work.reload();
          }}
        >
          {work.otherDrafts ? "Recover another draft" : "Reload"}
        </button>
        <button
          disabled={!valid || work.saving || !work.dirty || !!work.conflict}
          onClick={() => {
            setNotice("");
            void work.save();
          }}
        >
          Save
        </button>
      </div>
      {work.conflict && (
        <div role="alert" className="de-conflict">
          <strong>{work.conflict.file} changed on disk.</strong>
          <details>
            <summary>Compare versions</summary>
            <label>
              On disk<pre>{work.conflict.disk ?? "(deleted)"}</pre>
            </label>
            <label>
              Your edits<pre>{work.files[work.conflict.file]}</pre>
            </label>
          </details>
          <button onClick={() => work.resolve(false)}>Use disk version</button>
          <button onClick={() => work.resolve(true)}>Keep my edits</button>
        </div>
      )}
    </section>
  );
}
