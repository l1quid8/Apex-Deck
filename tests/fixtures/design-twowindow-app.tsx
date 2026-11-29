// Host data for the production src/main.tsx entry point. App and PopoutApp
// retain their own lifecycle, popout snapshots, IPC routing, and composer.
import { demoBackend } from "../../src/backend";
import { defaultPanel, openDesignTab, openTab } from "../../src/rightPanelModel";

const bot = { id: "bot", display_name: "Bot", persona: "", access: "read", effort: null, backend: { kind: "scripted", lines: ["[pass]"] } };
const folder = "/test/design-worktree";
const devices = ["Home", "Phone"];
const artifactFile = { version: 1, artifacts: devices.map((name, i) => ({
  id: "a" + i, kind: "design", title: name, path: "design/" + name + "/canvas.json",
  versions: [{ n: 1, source: "{}", by: "bot", seq: i + 1, at: 1 }],
})) };
const sources: Record<string, string> = {};
for (const device of devices) {
  const root = "design/" + device + "/";
  sources[root + "canvas.json"] = JSON.stringify({version:1, name:device, pages:[{id:"overview",name:"Overview"}],
    artboards:[{id:"overview",page:"overview",name:device + " overview",file:"Overview.dc.html",w:360,h:460,x:0,y:0}]});
  sources[root + "Overview.dc.html"] = `<!doctype html><style>*{box-sizing:border-box}body{margin:0;padding:24px;background:#edf1ed;color:#16392c;font:16px system-ui}header{font-size:13px;letter-spacing:2px;text-transform:uppercase}h1{font:52px/1 Georgia;margin:42px 0 18px}section{padding:16px 0;border-top:1px solid #9db3a3}strong{display:block;font-size:18px}small{color:#446851}</style>
    <header>Field notes</header><h1>Weekend<br>itinerary</h1><section><small>Saturday · 09:00</small><strong>Trailhead coffee</strong></section><section><small>Saturday · 11:30</small><strong>Ridge walk</strong></section><section><small>Sunday · 08:00</small><strong>Coastal loop</strong></section>`;
}
const transcript = {
  participants: [bot], options: { policy: "mention", max_bot_hops: 3 }, usage: {},
  transcript: [{ id:"m1", seq:1, speaker:{kind:"bot",id:"bot"},text:"Here is the Home design.",at:1 }],
  changes: [{seq:0,by:"bot",path:"design/Home/canvas.json",added:1,removed:0,diff:""}],
};

export async function electronBackend() {
  const base = demoBackend();
  const rightPanel = openDesignTab(openTab(defaultPanel(), "artifacts", 1), "design/Home/canvas.json", 2, {cwd:folder,host:"local"});
  return {
    ...base,
    sessionLoad: async () => ({
      version:1, section:"threads", activeWorkspace:"w1", focusedPane:"one", rightPanel,
      workspaces:[{id:"w1", name:"Project", path:folder}],
      panes:["one","two"].map(id=>({id,workspaceId:"w1",kind:"chat",title:id,started:true,participants:[bot]})),
      profiles:[],
    }),
    sessionSave: async () => {},
    roomCreate: async () => transcript,
    roomState: async () => ({recovery_seq:2,mounts:[{seq:2,from:"/test/original-worktree",to:folder}],snapshot:transcript,active:[],approvals:[]}),
    artifactsLoad: async () => artifactFile,
    artifactsSave: async () => {},
    workspaceRead: async (file: string) => sources[file] ?? null,
    designRead: async (file: string) => sources[file] ?? null,
    saveAttachment: async (_id: string, name: string) => folder + "/attachments/" + name,
  };
}
