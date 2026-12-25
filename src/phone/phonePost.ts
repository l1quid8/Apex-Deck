import type { Backend } from "../backend.ts";
export async function postFromPhone(
  backend: Pick<Backend, "roomPostTo">,
  paneId: string,
  text: string,
  to: string[],
  voice?: { requestId: string },
  respectParticipantHolds = false,
  skills?: string[],
  reopenAfterAttempts?: number,
): Promise<void> {
  if (reopenAfterAttempts && !voice)
    await backend.roomPostTo(paneId, text, to, undefined, undefined, false, respectParticipantHolds, skills, reopenAfterAttempts);
  else if (voice) {
    if (skills?.length)
      await backend.roomPostTo(
        paneId,
        text,
        to,
        false,
        { client_turn_id: voice.requestId, max_bot_hops: 0 },
        undefined,
        undefined,
        skills,
      );
    else
      await backend.roomPostTo(paneId, text, to, false, {
        client_turn_id: voice.requestId,
        max_bot_hops: 0,
      });
  } else if (skills?.length)
    await backend.roomPostTo(paneId, text, to, undefined, undefined, false, respectParticipantHolds, skills);
  else if (respectParticipantHolds)
    await backend.roomPostTo(paneId, text, to, undefined, undefined, false, true);
  else await backend.roomPostTo(paneId, text, to);
}
