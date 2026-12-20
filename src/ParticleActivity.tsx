import { useEffect, useState } from "react";
import { CompanionDirector, createCompanionRng } from "./liveCompanionEngine";
import { ThinkingGlyph } from "./ThinkingGlyph";
import type { ThinkingIndicator } from "./thinkingMotion";

/** Keep the companion's phrase history and cadence independent of the canvas. */
function WorkingPhrase() {
  const [director] = useState(() => new CompanionDirector(createCompanionRng()));
  const [phrase, setPhrase] = useState(() => director.nextPhrase());

  useEffect(() => {
    const motion = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    let timer: number | undefined;
    const schedule = () => {
      window.clearTimeout(timer);
      if (document.hidden || motion?.matches) return;
      timer = window.setTimeout(() => {
        if (!document.hidden && !motion?.matches) setPhrase(director.nextPhrase());
        schedule();
      }, director.nextTransformDelay());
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

  return <span className="lc-phrase" aria-hidden="true">{phrase}</span>;
}

/** Only for ordinary work. Keep the real status stable for assistive technology. */
export function ParticleActivity({ runKey, prefs, status }: {
  runKey: string;
  prefs: ThinkingIndicator;
  status: string;
}) {
  return (
    <span key={runKey} className="lc" data-mode="full">
      <ThinkingGlyph runKey={runKey} prefs={prefs} />
      <WorkingPhrase />
      <span className="lc-sr" role="status">{status}</span>
    </span>
  );
}
