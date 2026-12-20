import type { ChatEntry, ChatProfile } from "./chatCatalog";
import type { DesktopChats } from "./desktopChats";

export interface TopicDestination {
  profiles(): Promise<ChatProfile[]>;
  create(profile: string): Promise<ChatEntry>;
  send(row: ChatEntry, text: string): void;
  open(row: ChatEntry): void;
  saved: Record<string,string>;
}

export function desktopDestination(chats: DesktopChats, host: string, source: ChatEntry | null, open: TopicDestination["open"]): TopicDestination | undefined {
  if (!chats.online(host) || !chats.rooms[host] || !chats.delivery || chats.deliveryProblem ||
      (source?.kind === "chat" && chats.delivery.hasPendingDelivery(JSON.stringify([host, source.id])))) return;
  return {
    profiles: () => chats.profiles(host),
    saved: source?.profiles ?? {},
    create: id => chats.create(host, [id]),
    send: (row, body) => chats.send(row, body),
    open,
  };
}

/** Never retry against the source after a failed or uncertain delivery. */
export async function routeQuestion(destination: TopicDestination, participant: string, body: string,
  valid: () => boolean, clear: () => void, decide = newChatDecision) {
  const profile = destination.saved[participant] ?? participant;
  const available = await destination.profiles();
  if (!valid()) return true;
  if (!available.some(p => p.ok && p.profile.id === profile)) return false;
  const choice = await decide(profile);
  if (!valid() || choice === "cancel") return true;
  if (choice === "stay") return false;
  const row = await destination.create(profile);
  if (!valid()) return true;
  destination.send(row, body);
  clear();
  destination.open(row);
  return true;
}

function newChatDecision(profile: string) {
  return new Promise<"stay" | "split" | "cancel">(resolve => {
    const dialog = document.createElement("dialog");
    dialog.style.cssText = "max-width:min(380px,90vw);padding:20px;border:1px solid #8886;border-radius:14px;color-scheme:light dark;background:Canvas;color:CanvasText";
    dialog.setAttribute("aria-label", "New topic");
    const label = document.createElement("p");
    dialog.append(label);
    let seconds = 6;
    const update = () => { label.textContent = "New topic detected. Sending to " + profile + " in a separate chat in " + seconds + "s."; };
    const finish = (result: "stay" | "split" | "cancel") => {
      clearInterval(timer);
      dialog.remove();
      resolve(result);
    };
    for (const [name, action] of [["Keep here","stay"],["New chat","split"],["Cancel","cancel"]] as const) {
      const button = document.createElement("button");
      button.textContent = name;
      button.style.cssText = "padding:10px;margin:3px;border:1px solid #8888;border-radius:8px;color:inherit;background:transparent;cursor:pointer";
      button.onclick = () => finish(action);
      dialog.append(button);
    }
    const timer = setInterval(() => {
      if (document.hidden) return;
      if (--seconds === 0) finish("split");
      else update();
    }, 1000);
    dialog.oncancel = () => finish("cancel");
    update();
    document.body.append(dialog);
    dialog.showModal();
  });
}
