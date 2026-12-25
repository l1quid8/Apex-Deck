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
  /** Who an untagged message goes to stays as it was. */
  keepDefault = false,
): Promise<void> {
  if (reopenAfterAttempts && !voice)
    await backend.roomPostTo(paneId, text, to, undefined, undefined, keepDefault, respectParticipantHolds, skills, reopenAfterAttempts);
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
    await backend.roomPostTo(paneId, text, to, undefined, undefined, keepDefault, respectParticipantHolds, skills);
  else if (respectParticipantHolds || keepDefault)
    await backend.roomPostTo(paneId, text, to, undefined, undefined, keepDefault, respectParticipantHolds);
  else await backend.roomPostTo(paneId, text, to);
}
