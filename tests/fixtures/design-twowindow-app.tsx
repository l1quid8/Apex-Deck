import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { getBackend } from "../../src/backend.ts";
import { ChatPane } from "../../src/ChatPane.tsx";
import { RightPanel } from "../../src/RightPanel.tsx";
import { ArtifactsPanel } from "../../src/ArtifactsPanel.tsx";
import { DesignPanel } from "../../src/DesignPanel.tsx";
import { defaultPanel, openTab } from "../../src/rightPanelModel.ts";
import { dockPoppedDesign } from "../../src/popoutModel.ts";
import "../../src/styles.css";
import "../../src/right-panel.css";

const base = await getBackend();
const bot = { id: "bot", display_name: "Bot", persona: "", access: "read", effort: null, backend: { kind: "scripted", lines: ["[pass]"] } };
const snapshot: any = {
  participants: [bot],
  options: { policy: "mention", max_bot_hops: 3 },
  transcript: [{ id: "m1", seq: 1, speaker: { kind: "bot", id: "bot" }, text: "Here is the phone design.", at: 1 }],
  changes: [{ seq: 0, by: "bot", path: "design/Phone/canvas.json", added: 1, removed: 0, diff: "" }],
};
const backend: any = {
  ...base,
  host: undefined,
  roomCreate: async () => ({ ...snapshot, usage: {}, changes: snapshot.changes }),
  roomState: async () => ({ recovery_seq: 1, snapshot, active: [], approvals: [] }),
  roomClose: async () => {},
  roomSteps: async () => null,
  onRoomEvent: async () => () => {},
  onPtyData: async () => () => {},
  onPtyExit: async () => () => {},
  artifactsLoad: async () => ARTIFACTS,
  artifactsSave: async () => null,
  saveAttachment: async (_id: string, name: string) => "/tmp/project/attachments/" + name,
};
const ARTIFACTS: any = {
  version: 1,
  artifacts: [
    { id: "a1", kind: "design", title: "Home", path: "design/Home/canvas.json", versions: [{ n: 1, source: "{}", by: "bot", seq: 1, at: 1 }] },
    { id: "a2", kind: "design", title: "Phone", path: "design/Phone/canvas.json", versions: [{ n: 1, source: "{}", by: "bot", seq: 2, at: 2 }] },
  ],
};

(window as any).__closed = [];
/** The detached conversation's turn wrote Home, so its badge proves a Phone -> Home switch. */
const conversationSnapshot: any = { ...snapshot, changes: [{ seq: 0, by: "bot", path: "design/Home/canvas.json", added: 1, removed: 0, diff: "" }] };
const conversationBackend: any = {
  ...backend,
  roomCreate: async () => ({ ...conversationSnapshot, usage: {}, changes: conversationSnapshot.changes }),
  roomState: async () => ({ recovery_seq: 1, snapshot: conversationSnapshot, active: [], approvals: [] }),
};

const popout = (window as any).__popout;
(window as any).apexDeck = {
  popout: {
    close: async (token: string) => { (window as any).__closed.push(token); popout.close(token); },
    onAction: (cb: any) => popout.onAction(cb),
  },
};

function Conversation({ onOpenDesign }: { onOpenDesign: (path: string) => void }) {
  return (
    <ChatPane
      pane={{ id: "one", workspaceId: "w1", kind: "chat", title: "T" }}
      cwd="/tmp/project"
      agents={[bot as any]}
      backend={conversationBackend}
      focused
      visible
      attach
      onOpenDesign={onOpenDesign}
      workspaceName="W"
      profiles={[]}
      onProfilesChange={() => {}}
      disabledProviders={[]}
      followArtifacts={false}
    />
  );
}

function Main() {
  const [panel, setPanel] = useState<any>(() => ({ ...openTab(defaultPanel(), "artifacts", 1), open: true }));
  const [popped, setPopped] = useState<any[]>([{ token: "design", id: "design", tab: { id: "design", kind: "design", usedAt: 0, designPath: "design/Home/canvas.json" }, spot: { index: 1, active: "artifacts" } }]);
  const openDesign = (designPath: string) => {
    const next = dockPoppedDesign(popped, designPath, Date.now());
    if (next.closeToken !== null) {
      setPopped(next.popped);
      void (window as any).apexDeck.popout.close(next.closeToken);
    }
    setPanel(next.apply);
  };
  const latest = useRef(openDesign);
  latest.current = openDesign;
  useEffect(() => { popout.onAction((_t: string, action: any) => { if (action && action.type === "open-design") latest.current(action.path); }); }, []);
  (window as any).fixture = { panel, popped };
  const bodies: any = {
    artifacts: () => <div className="right-artifacts-slot" />,
    design: (tab: any) => <DesignPanel designPath={tab.designPath} />,
    dashboard: () => null, tasks: () => null, details: () => null, files: () => null,
    worktrees: () => null, phone: () => null, terminal: () => null, plan: () => null, browser: () => null,
  };
  return (
    <div style={{ display: "flex", height: "100vh" }}>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Conversation onOpenDesign={openDesign} />
      </div>
      <div style={{ width: 420, height: "100vh" }}>
        <RightPanel state={panel} onChange={setPanel} onClose={() => {}} onFull={() => {}}
          onOpenTool={(kind: any) => {
            if (kind !== "design") { setPanel((p: any) => openTab(p, kind, Date.now())); return; }
            const detached = popped.find((r) => r.tab.kind === "design");
            openDesign(detached ? detached.tab.designPath : "");
          }}
          bodies={bodies} />
      </div>
    </div>
  );
}

function DesignPopout() {
  return <div>{DesignPanel ? <DesignPanel designPath="design/Home/canvas.json" /> : null}<span id="home-window">Home is detached here</span></div>;
}

function ChatPopout() {
  return <Conversation onOpenDesign={(path: string) => popout.send({ type: "open-design", path })} />;
}

function ArtifactsPopout() {
  const [view, setView] = useState<any>({ artifactId: null, n: null, list: true });
  return <ArtifactsPanel file={ARTIFACTS} view={view} onView={setView} onClose={() => {}} overlay={false}
    nameOf={() => "Bot"} colorOf={() => "#888"} onOpenLink={() => {}} backend={backend} problem=""
    onOpenDesign={(path: string) => popout.send({ type: "open-design", path })} />;
}

const role = new URLSearchParams(location.search).get("popout");
const host = document.getElementById("root")!;
createRoot(host).render(role === "design" ? <DesignPopout /> : role === "artifacts" ? <ArtifactsPopout /> : role === "chat" ? <ChatPopout /> : <Main />);
