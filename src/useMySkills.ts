import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./backend";
import type { DeckSkill } from "./deckSkills";
import { skillStudio } from "./skillStudio";

const none: DeckSkill[] = [];
const still = () => () => {};
const nothing = () => none;

/** The person's own skills on `backend`'s machine, kept current. `live` turning true reads them again. */
export function useMySkills(backend: Backend | null | undefined, live = true): DeckSkill[] {
  const studio = backend ? skillStudio(backend) : null;
  const available = studio?.available() ?? false;
  useEffect(() => { if (live && available) void studio?.refresh(); }, [studio, available, live]);
  return useSyncExternalStore(studio?.subscribe ?? still, studio?.mine ?? nothing);
}
