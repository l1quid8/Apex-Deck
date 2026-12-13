import { readArtifacts, type ArtifactFile } from "./artifacts.ts";

export interface ArtifactSnapshot {
  revision: string;
  file: unknown;
}

export interface ArtifactSaveResult extends ArtifactSnapshot {
  status: "saved" | "conflict";
}

export interface ArtifactUpdateStore {
  artifactsLoadVersioned(room: string): Promise<ArtifactSnapshot>;
  artifactsSaveVersioned(room: string, file: ArtifactFile, revision: string): Promise<ArtifactSaveResult>;
}

/** Replay the operation, not a stale replacement file, when another device saves first. */
export async function updateArtifacts<T>(
  store: ArtifactUpdateStore,
  room: string,
  edit: (file: ArtifactFile) => { file: ArtifactFile; value: T },
  initial?: ArtifactSnapshot,
): Promise<{ snapshot: ArtifactSnapshot; file: ArtifactFile; value: T }> {
  let snapshot = initial ?? await store.artifactsLoadVersioned(room);
  for (let attempt = 0; attempt < 5; attempt++) {
    if (typeof snapshot?.revision !== "string" || !("file" in snapshot)) {
      throw new Error("This host does not support safe artifact updates.");
    }
    // The display parser tolerates malformed files; a writer must not replace one with an empty list.
    const raw = snapshot.file;
    if (raw !== null && (typeof raw !== "object" || !("version" in raw) || raw.version !== 1 || !("artifacts" in raw) || !Array.isArray(raw.artifacts))) {
      throw new Error("The saved artifact file could not be read safely.");
    }
    const current = readArtifacts(raw);
    const next = edit(current);
    if (next.file === current) return { snapshot, file: current, value: next.value };
    const reply = await store.artifactsSaveVersioned(room, next.file, snapshot.revision);
    if (typeof reply?.revision !== "string" || !("file" in reply)) {
      throw new Error("The host did not confirm the artifact update.");
    }
    if (reply.status === "saved") return { snapshot: reply, file: readArtifacts(reply.file), value: next.value };
    if (reply.status !== "conflict") throw new Error("The host returned an unknown artifact save status.");
    snapshot = reply;
  }
  throw new Error("Artifacts kept changing on another device. Please try again.");
}
