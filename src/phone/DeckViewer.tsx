import { useEffect, useRef, useState } from "react";
import type { PhoneHost } from "../phoneBackend";
import { openDeckViewer, type ViewedWindow } from "./deckViewerSession";

export function DeckViewer({ host, hostId }: { host: PhoneHost; hostId: string }) {
  const session = useRef<ReturnType<typeof openDeckViewer>>(null);
  const [view, show] = useState<ViewedWindow | null>(null);
  const [message, setMessage] = useState("");
  useEffect(() => {
    const stop = () => session.current?.stop();
    window.addEventListener("pagehide", stop);
    document.addEventListener("visibilitychange", stop);
    return () => {
      window.removeEventListener("pagehide", stop);
      document.removeEventListener("visibilitychange", stop);
      stop();
    };
  }, [host, hostId]);

  function start() {
    if (session.current) return;
    setMessage("");
    session.current = openDeckViewer(host, hostId, show, reason => {
      session.current = null;
      show(null);
      setMessage(reason);
    });
  }
  if (!view) return <div className="ph-list">
    <button type="button" className="ph-srow ph-preference" onClick={start}>
      <span className="ph-grow">
        <strong>View Alfred</strong>
        <small>{message || "On this computer, open Alfred and choose View → Share Alfred…"}</small>
      </span>
    </button>
  </div>;

  const status = view.state === "waiting" ? "Waiting for permission on the computer…"
    : view.state === "controls" ? "Waiting for navigation approval…"
    : view.controls ? "Navigation allowed for up to one minute" : "View only";
  return <section className="ph-group ph-padded" aria-label="Shared Alfred window">
    <p role="status">{status}</p>
    {view.jpeg && <img alt="Alfred on your computer" draggable={false} src={"data:image/jpeg;base64," + view.jpeg}
      style={{ width: "100%", maxHeight: "55dvh", objectFit: "contain", WebkitTouchCallout: "none" }} />}
    {view.controls ? <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
      {(["chat", "tasks", "scrollUp", "scrollDown"] as const).map((action, index) =>
        <button key={action} type="button" disabled={!view.frame} onClick={() => session.current?.act(action)}>
          {["Chat", "Tasks", "↑ Scroll up", "↓ Scroll down"][index]}
        </button>)}
    </div> : view.state === "viewing" && <button type="button" className="ph-wide" disabled={!view.frame}
      onClick={() => session.current?.requestControls()}>Request controls</button>}
    <button type="button" className="ph-plain ph-wide" onClick={() => session.current?.stop()}>Stop sharing</button>
  </section>;
}
