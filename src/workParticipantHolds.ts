import type { RoomSnapshot } from "./types";

export interface InterruptedWorkReply {
  participant: string;
  keepDefault?: boolean;
  interactiveAnswers?: boolean;
}

/** Receipt IDs remain on the original pause even if recovery rotates the pause ID. */
export function interruptedWorkReplies(snapshot: RoomSnapshot): Record<number, InterruptedWorkReply> {
  const interrupted: Record<number, InterruptedWorkReply> = {};
  const holds = snapshot.participantHolds;
  for (const ids of Object.values(holds?.receipts ?? {})) {
    for (const id of ids) {
      const record = snapshot.clientMessages?.[id];
      const request = holds?.requests?.[id];
      if (request && record?.state === "interrupted" && record.humanSeq != null) {
        interrupted[record.humanSeq] = {
          participant: request.participant,
          ...(request.keepDefault == null ? {} : { keepDefault: request.keepDefault }),
          ...(request.interactiveAnswers == null ? {} : { interactiveAnswers: request.interactiveAnswers }),
        };
      }
    }
  }
  return interrupted;
}
