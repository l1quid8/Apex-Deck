import type { PhoneRequest, ViewAction } from "../generated/protocol";
import type { PhoneHost } from "../phoneBackend";

export interface ViewedWindow {
  state: "waiting" | "viewing" | "controls";
  jpeg: string | null;
  frame: number;
  controls: boolean;
  seconds: number;
}

export function openDeckViewer(host: PhoneHost, expectedHostId: string, show: (view: ViewedWindow) => void, ended: (message: string) => void) {
  const route = host.connection.get().status;
  const current = () => route.kind === "connected" && route.hostId === expectedHostId &&
    host.connection.get().status === route && host.supports("deck_viewer_v1");
  let timer: ReturnType<typeof setTimeout>;
  let closed = false;
  let id = "";
  let view: ViewedWindow = { state: "waiting", jpeg: null, frame: 0, controls: false, seconds: 0 };
  const send = <T>(request: PhoneRequest) => host.backend.call<T>("deck_viewer_phone", { expectedHostId, request });
  const release = () => {
    if (id && current()) void send({ kind: "stop", id }).catch(() => {});
  };
  function stop(message = "") {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    unsubscribe();
    release();
    ended(message);
  }
  const unsubscribe = host.connection.subscribe(() => { if (!current()) stop("Sharing ended when the connection changed."); });

  async function step(request: PhoneRequest) {
    if (closed) return;
    if (!current()) { stop("Reconnect to this computer to start sharing."); return; }
    clearTimeout(timer);
    timer = setTimeout(() => stop("The computer stopped responding."), 7000);
    view = { ...view, frame: 0 };
    show(view);
    try {
      if (request.kind === "ask") {
        const offer = await send<{ id: string }>(request);
        if (!offer?.id || typeof offer.id !== "string") throw new Error();
        id = offer.id;
        if (closed) { release(); return; }
      } else if (request.kind === "poll") {
        const result = await send<ViewedWindow>(request);
        if (closed) return;
        if (!current() || !["waiting", "controls", "viewing"].includes(result.state) ||
          (result.jpeg !== null && (typeof result.jpeg !== "string" || result.jpeg.length > 262144 || !result.jpeg.startsWith("/9j/")))) throw new Error();
        view = { ...result, frame: result.jpeg ? result.frame : 0, jpeg: result.jpeg ?? view.jpeg };
        show(view);
      } else {
        const reply = await send<{ accepted: boolean; reason?: string }>(request);
        if (closed) return;
        if (reply?.accepted === false && (reply.reason === "controls_required" || reply.reason === "frame_changed" || reply.reason === "unsupported")) {
          view = { ...view, controls: reply.reason !== "controls_required" && view.controls };
          show(view);
        } else if (reply?.accepted !== true) throw new Error();
      }
      if (closed) return;
      clearTimeout(timer);
      const delay = view.frame ? (view.controls ? 1500 : 800) : view.state === "viewing" ? 250 : 500;
      timer = setTimeout(() => void step({ kind: "poll", id }), delay);
    } catch {
      stop("Sharing ended. On the computer, open Alfred and choose View → Share Alfred… to start again.");
    }
  }
  void step({ kind: "ask" });
  return closed ? null : {
    stop: () => stop(),
    requestControls() {
      if (view.frame && !view.controls && view.state === "viewing") void step({ kind: "controls", id });
    },
    act(action: ViewAction) {
      if (action === "tasks") return;
      if (view.frame && view.controls && view.state === "viewing") void step({ kind: "act", id, frame: view.frame, action });
    },
  };
}
