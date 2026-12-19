import { useEffect, useRef, useState } from "react";
import { buildMorphPlan, companionShapeMarkup } from "./liveCompanionShapes.ts";
import {
  CompanionDirector,
  createCompanionRng,
  planNextCompanionStep,
  type Play,
} from "./liveCompanionEngine.ts";
import { buildCompanionFrames } from "./liveCompanionMoves.ts";

/**
 * Companion display modes:
 * - `full`: thinking, working, running tools in the live window, or between steps.
 *   Randomized pixel shapes, 16-move physics, midair transformations every 5–8s,
 *   and rotating Mixed phrases.
 * - `gentle`: writing, planning, curating, or a specific tool outside the live window.
 *   Relaxed moves only, no transformations, and the truthful status label.
 * - `waiting`: waiting on user input/approval. Stationary companion + "Waiting for you".
 */
export type CompanionMode = "full" | "gentle" | "waiting";

interface Props {
  mode: CompanionMode;
  /** Truthful status label shown in `gentle` and `waiting` modes. */
  status?: string;
  /** Keep the truthful status label in `full` mode too (used by the phone working line). */
  showStatus?: boolean;
}

const PHRASE_FADE_MS = 140;
const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";
const SVG_NS = "http://www.w3.org/2000/svg";

const motionQuery = () =>
  typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(REDUCED_MOTION_QUERY)
    : null;

function cancelElementAnimations(el: Element | null) {
  if (!el || typeof el.getAnimations !== "function") return;
  el.getAnimations().forEach((anim) => anim.cancel());
}

/**
 * Desktop live activity companion rendered on the left of `.working-line`.
 *
 * One scheduler per active companion using WAAPI (zero React re-renders per frame).
 * Both static artwork layers and the midair pixel-morph layer live inside one shared
 * `.lc-mover` container so transformations inherit identical velocity, center, scale,
 * and rotation on a single timeline.
 */
export function LiveActivityCompanion({ mode, status, showStatus = false }: Props) {
  const [phrase, setPhrase] = useState("");
  const [shape, setShape] = useState("");
  const [reduced, setReduced] = useState(() => motionQuery()?.matches === true);
  const novelty = mode === "full" && !showStatus;

  const moverRef = useRef<HTMLSpanElement | null>(null);
  const rotorRef = useRef<HTMLSpanElement | null>(null);
  const layerARef = useRef<HTMLSpanElement | null>(null);
  const layerBRef = useRef<HTMLSpanElement | null>(null);
  const morphRef = useRef<HTMLSpanElement | null>(null);
  const phraseRef = useRef<HTMLSpanElement | null>(null);

  const directorRef = useRef<CompanionDirector | null>(null);
  const frontRef = useRef<"a" | "b">("a");
  const phraseTextRef = useRef("");
  const shapeIdRef = useRef("");

  // Track live prefers-reduced-motion changes in both directions.
  useEffect(() => {
    const query = motionQuery();
    if (!query) return;
    const onChange = () => setReduced(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    const mover = moverRef.current;
    const rotor = rotorRef.current;
    const layerA = layerARef.current;
    const layerB = layerBRef.current;
    const morph = morphRef.current;
    if (!mover || !rotor || !layerA || !layerB || !morph) return;

    const director = directorRef.current ?? new CompanionDirector(createCompanionRng());
    directorRef.current = director;

    const layerOf = (which: "a" | "b") => (which === "a" ? layerA : layerB);

    if (!shapeIdRef.current) {
      shapeIdRef.current = director.nextShape();
      const front = layerOf(frontRef.current);
      front.innerHTML = companionShapeMarkup(shapeIdRef.current);
      front.style.opacity = "1";
      const back = layerOf(frontRef.current === "a" ? "b" : "a");
      back.innerHTML = "";
      back.style.opacity = "0";
      setShape(shapeIdRef.current);
    }
    if (novelty && !phraseTextRef.current) {
      phraseTextRef.current = director.nextPhrase();
      setPhrase(phraseTextRef.current);
    }

    const resetVisuals = () => {
      cancelElementAnimations(mover);
      cancelElementAnimations(rotor);
      cancelElementAnimations(layerA);
      cancelElementAnimations(layerB);
      cancelElementAnimations(morph);
      morph.querySelectorAll("rect").forEach((rect) => cancelElementAnimations(rect));
      morph.innerHTML = "";
      morph.style.opacity = "0";
      const front = layerOf(frontRef.current);
      const back = layerOf(frontRef.current === "a" ? "b" : "a");
      if (!front.innerHTML) front.innerHTML = companionShapeMarkup(shapeIdRef.current);
      front.style.opacity = "1";
      back.innerHTML = "";
      back.style.opacity = "0";
      const phraseNode = phraseRef.current;
      if (phraseNode) {
        cancelElementAnimations(phraseNode);
        phraseNode.style.opacity = "1";
      }
      mover.style.transform = "translate3d(0, 0, 0) scale(1, 1)";
      rotor.style.transform = "rotate(0deg)";
      mover.removeAttribute("data-transforming");
    };

    resetVisuals();
    if (reduced || mode === "waiting") return;

    let epoch = 0;
    let moveTimer = 0;
    let phraseSwapTimer = 0;
    let phraseCleanTimer = 0;
    let activeAnimations: Animation[] = [];
    let lastLandingAt = 0;
    let targetLandingAt = 0;
    let stopped = false;

    const clearAllTimers = () => {
      window.clearTimeout(moveTimer);
      window.clearTimeout(phraseSwapTimer);
      window.clearTimeout(phraseCleanTimer);
      moveTimer = 0;
      phraseSwapTimer = 0;
      phraseCleanTimer = 0;
    };

    const cancelActive = () => {
      epoch++;
      clearAllTimers();
      for (const anim of activeAnimations) anim.cancel();
      activeAnimations = [];
      resetVisuals();
    };

    /**
     * Crossfade the phrase strictly centered on the 89% landing frame.
     * The phrase remains at full opacity during flight, begins fading out 70ms
     * before touchdown, swaps text on the exact landing mark, and fades back in
     * over 70ms (140ms total opacity transition, zero text movement).
     */
    const scheduleLandingPhrase = (mine: number, next: string, landMs: number) => {
      const node = phraseRef.current;
      const half = PHRASE_FADE_MS / 2;
      if (node) {
        cancelElementAnimations(node);
        node.style.opacity = "1";
        node.animate([{ opacity: 1 }, { opacity: 0 }], {
          delay: Math.max(0, landMs - half),
          duration: half,
          easing: "linear",
          fill: "forwards",
        });
      }
      phraseSwapTimer = window.setTimeout(() => {
        if (mine !== epoch || stopped) return;
        phraseTextRef.current = next;
        setPhrase(next);
        const current = phraseRef.current;
        if (!current) return;
        cancelElementAnimations(current);
        current.animate([{ opacity: 0 }, { opacity: 1 }], {
          duration: half,
          easing: "linear",
          fill: "forwards",
        });
        phraseCleanTimer = window.setTimeout(() => {
          if (mine !== epoch || stopped) return;
          cancelElementAnimations(current);
          current.style.opacity = "1";
        }, half);
      }, landMs);
    };

    /**
     * Build and animate pixel-by-pixel silhouette rearrangement inside `.lc-mover`
     * spanning 40% → 64% of the shared transformation timeline (midpoint at 52%).
     */
    const startPixelMorph = (fromId: string, toId: string, duration: number) => {
      const pairs = buildMorphPlan(fromId, toId);
      const svg = document.createElementNS(SVG_NS, "svg");
      svg.setAttribute("class", "lc-art");
      svg.setAttribute("viewBox", "0 0 18 18");
      svg.setAttribute("width", "18");
      svg.setAttribute("height", "18");
      svg.setAttribute("shape-rendering", "crispEdges");
      svg.setAttribute("aria-hidden", "true");
      svg.setAttribute("data-morph", "true");

      const morphStart = duration * 0.40;
      const morphSpan = duration * 0.24;
      const rects: Array<{ el: SVGRectElement; pair: (typeof pairs)[number] }> = [];
      for (const pair of pairs) {
        const rect = document.createElementNS(SVG_NS, "rect");
        rect.setAttribute("class", pair.tone === "p" ? "lc-p" : "lc-s");
        rect.setAttribute("x", String(pair.fromX));
        rect.setAttribute("y", String(pair.fromY));
        rect.setAttribute("width", "1");
        rect.setAttribute("height", "1");
        svg.appendChild(rect);
        rects.push({ el: rect, pair });
      }
      cancelElementAnimations(morph);
      morph.innerHTML = "";
      morph.appendChild(svg);
      morph.style.opacity = "0";

      morph.animate(
        [
          { offset: 0, opacity: 0, easing: "step-end" },
          { offset: 0.4, opacity: 1, easing: "step-end" },
          { offset: 0.64, opacity: 0 },
          { offset: 1, opacity: 0 },
        ],
        { duration, easing: "linear", fill: "forwards" },
      );

      for (const { el, pair } of rects) {
        const dx = pair.toX - pair.fromX;
        const dy = pair.toY - pair.fromY;
        if (pair.kind === "move") {
          el.animate(
            [
              { transform: "translate(0px, 0px)", opacity: 1 },
              { transform: `translate(${dx}px, ${dy}px)`, opacity: 1 },
            ],
            { delay: morphStart, duration: morphSpan, easing: "linear", fill: "both" },
          );
        } else if (pair.kind === "out") {
          el.animate(
            [
              { transform: "translate(0px, 0px)", opacity: 1 },
              { transform: `translate(${dx}px, ${dy}px)`, opacity: 0 },
            ],
            { delay: morphStart, duration: duration * 0.16, easing: "linear", fill: "forwards" },
          );
        } else {
          el.animate(
            [
              { transform: "translate(0px, 0px)", opacity: 0 },
              { transform: `translate(${dx}px, ${dy}px)`, opacity: 1 },
            ],
            { delay: duration * 0.48, duration: duration * 0.16, easing: "linear", fill: "both" },
          );
        }
      }
    };

    const run = (action: Play, onDone: () => void) => {
      const frames = buildCompanionFrames(action.move.poses(action.amplitude, action.dir, action.lateral));
      const timing: KeyframeAnimationOptions = {
        duration: action.duration,
        easing: "linear",
        fill: "none",
      };
      const bodyAnim = mover.animate(frames.body, timing);
      const spinAnim = rotor.animate(frames.spin, timing);
      activeAnimations = [bodyAnim, spinAnim];
      bodyAnim.onfinish = () => {
        activeAnimations = [];
        onDone();
      };
    };

    const scheduleNext = (mine: number, immediate = false) => {
      if (mine !== epoch || stopped || document.hidden) return;
      if (mode !== "full") {
        const rest = immediate ? 0 : director.nextRest();
        const launch = () => {
          if (mine !== epoch || stopped || document.hidden) return;
          run(director.nextPlay(true), () => finishMove(mine));
        };
        if (rest === 0) launch();
        else moveTimer = window.setTimeout(launch, rest);
        return;
      }

      const plan = planNextCompanionStep(director, performance.now(), lastLandingAt, targetLandingAt, immediate);
      const launch = () => {
        if (mine !== epoch || stopped || document.hidden) return;
        if (plan.kind === "transform") {
          transform(mine, plan.play, plan.landOffset);
        } else {
          run(plan.play, () => finishMove(mine));
        }
      };
      if (plan.restMs === 0) launch();
      else moveTimer = window.setTimeout(launch, plan.restMs);
    };

    const finishMove = (mine: number) => {
      if (mine !== epoch || stopped || document.hidden) return;
      mover.style.transform = "translate3d(0, 0, 0) scale(1, 1)";
      rotor.style.transform = "rotate(0deg)";
      scheduleNext(mine, false);
    };

    const transform = (mine: number, action: Play, landOffset: number) => {
      if (mine !== epoch || stopped || document.hidden) return;
      const launchAt = performance.now();
      const prevShape = shapeIdRef.current;
      const nextShape = director.nextShape();
      const nextPhrase = novelty ? director.nextPhrase() : "";

      const outgoing = layerOf(frontRef.current);
      const back = frontRef.current === "a" ? "b" : "a";
      const incoming = layerOf(back);

      incoming.innerHTML = companionShapeMarkup(nextShape);
      incoming.style.opacity = "0";
      outgoing.style.opacity = "1";
      mover.setAttribute("data-transforming", "true");

      const duration = action.duration;
      // Anchor the next deadline directly to this landing so successive phrase
      // intervals stay strictly inside 5–8 seconds.
      lastLandingAt = launchAt + landOffset;
      targetLandingAt = lastLandingAt + director.nextTransformDelay();

      // One shared linear timeline with exact step-end layer handoffs so
      // outgoing + morph + incoming is strictly mutually exclusive (sum === 1)
      // at every point including 40% and 64% boundaries:
      // 12% anticipation -> 40% start pixel morph -> 52% apex & midpoint
      // -> 64% new shape formed -> 89% landing & phrase crossfade -> 100% rest.
      cancelElementAnimations(outgoing);
      cancelElementAnimations(incoming);
      outgoing.animate(
        [
          { offset: 0, opacity: 1, easing: "step-end" },
          { offset: 0.4, opacity: 0 },
          { offset: 1, opacity: 0 },
        ],
        { duration, easing: "linear", fill: "forwards" },
      );
      incoming.animate(
        [
          { offset: 0, opacity: 0, easing: "step-end" },
          { offset: 0.64, opacity: 1 },
          { offset: 1, opacity: 1 },
        ],
        { duration, easing: "linear", fill: "forwards" },
      );
      startPixelMorph(prevShape, nextShape, duration);

      if (novelty) scheduleLandingPhrase(mine, nextPhrase, landOffset);

      run(action, () => {
        if (mine !== epoch || stopped) return;
        cancelElementAnimations(outgoing);
        cancelElementAnimations(incoming);
        cancelElementAnimations(morph);
        morph.querySelectorAll("rect").forEach((rect) => cancelElementAnimations(rect));
        morph.innerHTML = "";
        morph.style.opacity = "0";
        outgoing.innerHTML = "";
        outgoing.style.opacity = "0";
        incoming.style.opacity = "1";
        frontRef.current = back;
        shapeIdRef.current = nextShape;
        mover.removeAttribute("data-transforming");
        setShape(nextShape);
        finishMove(mine);
      });
    };

    const startLoop = () => {
      if (stopped || document.hidden) return;
      cancelActive();
      const mine = epoch;
      const now = performance.now();
      lastLandingAt = now;
      targetLandingAt = now + director.nextTransformDelay();
      scheduleNext(mine, true);
    };

    const onVisibility = () => {
      if (document.hidden) cancelActive();
      else startLoop();
    };
    document.addEventListener("visibilitychange", onVisibility);

    if (!document.hidden) startLoop();

    return () => {
      stopped = true;
      document.removeEventListener("visibilitychange", onVisibility);
      cancelActive();
    };
  }, [mode, reduced, showStatus]);

  const text = novelty ? phrase : status ?? "";

  return (
    <span className="lc" data-mode={mode} data-shape={shape}>
      <span className="lc-slot" aria-hidden="true">
        <span className="lc-mover" ref={moverRef}>
          <span className="lc-rotor" ref={rotorRef}>
            <span className="lc-layer" ref={layerARef} />
            <span className="lc-layer" ref={layerBRef} />
            <span className="lc-layer lc-morph" ref={morphRef} />
          </span>
        </span>
      </span>
      <span className="lc-phrase" ref={phraseRef} aria-hidden={novelty ? "true" : undefined} role={showStatus && mode === "full" ? "status" : undefined}>{text}</span>
      {novelty && <span className="lc-sr" role="status">Working</span>}
    </span>
  );
}
