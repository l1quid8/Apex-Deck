import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";

import type { AssistantAvatarAsset, AssistantRef } from "./assistantIdentity";
import { avatarOwnerKey, type AvatarDraftOwner, type AssistantAvatarApi } from "./assistantAvatar";

import { batteryCells, refillDelay, REFILL_STAGGER_MS, shellState, type Levels } from "./battery";
import { GRID, identiconCells, scrambleFrames } from "./identicon";

/** Counters that go up when a side should refill, bottom row first. */
export interface Refills {
  context: number;
  plan: number;
}

/** Delay between diagonals of the working shimmer. */
const SHIMMER_STEP_MS = 36;

/** The top row starts last, then takes as long as one cell. */
const REFILL_MS = (GRID - 1) * REFILL_STAGGER_MS + 420;

type AvatarProps = {
  seed: string;
  color: string;
  size?: "sm" | "md" | "lg";
  working?: boolean;
  levels?: Levels;
  refills?: Refills;
  scramble?: number;
  image?: AssistantAvatarAsset;
  assistant?: AssistantRef;
  avatarApi?: AssistantAvatarApi;
  draftImage?: { owner: AvatarDraftOwner; generationId: string };
};

/** Only Deck's seeded patterns use the grid, battery and animations. */
export function Avatar(props: AvatarProps) {
  return props.image ? <ImageAvatar {...props} /> : <PatternAvatar {...props} />;
}

function ImageAvatar({ seed, color, size = "md", image, assistant, avatarApi, draftImage }: AvatarProps) {
  const [failedImage, setFailedImage] = useState<string>();
  const photo = useAvatarImage(assistant, image, avatarApi, draftImage);
  // Reserve the image's space during the fetch. Only use the saved pattern
  // when the host or the image decoder actually fails.
  if (photo === null || (photo && photo === failedImage)) {
    return <PatternAvatar seed={seed} color={color} size={size} />;
  }
  return (
    <span className={`identicon identicon-${size} identicon-image`} style={{ "--who": color } as CSSProperties} aria-hidden="true">
      {photo && <img src={photo} alt="" onError={() => setFailedImage(photo)} />}
    </span>
  );
}

function PatternAvatar({ seed, color, size = "md", working = false, levels, refills, scramble }: AvatarProps) {
  const frame = useScramble(scramble);
  const contextRefill = useRefill(refills?.context);
  const planRefill = useRefill(refills?.plan);
  // A shared cell restarts when either side begins, never when a timer ends.
  const bothRefill = (contextRefill || planRefill) && `${refills?.context}-${refills?.plan}`;
  const shimmering = useShimmer(working);
  const context = levels?.context;
  const plan = levels?.plan;

  // Only a moving picture needs an element for every cell.
  const moving = shimmering || frame !== null || Boolean(contextRefill || planRefill);

  // The chat clock ticks even for finished replies. Keep the whole rendered
  // grid stable between changes, including when the caller rebuilds levels.
  return useMemo(() => {
    const base = `identicon identicon-${size} identicon-pattern${working ? " working" : ""}`;
    const style = { "--who": color } as CSSProperties;
    const cells = identiconCells(seed);
    if (context === undefined || plan === undefined) {
      return (
        <span className={base} style={style} aria-hidden="true">
          {!moving ? <Still size={size} percents={cells.map(cell => cell.on ? 100 : UNLIT_PERCENT)} /> : cells.map((cell, i) => {
            const lit = frame ? frame[i] : cell.on;
            return <i key={i} className={lit ? "on" : undefined} style={lit && working ? { animationDelay: `${cell.wave * SHIMMER_STEP_MS}ms` } : undefined} />;
          })}
        </span>
      );
    }

    const battery = batteryCells(cells, { context, plan });
    const shell = shellState({ context, plan });
    const playing = { context: contextRefill, plan: planRefill, both: bothRefill };
    return (
      <span className={`${base} battery${shell === "ok" ? "" : ` ${shell}`}`} style={style} aria-hidden="true">
        {!moving ? <Still size={size} percents={battery.map(cell => Math.round(cell.alpha * 100))} /> : battery.map((cell, i) => {
          const refill = cell.on && playing[cell.side];
          const pixel: Record<string, string> = { "--a": `${Math.round(cell.alpha * 100)}%` };
          if (refill) pixel.animationDelay = `${refillDelay(Math.floor(i / GRID))}ms`;
          else if (cell.on && working) pixel.animationDelay = `${cell.wave * SHIMMER_STEP_MS}ms`;
          return <i key={refill ? `r${i}-${refill}` : i} className={refill ? "on refill" : cell.on ? "on" : undefined} style={pixel as CSSProperties} />;
        })}
        {shell === "critical" && <b className="identicon-low">low</b>}
      </span>
    );
  }, [seed, color, size, working, moving, frame, context, plan, contextRefill, planRefill, bothRefill]);
}

/** How strongly a cell outside the pattern shows without a battery. Matches `.identicon i`. */
const UNLIT_PERCENT = 9;

/** The whole grid as one drawing: a path for each strength, in units of one
 *  cell plus its gap. styles.css sizes it from the same variables as the grid.
 *  Large pictures have rounded cells, which take three strokes of that path. */
function Still({ size, percents }: { size: "sm" | "md" | "lg"; percents: number[] }) {
  const paths = new Map<number, string>();
  percents.forEach((percent, i) => {
    paths.set(percent, `${paths.get(percent) ?? ""}M${i % GRID} ${Math.floor(i / GRID)}h1`);
  });
  return (
    <svg className="identicon-still">
      {[...paths].map(([percent, d]) => size === "lg"
        ? <g key={percent} opacity={percent / 100}><path d={d} /><path className="top" d={d} /><path className="bottom" d={d} /></g>
        : <path key={percent} d={d} opacity={percent / 100} />)}
    </svg>
  );
}

/** Whether the working shimmer is actually running: not with Reduce Motion on. */
function useShimmer(working: boolean): boolean {
  return useSyncExternalStore(
    (changed) => {
      const query = working ? window.matchMedia?.("(prefers-reduced-motion: reduce)") : undefined;
      query?.addEventListener("change", changed);
      return () => query?.removeEventListener("change", changed);
    },
    () => working && !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches,
    () => working,
  );
}

/** Restart only the side whose counter advanced. Cancel its old timeout so
 *  a second refill still gets all ten rows. Mounting never plays a refill. */
function useRefill(counter: number | undefined): number | undefined {
  const seen = useRef(counter);
  const [playing, setPlaying] = useState<number>();
  useEffect(() => {
    const before = seen.current;
    seen.current = counter;
    if (before === undefined) return;
    if (counter === undefined || counter <= before || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      setPlaying(undefined);
      return;
    }
    setPlaying(counter);
    const timer = setTimeout(() => setPlaying(undefined), REFILL_MS);
    return () => clearTimeout(timer);
  }, [counter]);
  return playing;
}

/** While a scramble plays, the frame to draw in place of the avatar's own face; null otherwise.
 *  Plays when `scramble` goes up, never on first render, and not with Reduce Motion on. */
function useScramble(scramble: number | undefined): boolean[] | null {
  const seen = useRef(scramble);
  const timers = useRef<ReturnType<typeof setTimeout>[]>([]);
  const [frame, setFrame] = useState<boolean[] | null>(null);

  useEffect(() => {
    const before = seen.current;
    seen.current = scramble;
    if (scramble === undefined || before === undefined || scramble <= before) return;
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;

    timers.current.forEach(clearTimeout);
    timers.current = [];

    const frames = scrambleFrames(4);
    for (let i = 0; i < frames.length; i++) {
      timers.current.push(setTimeout(() => setFrame(frames[i]), i * 90));
    }
    timers.current.push(setTimeout(() => setFrame(null), frames.length * 90));
  }, [scramble]);

  useEffect(() => () => timers.current.forEach(clearTimeout), []);

  return frame;
}

/** Undefined while loading, null on failure. A URL belongs only to the
 *  requested owner and asset, and is revoked when either changes. */
function useAvatarImage(assistant: AssistantRef | undefined, image: AssistantAvatarAsset | undefined,
  api: AssistantAvatarApi | undefined, draftImage?: AvatarProps["draftImage"]): string | null | undefined {
  const [resolved, setResolved] = useState<{ key: string; api: AssistantAvatarApi; url: string | null }>();
  const owner = draftImage ? avatarOwnerKey(draftImage.owner) : [assistant?.hostId, assistant?.assistantId];
  const key = JSON.stringify([owner, draftImage?.generationId, image?.assetId, image?.sha256]);
  useEffect(() => {
    setResolved(undefined);
    if (!api || !image || (!draftImage && !assistant)) return;
    let disposed = false;
    let url: string | undefined;
    const source = draftImage
      ? { owner: draftImage.owner, generationId: draftImage.generationId }
      : { assistantId: assistant!.assistantId };
    api.asset({ ...source, assetId: image.assetId, sha256: image.sha256 }).then(blob => {
      if (disposed) return;
      url = URL.createObjectURL(blob);
      setResolved({ key, api, url });
    }).catch(() => {
      if (!disposed) setResolved({ key, api, url: null });
    });
    return () => {
      disposed = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [api, key]);
  if (!api || !image || (!draftImage && !assistant)) return null;
  return resolved?.key === key && resolved.api === api ? resolved.url : undefined;
}
