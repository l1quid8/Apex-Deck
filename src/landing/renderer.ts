// WebGL2 renderer for the landing texture: wind pass to an offscreen
// framebuffer (one texel per cell), then a bufferless glyph pass.
// Fails soft: createLandingRenderer returns null and the surface keeps
// its normal background. Nothing here throws into the pane.

import {
  ATLAS_CHARS, CELL_H, CELL_W, SEQUENCE, createFieldState, frameIntervalMs,
  gridSize, hexToRgb, idleVisibility, pointerLeave, pointerMove, pointerTap,
  prune, type FieldState,
} from "./engine.ts";
import { FULLSCREEN_VERT, GLYPH_FRAG, GLYPH_VERT, WIND_FRAG } from "./shaders.ts";
import type { LandingTextureSettings } from "../settings.ts";

const MAX_DEVICE_PIXELS = 21_000_000;

function compile(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader | null {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    console.warn("landing texture shader failed:", gl.getShaderInfoLog(shader));
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}

function program(gl: WebGL2RenderingContext, vert: string, frag: string): WebGLProgram | null {
  const vs = compile(gl, gl.VERTEX_SHADER, vert);
  const fs = compile(gl, gl.FRAGMENT_SHADER, frag);
  if (!vs || !fs) return null;
  const prog = gl.createProgram();
  if (!prog) return null;
  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    console.warn("landing texture program failed:", gl.getProgramInfoLog(prog));
    gl.deleteProgram(prog);
    return null;
  }
  return prog;
}

/** Rasterize the atlas chars once on a 2D canvas: 16 columns, 2x tiles. */
function buildAtlas(gl: WebGL2RenderingContext): { texture: WebGLTexture; rows: number } | null {
  const tileW = Math.ceil(CELL_W * 2);
  const tileH = Math.ceil(CELL_H * 2);
  const rows = Math.ceil(ATLAS_CHARS.length / 16);
  const canvas = document.createElement("canvas");
  canvas.width = tileW * 16;
  canvas.height = tileH * rows;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.font = "18px ui-monospace, monospace";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillStyle = "#fff";
  [...ATLAS_CHARS].forEach((ch, i) => {
    ctx.fillText(ch, (i % 16) * tileW + tileW / 2, Math.floor(i / 16) * tileH + tileH / 2 + 1);
  });
  const texture = gl.createTexture();
  if (!texture) return null;
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, canvas);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  return { texture, rows };
}

function isSoftwareRenderer(gl: WebGL2RenderingContext): boolean {
  try {
    const ext = gl.getExtension("WEBGL_debug_renderer_info");
    if (!ext) return false;
    const name = String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) ?? "");
    return /swiftshader|llvmpipe|software/i.test(name);
  } catch { return false; }
}

export interface LandingRenderer {
  resize(cssWidth: number, cssHeight: number): void;
  setVisible(visible: boolean): void;
  setSettings(settings: LandingTextureSettings): void;
  pointerMove(x: number, y: number, pointerType: string): void;
  pointerDown(x: number, y: number): void;
  pointerLeave(): void;
  /** Draw one frame and stop (reduced-motion path). */
  drawStatic(): void;
  start(): void;
  destroy(): void;
}

class Renderer implements LandingRenderer {
  private gl: WebGL2RenderingContext;
  private canvas: HTMLCanvasElement;
  private windProg: WebGLProgram;
  private glyphProg: WebGLProgram;
  private windLocs: {
    uTime: WebGLUniformLocation | null;
    uSize: WebGLUniformLocation | null;
    uGrid: WebGLUniformLocation | null;
    uWindDir: WebGLUniformLocation | null;
    uWindSpeed: WebGLUniformLocation | null;
    uWakeCount: WebGLUniformLocation | null;
    uWakes: WebGLUniformLocation | null;
    uWakeSegs: WebGLUniformLocation | null;
    uTapCount: WebGLUniformLocation | null;
    uTaps: WebGLUniformLocation | null;
  };
  private glyphLocs: {
    uWind: WebGLUniformLocation | null;
    uAtlas: WebGLUniformLocation | null;
    uSize: WebGLUniformLocation | null;
    uGrid: WebGLUniformLocation | null;
    uTime: WebGLUniformLocation | null;
    uShown: WebGLUniformLocation | null;
    uAtlasRows: WebGLUniformLocation | null;
    uSeq: WebGLUniformLocation | null;
    uMode: WebGLUniformLocation | null;
    uColor: WebGLUniformLocation | null;
    uRainbowSpeed: WebGLUniformLocation | null;
  };
  private wakesBuf = new Float32Array(48 * 4);
  private segsBuf = new Float32Array(48 * 4);
  private tapsBuf = new Float32Array(6 * 4);
  private atlas: WebGLTexture;
  private atlasRows: number;
  private windTex: WebGLTexture | null = null;
  private windFbo: WebGLFramebuffer | null = null;
  private vao: WebGLVertexArrayObject | null;
  private settings: LandingTextureSettings;
  private state: FieldState;
  private startedAt = performance.now() / 1000;
  private raf = 0;
  private started = false;
  private hasArea = false;
  private visible = true;
  private hasWindowListeners = false;
  private focusTarget: Window | null = null;
  private focusDoc: Document | null = null;
  private destroyed = false;
  private lastFrameAt = 0;
  private shown = 1;
  private cssW = 0;
  private cssH = 0;
  private cols = 0;
  private rows = 0;
  private windDir: [number, number];
  private windSpeed: number;
  private seq: Int32Array;
  private loseCtx: WEBGL_lose_context | null;

  constructor(canvas: HTMLCanvasElement, gl: WebGL2RenderingContext, windProg: WebGLProgram, glyphProg: WebGLProgram, atlas: { texture: WebGLTexture; rows: number }, settings: LandingTextureSettings) {
    this.canvas = canvas;
    this.gl = gl;
    this.windProg = windProg;
    this.glyphProg = glyphProg;
    this.windLocs = {
      uTime: gl.getUniformLocation(windProg, "uTime"),
      uSize: gl.getUniformLocation(windProg, "uSize"),
      uGrid: gl.getUniformLocation(windProg, "uGrid"),
      uWindDir: gl.getUniformLocation(windProg, "uWindDir"),
      uWindSpeed: gl.getUniformLocation(windProg, "uWindSpeed"),
      uWakeCount: gl.getUniformLocation(windProg, "uWakeCount"),
      uWakes: gl.getUniformLocation(windProg, "uWakes[0]"),
      uWakeSegs: gl.getUniformLocation(windProg, "uWakeSegs[0]"),
      uTapCount: gl.getUniformLocation(windProg, "uTapCount"),
      uTaps: gl.getUniformLocation(windProg, "uTaps[0]"),
    };
    this.glyphLocs = {
      uWind: gl.getUniformLocation(glyphProg, "uWind"),
      uAtlas: gl.getUniformLocation(glyphProg, "uAtlas"),
      uSize: gl.getUniformLocation(glyphProg, "uSize"),
      uGrid: gl.getUniformLocation(glyphProg, "uGrid"),
      uTime: gl.getUniformLocation(glyphProg, "uTime"),
      uShown: gl.getUniformLocation(glyphProg, "uShown"),
      uAtlasRows: gl.getUniformLocation(glyphProg, "uAtlasRows"),
      uSeq: gl.getUniformLocation(glyphProg, "uSeq[0]"),
      uMode: gl.getUniformLocation(glyphProg, "uMode"),
      uColor: gl.getUniformLocation(glyphProg, "uColor"),
      uRainbowSpeed: gl.getUniformLocation(glyphProg, "uRainbowSpeed"),
    };
    this.atlas = atlas.texture;
    this.atlasRows = atlas.rows;
    this.settings = settings;
    this.state = createFieldState(0);
    this.vao = gl.createVertexArray();
    const heading = (18 + Math.random() * 24) * (Math.PI / 180);
    this.windDir = [Math.cos(heading), Math.sin(heading)];
    this.windSpeed = 42 + Math.random() * 22;
    this.seq = new Int32Array([...SEQUENCE].map((ch) => ATLAS_CHARS.indexOf(ch)));
    this.loseCtx = gl.getExtension("WEBGL_lose_context");
    if (typeof document !== "undefined" && typeof document.addEventListener === "function" &&
        typeof window !== "undefined" && typeof window.addEventListener === "function") {
      let focusWin: Window = window;
      let focusDoc: Document = document;
      try {
        if (window.top && window.top !== window &&
            typeof window.top.addEventListener === "function" &&
            window.top.document && typeof window.top.document.hasFocus === "function") {
          focusWin = window.top;
          focusDoc = window.top.document;
        }
      } catch { /* cross-origin parent */ }
      this.focusTarget = focusWin;
      this.focusDoc = focusDoc;
      this.hasWindowListeners = true;
      document.addEventListener("visibilitychange", this.onWindowActivity);
      window.addEventListener("focus", this.onWindowActivity);
      window.addEventListener("blur", this.onWindowActivity);
      window.addEventListener("pagehide", this.onPageHide);
      window.addEventListener("pageshow", this.onWindowActivity);
      if (focusWin !== window) {
        focusWin.addEventListener("focus", this.onWindowActivity);
        focusWin.addEventListener("blur", this.onWindowActivity);
      }
    }
  }

  private now(): number { return performance.now() / 1000 - this.startedAt; }

  private windowActive(): boolean {
    if (typeof document === "undefined") return true;
    if (document.hidden) return false;
    const doc = this.focusDoc ?? document;
    try {
      if (doc.hidden) return false;
      if (typeof doc.hasFocus === "function" && !doc.hasFocus()) return false;
    } catch { /* parent document unavailable */ }
    return true;
  }

  private canSchedule(): boolean {
    if (!this.started || this.destroyed || !this.hasArea || !this.visible) return false;
    if (this.hasWindowListeners && !this.windowActive()) return false;
    return true;
  }

  private startLoop(): void {
    if (this.raf || !this.canSchedule()) return;
    this.lastFrameAt = 0;
    this.raf = requestAnimationFrame(this.loop);
  }

  private stopLoop(): void {
    if (!this.raf) return;
    cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  private syncLoop(): void {
    if (this.canSchedule()) this.startLoop();
    else this.stopLoop();
  }

  private onWindowActivity = (): void => {
    if (typeof document !== "undefined" && document.defaultView === null) {
      this.destroy();
      return;
    }
    this.syncLoop();
  };

  private onPageHide = (event?: PageTransitionEvent): void => {
    if (event?.persisted) {
      this.stopLoop();
      return;
    }
    this.destroy();
  };

  resize(cssWidth: number, cssHeight: number): void {
    if (this.destroyed) return;
    if (!Number.isFinite(cssWidth) || !Number.isFinite(cssHeight) || cssWidth <= 0 || cssHeight <= 0) {
      this.hasArea = false;
      this.stopLoop();
      return;
    }
    const { cols, rows } = gridSize(cssWidth, cssHeight);
    if (cols <= 0 || rows <= 0) {
      this.hasArea = false;
      this.stopLoop();
      return;
    }
    this.hasArea = true;
    this.cssW = cssWidth;
    this.cssH = cssHeight;
    let dpr = Math.min((typeof window !== "undefined" ? window.devicePixelRatio : 1) || 1, 2);
    while (cssWidth * dpr * cssHeight * dpr > MAX_DEVICE_PIXELS && dpr > 0.5) dpr -= 0.25;
    this.canvas.width = Math.round(cssWidth * dpr);
    this.canvas.height = Math.round(cssHeight * dpr);
    if (cols === this.cols && rows === this.rows && this.windTex) {
      this.syncLoop();
      return;
    }
    this.cols = cols;
    this.rows = rows;
    const gl = this.gl;
    if (this.windTex) gl.deleteTexture(this.windTex);
    if (this.windFbo) gl.deleteFramebuffer(this.windFbo);
    this.windTex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, this.windTex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, Math.max(cols, 1), Math.max(rows, 1), 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    this.windFbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.windFbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.windTex, 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    this.syncLoop();
  }

  setVisible(visible: boolean): void {
    if (this.destroyed || this.visible === visible) return;
    this.visible = visible;
    this.syncLoop();
  }

  setSettings(settings: LandingTextureSettings): void { this.settings = settings; }

  pointerMove(x: number, y: number, pointerType: string): void {
    pointerMove(this.state, x, y, this.now(), pointerType);
    if (!this.raf) this.syncLoop();
  }
  pointerDown(x: number, y: number): void {
    pointerTap(this.state, x, y, this.now(), this.settings.rippleShape);
    if (!this.raf) this.syncLoop();
  }
  pointerLeave(): void { pointerLeave(this.state); }

  private draw(): void {
    const gl = this.gl;
    if (this.destroyed || !this.hasArea || !this.visible || this.cols <= 0 || this.rows <= 0 || !this.windTex || !this.windFbo) return;
    const t = this.now();
    prune(this.state, t);
    gl.bindVertexArray(this.vao);

    // Pass 1: wind + wakes + taps into the per-cell texture.
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.windFbo);
    gl.viewport(0, 0, this.cols, this.rows);
    gl.useProgram(this.windProg);
    const wl = this.windLocs;
    gl.uniform1f(wl.uTime, t);
    gl.uniform2f(wl.uSize, this.cssW, this.cssH);
    gl.uniform2f(wl.uGrid, this.cols, this.rows);
    gl.uniform2f(wl.uWindDir, this.windDir[0], this.windDir[1]);
    gl.uniform1f(wl.uWindSpeed, this.windSpeed);
    const wakes = this.wakesBuf;
    const segs = this.segsBuf;
    this.state.wakes.forEach((w, i) => {
      wakes.set([w.x, w.y, w.force, t - w.at], i * 4);
      segs.set([w.dx, w.dy, w.len, 0], i * 4);
    });
    gl.uniform1i(wl.uWakeCount, this.state.wakes.length);
    gl.uniform4fv(wl.uWakes, wakes);
    gl.uniform4fv(wl.uWakeSegs, segs);
    const taps = this.tapsBuf;
    this.state.taps.forEach((tap, i) => taps.set([tap.x, tap.y, t - tap.at, tap.shape === "diamond" ? 1 : 0], i * 4));
    gl.uniform1i(wl.uTapCount, this.state.taps.length);
    gl.uniform4fv(wl.uTaps, taps);
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    // Pass 2: glyphs to the canvas.
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.useProgram(this.glyphProg);
    const gloc = this.glyphLocs;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.windTex);
    gl.uniform1i(gloc.uWind, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.atlas);
    gl.uniform1i(gloc.uAtlas, 1);
    gl.uniform2f(gloc.uSize, this.cssW, this.cssH);
    gl.uniform2f(gloc.uGrid, this.cols, this.rows);
    gl.uniform1f(gloc.uTime, t);
    gl.uniform1f(gloc.uShown, this.shown);
    gl.uniform1f(gloc.uAtlasRows, this.atlasRows);
    gl.uniform1iv(gloc.uSeq, this.seq);
    gl.uniform1i(gloc.uMode, this.settings.mode === "rainbow" ? 0 : 1);
    const rgb = hexToRgb(this.settings.color) ?? [0.24, 0.94, 0.57];
    gl.uniform3f(gloc.uColor, rgb[0], rgb[1], rgb[2]);
    gl.uniform1f(gloc.uRainbowSpeed, this.settings.rainbowSpeed);
    gl.drawArrays(gl.TRIANGLES, 0, 6 * this.cols * this.rows);
    gl.bindVertexArray(null);
  }

  private loop = (): void => {
    this.raf = 0;
    if (!this.canSchedule()) return;
    this.raf = requestAnimationFrame(this.loop);
    if (!this.windowActive()) return;
    const nowMs = performance.now();
    const t = this.now();
    if (this.lastFrameAt !== 0 && nowMs - this.lastFrameAt < frameIntervalMs(this.state, t)) return;
    const dt = this.lastFrameAt ? (nowMs - this.lastFrameAt) / 1000 : 0.04;
    this.lastFrameAt = nowMs;
    const target = idleVisibility(this.state, t);
    this.shown = target > this.shown ? Math.min(target, this.shown + dt / 3) : target;
    this.draw();
  };

  start(): void {
    if (this.started || this.destroyed) return;
    this.started = true;
    this.syncLoop();
  }

  drawStatic(): void {
    this.shown = 1;
    this.draw();
  }

  destroy(): void {
    if (this.destroyed) return;
    this.destroyed = true;
    this.started = false;
    this.stopLoop();
    if (this.hasWindowListeners) {
      document.removeEventListener("visibilitychange", this.onWindowActivity);
      window.removeEventListener("focus", this.onWindowActivity);
      window.removeEventListener("blur", this.onWindowActivity);
      window.removeEventListener("pagehide", this.onPageHide);
      window.removeEventListener("pageshow", this.onWindowActivity);
      if (this.focusTarget && this.focusTarget !== window) {
        try {
          this.focusTarget.removeEventListener("focus", this.onWindowActivity);
          this.focusTarget.removeEventListener("blur", this.onWindowActivity);
        } catch { /* parent window unavailable */ }
      }
      this.focusTarget = null;
      this.focusDoc = null;
      this.hasWindowListeners = false;
    }
    const gl = this.gl;
    try {
      gl.deleteProgram(this.windProg);
      gl.deleteProgram(this.glyphProg);
      gl.deleteTexture(this.atlas);
      if (this.windTex) gl.deleteTexture(this.windTex);
      if (this.windFbo) gl.deleteFramebuffer(this.windFbo);
      if (this.vao) gl.deleteVertexArray(this.vao);
    } catch { /* context may already be gone */ }
    this.loseCtx?.loseContext();
  }
}

/** Create a renderer, or null when WebGL2 is unavailable or software-rendered. */
export function createLandingRenderer(canvas: HTMLCanvasElement, settings: LandingTextureSettings): LandingRenderer | null {
  try {
    const gl = canvas.getContext("webgl2", { alpha: true, antialias: false, depth: false, stencil: false, powerPreference: "low-power" });
    if (!gl || isSoftwareRenderer(gl)) return null;
    const windProg = program(gl, FULLSCREEN_VERT, WIND_FRAG);
    const glyphProg = program(gl, GLYPH_VERT, GLYPH_FRAG);
    const atlas = buildAtlas(gl);
    if (!windProg || !glyphProg || !atlas) return null;
    return new Renderer(canvas, gl, windProg, glyphProg, atlas, settings);
  } catch {
    return null;
  }
}

