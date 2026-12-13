// A stand-in thread for tests/media-artifacts-component.test.mjs: a scrolling
// transcript of MediaView players inside MediaPinContext, beside the real
// ArtifactsPanel (desktop), or the real phone Artifacts sheet (?phone).
// Phase 1 puts MediaView into the real transcripts; until then this proves Pin.
import { useState } from "react";
import { createRoot } from "react-dom/client";
import { ArtifactsPanel, DEFAULT_VIEW, type PanelView } from "../../src/ArtifactsPanel";
import { MediaPinContext, MediaView } from "../../src/media/MediaView";
import { useArtifactPins } from "../../src/media/artifactPins";
import { pinMedia, type ArtifactFile } from "../../src/artifacts";
import type { MediaRef } from "../../src/media/kinds";
import { PhoneArtifacts } from "../../src/phone/ArtifactSheet";
import "../../src/styles.css";

declare global { interface Window { t: Record<string, any> } }

/** Six seconds of a quiet 220 Hz tone as a WAV file. */
function tone(): ArrayBuffer {
  const rate = 8000, samples = rate * 6, buffer = new ArrayBuffer(44 + samples * 2), view = new DataView(buffer);
  const text = (at: number, s: string) => [...s].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF"); view.setUint32(4, 36 + samples * 2, true); text(8, "WAVEfmt "); view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); view.setUint16(22, 1, true); view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true);
  view.setUint16(32, 2, true); view.setUint16(34, 16, true); text(36, "data"); view.setUint32(40, samples * 2, true);
  for (let i = 0; i < samples; i++) view.setInt16(44 + i * 2, Math.sin((i / rate) * 2 * Math.PI * 220) * 3000, true);
  return buffer;
}

/** A small gradient picture, made on the page. */
async function picture(): Promise<ArrayBuffer> {
  const canvas = document.createElement("canvas");
  canvas.width = 640; canvas.height = 360;
  const g = canvas.getContext("2d")!, fill = g.createLinearGradient(0, 0, 640, 360);
  fill.addColorStop(0, "#3b5bdb"); fill.addColorStop(1, "#e64980");
  g.fillStyle = fill; g.fillRect(0, 0, 640, 360);
  g.fillStyle = "#fff"; g.font = "bold 44px sans-serif"; g.fillText("cover-art.png", 40, 200);
  const blob = await new Promise<Blob>((done) => canvas.toBlob((b) => done(b!), "image/png"));
  return blob.arrayBuffer();
}

const t: Window["t"] = (window.t = { reads: [] as string[], imports: [] as string[], saves: [] as unknown[], deletes: 0 });
const files: Record<string, () => Promise<ArrayBuffer>> = { "/work/out/theme.wav": async () => tone(), "/work/out/cover-art.png": picture };
const readAttachment = async (path: string) => {
  t.reads.push(path);
  const made = files[path];
  if (!made) throw new Error(`No such file: ${path}`);
  return made();
};
const readReply = (by: string) => (t.readers ??= {})[by] ??= (path: string) => { t.imports.push(`${by}:${path}`); return readAttachment(path); };

const song: MediaRef = { kind: "audio", path: "/work/out/theme.wav", by: "forge" };
const cover: MediaRef = { kind: "image", path: "/work/out/cover-art.png", by: "forge" };
const tube: MediaRef = { kind: "embed", url: "https://www.youtube.com/watch?v=abc" };
/** Pinned before "the restart"; its file has since been deleted. */
const gone: ArtifactFile = pinMedia({ version: 1, artifacts: [] }, { kind: "audio", path: "/work/out/old-take.wav", by: "forge" }, Date.now() - 3_600_000, "gone").file;

function Desktop() {
  const [file, setFile] = useState<ArtifactFile>(gone);
  const [view, setView] = useState<PanelView | null>(null);
  const [extra, setExtra] = useState(0);
  const latest = { current: file };
  t.file = file;
  t.view = view;
  t.addMessage = () => setExtra((n) => n + 1);
  t.openList = () => setView({ ...DEFAULT_VIEW, list: true });
  const change = <T,>(edit: (file: ArtifactFile) => { file: ArtifactFile; value: T }, done?: (value: T) => void) => {
    const { file: next, value } = edit(latest.current);
    if (next !== latest.current) {
      latest.current = next;
      t.file = next;
      t.saves.push(next);
      setFile(next);
    }
    done?.(value);
  };
  const pins = useArtifactPins({
    enabled: true, change, readAttachment, readReply,
    show: (artifactId, n) => setView((v) => ({ ...(v ?? DEFAULT_VIEW), artifactId, n, list: false })),
  });
  const row = (i: number) => <p key={i} className="fixture-msg">Message {i + 1}: a line of conversation to scroll past.</p>;
  return <div style={{ display: "flex", height: "100vh" }}>
    <MediaPinContext.Provider value={pins.pin}>
      <div className="transcript fixture-transcript" style={{ flex: 1, minWidth: 0, overflow: "auto", padding: 16 }}>
        {Array.from({ length: 6 }, (_, i) => row(i))}
        <div className="fixture-reply"><strong>Forge</strong><p>Here is the theme and the cover:</p>
          <MediaView item={song} read={readReply("forge")} />
          <div style={{ height: 8 }} />
          <MediaView item={cover} read={readReply("forge")} />
          <div style={{ height: 8 }} />
          <MediaView item={tube} onOpenLink={() => {}} />
        </div>
        {Array.from({ length: 30 + extra }, (_, i) => row(i + 6))}
      </div>
    </MediaPinContext.Provider>
    {view && <div className="right-artifacts-slot" style={{ width: 440, flex: "none", borderLeft: "1px solid var(--line)" }}>
      <ArtifactsPanel file={file} view={view} onView={setView} onClose={() => setView(null)} overlay={false} docked
        nameOf={(id) => id[0].toUpperCase() + id.slice(1)} colorOf={() => "#e8590c"} onOpenLink={() => {}}
        backend={{ artifactSave: async () => {}, artifactOpenExternal: async () => {} } as never} problem="" media={pins.media} />
    </div>}
  </div>;
}

function Phone() {
  let disk: ArtifactFile = gone;
  disk = pinMedia(disk, song, Date.now() - 60_000, "song").file;
  disk = pinMedia(disk, cover, Date.now() - 120_000, "cover").file;
  const backend = {
    artifactsLoad: async () => JSON.parse(JSON.stringify(disk)),
    artifactsLoadVersioned: async () => ({ revision: String(t.saves.length), file: structuredClone(disk) }),
    artifactsSaveVersioned: async (_room: string, next: ArtifactFile, revision: string) => {
      if (revision !== String(t.saves.length)) return { status: "conflict", revision: String(t.saves.length), file: structuredClone(disk) };
      t.saves.push(next);
      disk = next;
      return { status: "saved", revision: String(t.saves.length), file: structuredClone(disk) };
    },
  };
  const [open, setOpen] = useState(true);
  t.closeSheet = () => setOpen(false);
  t.disk = () => disk;
  const params = new URLSearchParams(location.search);
  return <div className="ph-app" style={{ position: "relative", width: 390, height: 844, overflow: "hidden", background: "var(--bg)" }}>
    <div style={{ padding: 20, color: "var(--muted)" }}>Thread</div>
    {open && <div className="ph-sheet-back"><div className="ph-sheet" role="dialog" aria-label="Artifacts">
      <h3 style={{ margin: "8px 0" }}>Artifacts</h3>
      <div style={{ overflow: "auto", paddingBottom: 24 }}>
        <PhoneArtifacts backend={backend as never} room="room-1" open={params.get("open") ?? undefined}
          read={(path, by) => { t.imports.push(`${by}:${path}`); return readAttachment(path); }} />
      </div>
    </div></div>}
  </div>;
}

const phone = new URLSearchParams(location.search).has("phone");
if (phone) await Promise.all([import("../../src/phone/phone.css")]);
createRoot(document.getElementById("root")!).render(phone ? <Phone /> : <Desktop />);
