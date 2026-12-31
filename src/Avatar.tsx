import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";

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

/** A participant's avatar: a 10×10 pattern drawn from its saved seed, in its
 *  colour. The lit squares shimmer while it is working. Given `levels`, it
 *  is also a battery: context left on the left half, plan left on the right
 *  (see battery.ts). */
export function Avatar({ seed, color, size = "md", working = false, levels, refills, scramble, image, assistant, avatarApi, draftImage }: { seed: string; color: string; size?: "sm" | "md" | "lg"; working?: boolean; levels?: Levels; refills?: Refills; scramble?: number; image?: AssistantAvatarAsset; assistant?: AssistantRef; avatarApi?: AssistantAvatarApi; draftImage?: {owner:AvatarDraftOwner;generationId:string} }) {
  const [failedImage, setFailedImage] = useState<string>();
  const imageUrl = useAvatarImage(assistant, image, avatarApi, draftImage);
  const photo = imageUrl !== failedImage ? imageUrl : undefined;
  const frame = useScramble(scramble);
  const contextRefill = useRefill(refills?.context);
  const planRefill = useRefill(refills?.plan);
  // A shared cell restarts when either side begins, never when a timer ends.
  const bothRefill = (contextRefill || planRefill) && `${refills?.context}-${refills?.plan}`;
  const context = levels?.context;
  const plan = levels?.plan;

  // The chat clock ticks even for finished replies. Keep the whole rendered
  // grid stable between changes, including when the caller rebuilds levels.
  return useMemo(() => {
    const base = `identicon identicon-${size}${working ? " working" : ""}`;
    const style = { "--who": color } as CSSProperties;
    if (photo) {
      return (
        <span className={base} style={{ ...style, display: "inline-block", overflow: "hidden" }} aria-hidden="true">
          <img src={photo} alt="" style={{ width: "100%", height: "100%", objectFit: "cover" }} onError={() => setFailedImage(photo)} />
        </span>
      );
    }

    const cells = identiconCells(seed);
    if (context === undefined || plan === undefined) {
      return (
        <span className={base} style={style} aria-hidden="true">
          {cells.map((cell, i) => {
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
        {battery.map((cell, i) => {
          const refill = cell.on && playing[cell.side];
          const pixel: Record<string, string> = { "--a": `${Math.round(cell.alpha * 100)}%` };
          if (refill) pixel.animationDelay = `${refillDelay(Math.floor(i / GRID))}ms`;
          else if (cell.on && working) pixel.animationDelay = `${cell.wave * SHIMMER_STEP_MS}ms`;
          return <i key={refill ? `r${i}-${refill}` : i} className={refill ? "on refill" : cell.on ? "on" : undefined} style={pixel as CSSProperties} />;
        })}
        {shell === "critical" && <b className="identicon-low">low</b>}
      </span>
    );
  }, [seed, color, size, working, photo, frame, context, plan, contextRefill, planRefill, bothRefill]);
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

/** Authenticated host fetch. Never persist browser URLs. A failed/offline fetch
 * falls back to the original seeded pixel avatar, and every object URL is revoked. */
function useAvatarImage(assistant:AssistantRef|undefined, image:AssistantAvatarAsset|undefined, api:AssistantAvatarApi|undefined,draftImage?:{owner:AvatarDraftOwner;generationId:string}):string|undefined {
 const [resolved,setResolved]=useState<{key:string;url:string}>();
 const key=image&&(draftImage||assistant)?JSON.stringify([draftImage?avatarOwnerKey(draftImage.owner):[assistant!.hostId,assistant!.assistantId],draftImage?.generationId,image.assetId,image.sha256]):"";
 useEffect(()=>{let disposed=false;let url:string|undefined;setResolved(undefined);
 if(api&&image&&(draftImage||assistant))api.asset({...draftImage?{owner:draftImage.owner,generationId:draftImage.generationId}:{assistantId:assistant!.assistantId},assetId:image.assetId,sha256:image.sha256}).then(blob=>{if(disposed)return;url=URL.createObjectURL(blob);setResolved({key,url});}).catch(()=>{});
 return()=>{disposed=true;if(url)URL.revokeObjectURL(url);};},[api,key]);
 return resolved?.key===key?resolved.url:undefined;
}
