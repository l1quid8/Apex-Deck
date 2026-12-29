import type { PersonalMessage } from "../personalAssistant.ts";

export type ActionKind = "calendar" | "reminder" | "alarm";
export type PhonePlan = { kind: ActionKind; title: string; timestamp: number; utcOffsetMinutes: number };
export type PhoneLaunch = "alfred" | "actions";
export type ActionResult = "waiting" | "busy" | "denied" | "unsupported" | "invalid" | "noDestination" | "cancelled" | "unknown" | "saved";

export function localMinute(date: Date) {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth()+1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function planFor(kind: ActionKind, input: string, minute: string, now: number): PhonePlan | string {
  const title = input.trim();
  if (!title || title.length > 120 || /[\p{Cc}\p{Cf}]/u.test(title)) return "Enter a title of up to 120 characters.";
  const date = new Date(minute);
  if (!Number.isFinite(date.getTime()) || localMinute(date) !== minute || date.getTime() <= now) {
    return "Choose a future time that exists in this time zone.";
  }
  const laterOffset = new Date(date.getTime() + 86400000).getTimezoneOffset() - date.getTimezoneOffset();
  if (laterOffset > 0 && localMinute(new Date(date.getTime() + laterOffset * 60000)) === minute) {
    return "That time occurs twice when the clocks change. Choose a different time.";
  }
  return { kind, title, timestamp: date.getTime(), utcOffsetMinutes: -date.getTimezoneOffset() || 0 };
}

export type TitleDraft = { owner: string; text: string; messageId?: string };
const isChat = (message: PersonalMessage) => message.kind === "chat" && (message.role === "human" || message.role === "assistant");

export function currentTitleDraft(draft: TitleDraft, owner: string, messages: readonly PersonalMessage[]): TitleDraft {
  if (draft.owner !== owner || (draft.messageId && !messages.some(message => message.id === draft.messageId && isChat(message)))) {
    return { owner, text: "" };
  }
  return draft;
}

export function titleChoices(messages: readonly PersonalMessage[]) {
  return messages.filter(isChat)
    .map(message => ({ id: message.id, title: message.text.split(/\n|\r/).find(line => !!line.trim() && !line.startsWith("Attached "))?.trim() }))
    .filter((item): item is {id: string; title: string} => !!item.title)
    .slice(-12).reverse().map(item => ({ ...item, title: item.title.slice(0,120).replace(/[\uD800-\uDBFF]$/, "") }));
}

export function actionRoute(url: string): PhoneLaunch | null {
  const match = /^apexdeck(?:-dev|-nightly)?:\/\/alfred(?:\/(actions))?$/.exec(url);
  return match ? match[1] ? "actions" : "alfred" : null;
}

export function resultOf(value: unknown): ActionResult {
  const state = value && typeof value === "object" && "state" in value ? value.state : undefined;
  switch (state) {
    case "waiting": case "busy": case "denied": case "unsupported": case "invalid": case "noDestination":
    case "cancelled": case "saved": return state;
    default: return "unknown";
  }
}

export function actionMessage(state: ActionResult, kind: ActionKind): string {
  const name = kind === "calendar" ? "Calendar" : kind === "reminder" ? "Reminders" : "Alarms";
  switch (state) {
    case "saved": return kind === "calendar" ? "Event saved in Calendar." : kind === "alarm" ? "Alarm scheduled on this iPhone." : "Reminder saved in Reminders.";
    case "waiting": return "Waiting for this iPhone. Unlock it and return to Deck to resume review.";
    case "busy": return "Another action is awaiting review. Finish that one first.";
    case "denied": return `Access to ${name} is off. You can allow it in iPhone Settings and review again.`;
    case "unsupported": return "Alarms require iOS 26 or later. Try a reminder instead.";
    case "invalid": return "Check the title, time and time zone before reviewing again.";
    case "noDestination": return `Choose a writable default in ${name} and review again.`;
    case "cancelled": return "Cancelled. Nothing was saved.";
    case "unknown": return `Deck couldn’t verify the result. Check ${name} before creating another one.`;
  }
}
