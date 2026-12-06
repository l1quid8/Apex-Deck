// One thing plays at a time: starting a video or a song pauses whatever was
// playing before, in the chat, in Artifacts, or on the phone.

interface Playable { pause(): void }

let active: Playable | null = null;

/** Call when a player starts. Pauses the player that was playing before it. */
export function claimPlayback(player: Playable): void {
  if (active && active !== player) active.pause();
  active = player;
}

/** Call when a player stops, ends or leaves the screen. */
export function releasePlayback(player: Playable): void {
  if (active === player) active = null;
}
