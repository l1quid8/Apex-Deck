import type { Backend, HostEntry } from "../backend";
import type { AlfredScheduleReview, AlfredTransferAsset, AlfredTransferReport as Report, AlfredTransferRequest as Request, AlfredTransferRoute as Route } from "../generated/protocol.ts";

export const TRANSFER = "alfred_owner_transfer_v1";
export type Connections = { hosts: HostEntry[]; backend(id: string): Backend };
export type Move = {
  source: Report; destination: Report;
  sourceName: string; destinationName: string;
  local: Backend; remote: Backend;
};
export type Step = Exclude<Request["step"], "inspect" | "readPiece" | "acceptPiece" | "clearPieces" | "reviewSchedule" | "prepareReturn" | "checkReturn">;

function owner(backend: Backend): string {
  const status = backend.host?.connection.get().status;
  if (status?.kind !== "connected" || !status.hostId || status.hostId === "local" || !backend.supports?.(TRANSFER)) {
    throw new Error("Connect both machines and enable Alfred moves on each one. Your current assistant stays on its machine.");
  }
  if (!backend.supports("alfred_return_preview_v1")) {
    throw new Error("Update both machines to verify the return copy before stopping Alfred.");
  }
  return status.hostId;
}

function destination(connections: Connections, route: Route) {
  const matches = connections.hosts.filter(entry => entry.remote && entry.transport === "paired"
    && entry.tier === "full" && entry.hostEndpointId === route.destinationEndpointId && entry.daemonHostId === route.destinationHostId);
  if (matches.length !== 1) throw new Error("Reconnect the paired destination with full access. An active local assistant can keep working. A frozen one stays read-only.");
  return matches[0];
}

function sameRoute(a: Route, b: Route): boolean {
  return a.sourceHostId === b.sourceHostId && a.sourceEndpointId === b.sourceEndpointId
    && a.destinationHostId === b.destinationHostId && a.destinationEndpointId === b.destinationEndpointId
    && a.sourceAssistantId === b.sourceAssistantId && a.profileAssistantId === b.profileAssistantId
    && a.clientEndpointId === b.clientEndpointId;
}

function check(connections: Connections, move: Pick<Move, "source" | "local" | "remote">) {
  const route = move.source.approval.route;
  const entry = destination(connections, route);
  if (!move.remote.supports?.("alfred_paired_setup_v1")) throw new Error("Update the paired destination before moving Alfred.");
  if (connections.backend("local") !== move.local || connections.backend(entry.id) !== move.remote
      || owner(move.local) !== route.sourceHostId || owner(move.remote) !== route.destinationHostId) {
    throw new Error("The connected machine changed. Review the move again.");
  }
}

export async function inspectMove(live: () => Connections): Promise<Move> {
  const local = live().backend("local");
  const id = owner(local);
  const source = await local.call<Report>("personal_transfer", { request: { step: "inspect" } });
  if (source.role !== "source" || source.approval.route.sourceHostId !== id) throw new Error("Check the original machine's identity.");
  const entry = destination(live(), source.approval.route);
  const remote = live().backend(entry.id);
  const pair = { source, local, remote };
  check(live(), pair);
  const other = await call(pair, "destination", { step: "inspect" });
  check(live(), pair);
  if (other.role !== "destination" || !sameRoute(source.approval.route, other.approval.route)) {
    throw new Error("The two machines disagree about which assistant to move. Review both settings.");
  }
  return { ...pair, destination: other, sourceName: local.host?.name || "This computer", destinationName: entry.name };
}

export function availableSteps(move: Move): Step[] {
  const { source: from, destination: to } = move;
  const local = from.approval.phase, remote = to.approval.phase;
  const same = !!from.approval.attempt && from.approval.attempt === to.approval.attempt && from.targetId === to.targetId;
  const valid = !from.blocker && !to.blocker && same && from.approval.digest === to.approval.digest;
  if (remote === "active") return local === "frozen" && same && !to.blocker ? ["release"] : [];
  if (local === "frozen") {
    if (!same) return [];
    if (remote === "released" && to.proof) return ["restore"];
    if (remote === "staged") return valid && from.proof ? ["activate", "release"] : ["release"];
    return [];
  }
  if (remote === "staged") return local === "offered" && valid && to.proof ? ["freeze", "release"] : ["release"];
  if (local === "offered") return from.proof && !from.blocker && to.ready && !same ? ["stage", "discard"] : ["discard"];
  return !from.blocker && to.ready && ["ready", "restored", "discarded"].includes(local) ? ["offer"] : [];
}

function call(move: Pick<Move, "local" | "remote" | "source">, side: Report["role"], request: Request) {
  if (side === "source") return move.local.call<Report>("personal_transfer", { request });
  const expectedHostId = move.source.approval.route.destinationHostId;
  return move.remote.call<Report>("personal_transfer", { request, expectedHostId });
}

async function relay(live: () => Connections, move: Move, returning: boolean,
    preview?: { manifest: NonNullable<Report["proof"]>; files: AlfredTransferAsset[] }) {
  const { source, destination } = move;
  const [from, to] = returning ? [destination, source] : [source, destination];
  const manifest = preview?.manifest ?? from.proof!;
  const start = to.receivedBatch === manifest.body ? to.received : 0;
  for (let index = start; index < manifest.count; index++) {
    check(live(), move);
    const { proof } = await call(move, from.role, preview
      ? { step: "prepareReturn", approval: from.approval, files: preview.files, index }
      : { step: "readPiece", approval: from.approval, index });
    check(live(), move);
    if (proof?.body !== manifest.body || proof.count !== manifest.count || !proof.part) {
      throw new Error("The copy changed during transfer. Check both machines again.");
    }
    const result = await call(move, to.role, { step: "acceptPiece", approval: to.approval, proof, index });
    if (result.receivedBatch !== manifest.body || result.received !== index + 1) {
      throw new Error("The receiving machine could not verify the copy.");
    }
  }
}

export async function reviewSchedule(live: () => Connections, move: Move, schedule: AlfredScheduleReview, argv: string[]) {
  check(live(), move);
  const { destination: target } = move;
  const folder = target.folder;
  if (target.approval.phase !== "active" || !availableSteps(move).includes("release") || !folder || !argv[0]?.trim()
      || !target.jobs.some(job => job.sourceId === schedule.sourceId && job.version === schedule.version)
      || target.bindings.some(binding => binding.attempt === target.approval.attempt && binding.sourceId === schedule.sourceId)) {
    throw new Error("Review this schedule and the new folder before continuing.");
  }
  await call(move, "destination", { step: "reviewSchedule", approval: target.approval, schedule, folder, argv, confirmReplacement: true });
  check(live(), move);
  return inspectMove(live);
}

export async function advanceMove(live: () => Connections, move: Move, step: Step, files: AlfredTransferAsset[] = []): Promise<Move> {
  check(live(), move);
  if (!availableSteps(move).includes(step)) throw new Error("Review the current transfer step first.");
  const { source, destination: target } = move;
  if (step === "stage" || step === "restore") {
    await relay(live, move, step === "restore");
    check(live(), move);
  }
  if (step === "discard" && target.received > 0) {
    await call(move, "destination", { step: "clearPieces", approval: target.approval });
    check(live(), move);
  }
  switch (step) {
    case "offer": await call(move, "source", { step, approval: source.approval, ready: target.ready!, files, confirmCopy: true }); break;
    case "stage": await call(move, "destination", { step, approval: target.approval, offer: source.proof! }); break;
    case "discard": await call(move, "source", { step, approval: source.approval }); break;
    case "freeze": await call(move, "source", { step, approval: source.approval, staged: target.proof!, confirmReadOnly: true }); break;
    case "activate": await call(move, "destination", { step, approval: target.approval, frozen: source.proof!, confirmProvider: true, confirmNewAccess: true }); break;
    case "release": {
      let acceptedReturn: string | undefined;
      if (target.approval.phase === "active") {
        const { proof } = await call(move, "destination", { step: "prepareReturn", approval: target.approval, files });
        check(live(), move);
        if (!proof?.body || !Number.isSafeInteger(proof.count) || proof.count < 1) {
          throw new Error("Couldn’t verify the return copy. Update both machines and try again.");
        }
        await relay(live, move, true, { manifest: proof, files });
        check(live(), move);
        const receipt = await call(move, "source", { step: "checkReturn", approval: source.approval, preview: proof });
        check(live(), move);
        if (!receipt.acceptedReturn) throw new Error("The original computer couldn’t confirm the return copy.");
        acceptedReturn = receipt.acceptedReturn;
      }
      await call(move, "destination", { step, files, approval: target.approval, confirmReadOnly: true, acceptedReturn });
      break;
    }
    case "restore": await call(move, "source", { step, approval: source.approval, released: target.proof!, confirmRestore: true }); break;
  }
  check(live(), move);
  return inspectMove(live);
}
