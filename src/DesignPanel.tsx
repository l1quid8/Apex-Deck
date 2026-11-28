// src/DesignPanel.tsx
// The Design tab: which design it is showing, and the canvas.
// One tab, switched by path: opening another design changes the path instead
// of adding a tab, so the right sidebar never grows a second canvas.
//
// The canvas reads the design folder through the room's own backend, so a
// design is whatever is in that worktree right now — not a copy Deck cached
// when the agent wrote it. Artboards render through frameDocument, the same
// two-frame isolation an HTML artifact gets: the board is authored content, so
// it never shares an origin with the app around it.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { designName, designWhere } from "./rightPanelModel";
import { frameDocument } from "./artifactFrame";
import {
  artboardPath,
  artboardsOnPage,
  canvasBounds,
  designFolder,
  fitZoom,
  parseCanvas,
  ZOOM_MAX,
  ZOOM_MIN,
} from "./designCanvas.ts";
import type { DesignCanvas } from "./designCanvas.ts";

type Reader = { workspaceRead: (target: string, cwd: string | null) => Promise<string | null> };

function reason(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

const EMPTY: DesignCanvas = { name: "", pages: [], artboards: [], problems: [] };

export function DesignPanel({
  designPath = "",
  cwd = null,
  backend = null,
  pinned = false,
}: {
  designPath?: string;
  cwd?: string | null;
  backend?: Reader | null;
  /** True when this tab carries the worktree it was opened from, not the focused room. */
  pinned?: boolean;
}) {
  const [canvas, setCanvas] = useState<DesignCanvas>(EMPTY);
  const [loaded, setLoaded] = useState(false);
  const [sources, setSources] = useState<Record<string, string | null>>({});
  const [problem, setProblem] = useState("");
  const [page, setPage] = useState("");
  const [zoom, setZoom] = useState(0.5);
  const [selected, setSelected] = useState("");
  const stage = useRef<HTMLDivElement | null>(null);

  // One read per open: the canvas, then every artboard it names. Cancelled on
  // unmount or a switch, so a slow read cannot paint over a newer design.
  useEffect(() => {
    let cancelled = false;
    setCanvas(EMPTY);
    setSources({});
    setProblem("");
    setLoaded(false);
    setSelected("");
    setPage("");
    if (!designPath) return;
    const read = async () => {
      if (!backend) {
        setProblem("This window has no connection to the room's host.");
        return;
      }
      let text: string | null = null;
      try {
        text = await backend.workspaceRead(designPath, cwd);
      } catch (error) {
        if (!cancelled) setProblem(`Could not read ${designName(designPath)}: ${reason(error)}`);
        return;
      }
      if (cancelled) return;
      if (text === null) {
        setProblem(`${designPath} is not in this worktree any more.`);
        return;
      }
      const parsed = parseCanvas(text);
      setCanvas(parsed);
      setPage(parsed.pages[0]?.id ?? "");
      setLoaded(true);
      if (!parsed.artboards.length) return;
      const folder = designFolder(designPath);
      const files = [...new Set(parsed.artboards.map((board) => board.file))];
      const read_ = await Promise.all(
        files.map(async (file) => {
          try {
            return [file, await backend.workspaceRead(artboardPath(folder, file), cwd)] as const;
          } catch {
            return [file, null] as const;
          }
        }),
      );
      if (cancelled) return;
      setSources(Object.fromEntries(read_));
    };
    void read();
    return () => {
      cancelled = true;
    };
  }, [designPath, cwd, backend]);

  const boards = useMemo(() => artboardsOnPage(canvas, page), [canvas, page]);
  const bounds = useMemo(() => canvasBounds(boards), [boards]);

  const fit = useCallback(() => {
    const element = stage.current;
    const box = element ? { w: element.clientWidth, h: element.clientHeight } : { w: 0, h: 0 };
    setZoom(fitZoom(bounds, box));
  }, [bounds]);

  // Open showing the whole page, the way a design folder is meant to be read:
  // all of it at once, then zoom in where you care.
  useEffect(() => {
    if (!loaded || !boards.length) return;
    fit();
  }, [loaded, page, fit, boards.length]);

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

  const missing = boards.filter((board) => sources[board.file] === null).length;
  const step = (by: number) => {
    setZoom((current) => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round((current + by) * 100) / 100)));
  };

  return (
    <div className="design-panel">
      <div className="design-head">
        <div>
          <span className="design-title" title={designPath}>{designName(designPath)}</span>
          <span className="design-path" title={designPath}>{designWhere(designPath)}</span>
          {pinned && cwd ? <span className="design-pinned" title={cwd}>· pinned</span> : null}
        </div>
      </div>
      <div className="design-toolbar">
        {canvas.pages.length > 1 ? (
          <select className="design-page" value={page} onChange={(event) => setPage(event.target.value)} aria-label="Page">
            {canvas.pages.map((entry) => <option key={entry.id} value={entry.id}>{entry.name}</option>)}
          </select>
        ) : (
          <span className="design-page-label">{canvas.pages[0]?.name ?? "Canvas"}</span>
        )}
        <span className="design-count">{boards.length === 1 ? "1 artboard" : `${boards.length} artboards`}</span>
        <span className="design-zoom">
          <button type="button" onClick={() => step(-0.1)} aria-label="Zoom out" disabled={zoom <= ZOOM_MIN}>−</button>
          <span aria-live="polite">{Math.round(zoom * 100)}%</span>
          <button type="button" onClick={() => step(0.1)} aria-label="Zoom in" disabled={zoom >= ZOOM_MAX}>+</button>
          <button type="button" onClick={fit} aria-label="Fit artboards">Fit</button>
        </span>
      </div>
      <div className={`design-stage${boards.length ? " is-canvas" : ""}`} ref={stage} role="region" aria-label={`Design canvas: ${designName(designPath)}`}>
        {problem ? (
          <p className="design-hint">{problem}</p>
        ) : !loaded ? (
          <p className="design-hint">Reading {designName(designPath)}…</p>
        ) : !boards.length ? (
          <p className="design-hint">{canvas.problems[0] ?? "This page has no artboards."}</p>
        ) : (
          <div className="design-scroll">
            <div className="design-canvas" style={{ width: bounds.w * zoom, height: bounds.h * zoom }}>
              {boards.map((board) => {
                const source = sources[board.file];
                return (
                  <div
                    key={board.id}
                    className={`design-board${board.id === selected ? " selected" : ""}`}
                    style={{ left: (board.x - bounds.x) * zoom, top: (board.y - bounds.y) * zoom, width: board.w * zoom, height: board.h * zoom }}
                    onPointerDown={() => setSelected(board.id)}
                  >
                    <span className="design-board-label">
                      {board.file} · {board.w}×{board.h}{board.interactive ? " · interactive" : ""}
                    </span>
                    <div className="design-board-clip">
                      {source === undefined ? (
                        <span className="design-board-note">Reading {board.file}…</span>
                      ) : source === null ? (
                        <span className="design-board-note">{board.file} is missing from this folder.</span>
                      ) : (
                        <iframe
                          className="design-board-frame"
                          title={`${board.id}: ${board.file}`}
                          sandbox="allow-scripts"
                          referrerPolicy="no-referrer"
                          srcDoc={frameDocument("html", source)}
                          style={{ width: board.w, height: board.h, transform: `scale(${zoom})` }}
                        />
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>
      {(canvas.problems.length > 0 && boards.length > 0) || missing > 0 ? (
        <p className="design-hint design-note">
          {missing > 0 ? `${missing === 1 ? "1 artboard is" : `${missing} artboards are`} missing its file. ` : ""}
          {canvas.problems.join(" ")}
        </p>
      ) : null}
    </div>
  );
}
