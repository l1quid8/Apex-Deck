import type { Backend } from "../backend.ts";

type Change = import("../generated/protocol").HostEvents["personal-changed"];

export function watchConversation(route: Backend, actions: {
  seen(change: Change): boolean;
  read(): Promise<void>;
  disconnected(): void;
  visible(): boolean;
}) {
  const connection = route.host?.connection;
  const owner = () => {
    const status = connection?.get().status;
    return status?.kind === "connected" ? status.hostId : undefined;
  };
  const cleanup: (() => void)[] = [];
  let stopped = false, running = false, again = false;
  let hearingChanges = false, hearingTasks = false;
  let connected = owner(), generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let poll: ReturnType<typeof setTimeout> | undefined;
  const schedulePoll = () => {
    clearTimeout(poll);
    if (stopped) return;
    const live = hearingChanges && hearingTasks && route.supports?.("personal_assistant");
    poll = setTimeout(() => { if (!running) refresh(); }, live ? 30_000 : 2500);
  };
  const refresh = () => {
    if (stopped) return;
    clearTimeout(timer);
    timer = undefined;
    if (!actions.visible() || (connection && !connected)) { schedulePoll(); return; }
    if (running) { again = true; return; }
    running = true;
    const current = generation;
    const finish = () => {
      if (stopped || current !== generation) return;
      running = false;
      if (again) { again = false; refresh(); }
      else schedulePoll();
    };
    void actions.read().then(finish, finish);
  };
  const soon = () => {
    if (stopped || (connection && !connected) || timer !== undefined || !actions.visible()) return;
    timer = setTimeout(refresh, 50);
  };
  const listen = (pending: Promise<() => void> | undefined, active: () => void) => {
    void pending?.then(stop => {
      if (stopped) { stop(); return; }
      cleanup.push(stop);
      active();
    }, () => {});
  };
  listen(route.onAssistantChanged?.(change => { if (!actions.seen(change)) soon(); }), () => { hearingChanges = true; });
  listen(route.onAssistantTasksChanged?.(soon), () => { hearingTasks = true; });
  if (connection?.subscribe) cleanup.push(connection.subscribe(() => {
    const next = owner();
    if (next === connected || stopped) return;
    connected = next;
    generation++;
    running = again = false;
    clearTimeout(poll);
    clearTimeout(timer);
    timer = undefined;
    actions.disconnected();
    if (connected) refresh();
  }));
  if (connection && !connected) actions.disconnected();
  else refresh();
  return {
    refresh,
    stop() {
      if (stopped) return;
      stopped = true;
      clearTimeout(timer);
      clearTimeout(poll);
      for (const off of cleanup) off();
    },
  };
}
