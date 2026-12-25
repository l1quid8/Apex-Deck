import { useEffect, useRef, useState, type CSSProperties } from "react";
import { CompanionDirector, createCompanionRng } from "./liveCompanionEngine";
import { ThinkingGlyph } from "./ThinkingGlyph";
import type { CompanionMode } from "./liveCompanionState";
import type { ThinkingIndicator } from "./thinkingMotion";

interface PhraseContext {
  phrases?: readonly string[];
  activity?: string | null;
}

/**
 * The words and the light that sweeps over them. The light is a second copy of
 * the same words behind a moving window, which the compositor slides by itself;
 * the copy is drawn from an attribute so the words are in the page once.
 */
function Words({ text }: { text: string }) {
  return (
    <>
      <span className="lc-phrase" aria-hidden="true">{text}</span>
      <span className="lc-shine" aria-hidden="true"><span data-text={text} /></span>
    </>
  );
}

/** Keep phrase history and cadence independent of the canvas. */
function WorkingPhrase({ phrases, activity }: PhraseContext) {
  const [director] = useState(() => new CompanionDirector(createCompanionRng()));
  const [phrase, setPhrase] = useState(() => director.nextPhrase(phrases, activity));
  // Frequent step and catalog updates must not restart the rotation timer.
  const context = useRef({ phrases, activity });
  useEffect(() => { context.current = { phrases, activity }; }, [phrases, activity]);

  useEffect(() => {
    const motion = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    let timer: number | undefined;
    const schedule = () => {
      window.clearTimeout(timer);
      if (document.hidden || motion?.matches) return;
      timer = window.setTimeout(() => {
        if (!document.hidden && !motion?.matches) setPhrase(director.nextPhrase(context.current.phrases, context.current.activity));
        schedule();
      }, director.nextPhraseDelay());
    };
    schedule();
    document.addEventListener("visibilitychange", schedule);
    motion?.addEventListener("change", schedule);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
      motion?.removeEventListener("change", schedule);
    };
  }, [director]);

  return <Words text={phrase} />;
}

/**
 * One particle for the whole turn. Only the words beside it change with the mode:
 * rotating phrases for ordinary work, the real status for everything else. The
 * status is announced from one place, so the visible words stay decorative.
 */
export function ParticleActivity({ runKey, prefs, mode = "full", status, phrases, activity }: PhraseContext & {
  runKey: string;
  prefs: ThinkingIndicator;
  mode?: CompanionMode;
  status: string;
}) {
  // The phrase's shimmer band takes its tint from the saved colour; while the
  // ink cycles the glyph overwrites this with each frame's colour. The glyph
  // moves the band too.
  const shell = useRef<HTMLSpanElement | null>(null);
  const ink = { "--lc-ink": prefs.hex } as CSSProperties;
  return (
    <span ref={shell} key={runKey} className="lc" data-mode={mode} data-cycle={prefs.cycle ? "true" : undefined} style={ink}>
      <ThinkingGlyph runKey={runKey} prefs={prefs} shell={shell} still={mode === "waiting"} />
      {mode === "full"
        ? <WorkingPhrase key={phrases?.join("|")} phrases={phrases} activity={activity} />
        : <Words text={status} />}
      <span className="lc-sr" role="status">{status}</span>
    </span>
  );
}
