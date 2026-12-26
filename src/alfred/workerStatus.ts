import type { PersonalWorkerHealth } from "../generated/protocol.ts";

const workers = { starting: "Starting", ready: "Ready", stale: "Check failed or overdue", unavailable: "Unavailable" };
const providers = {
  unconfigured: "Choose a provider",
  unverified: "Provider unverified",
  succeeded: "Latest provider request succeeded",
  failed: "Latest provider request failed",
};
const unavailable = "Status unavailable";

export function describeHealth(health: PersonalWorkerHealth): string {
  const { worker, provider, blockedReason, lastTickAt } = health;
  const checked = lastTickAt == null ? "No successful check yet" :
    "Last check " + new Date(lastTickAt).toLocaleString(undefined, { dateStyle: "short", timeStyle: "medium" });
  const held = blockedReason === "paused" ? "Tasks paused" : blockedReason === "archived" ? "Archived" : null;
  const result = blockedReason === "providerPolicyBlocked" ? "Privacy settings block this provider" : providers[provider] ?? "Provider unknown";
  return [workers[worker] ?? unavailable, held, checked, result].filter(Boolean).join(" · ");
}

export function watchWorkerHealth(row: HTMLElement, read: () => Promise<PersonalWorkerHealth>, show: (text: string) => void) {
  const doc = row.ownerDocument;
  const Observer = doc.defaultView?.IntersectionObserver;
  let visible = !Observer;
  let stopped = false;
  let timer: ReturnType<typeof setTimeout>;
  let turn = 0;
  let pending = 0;
  let waitingForSlot = false;
  const refresh = async () => {
    if (stopped || doc.hidden || !visible) return;
    if (pending >= 2) {
      waitingForSlot = true;
      show(unavailable);
      return;
    }
    waitingForSlot = false;
    pending++;
    const current = ++turn;
    timer = setTimeout(() => {
      turn++;
      show(unavailable);
      void refresh();
    }, 15_000);
    let text: string;
    try { text = describeHealth(await read()); }
    catch { text = unavailable; }
    pending--;
    if (turn !== current) {
      if (waitingForSlot) void refresh();
      return;
    }
    clearTimeout(timer);
    show(text);
    timer = setTimeout(refresh, 15_000);
  };
  const sync = () => {
    if (stopped) return;
    clearTimeout(timer);
    turn++;
    show("Checking…");
    void refresh();
  };
  const observer = Observer && new Observer(entries => {
    visible = entries[entries.length - 1].isIntersecting;
    sync();
  });
  observer?.observe(row);
  doc.addEventListener("visibilitychange", sync);
  if (!observer) sync();
  return () => {
    stopped = true;
    turn++;
    clearTimeout(timer);
    observer?.disconnect();
    doc.removeEventListener("visibilitychange", sync);
  };
}
