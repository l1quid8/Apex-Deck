import type { Backend, HostEntry } from "../backend";
import type { AlfredTransferLocations as Locations, AlfredScheduleReview, AlfredTransferAsset, AlfredTransferReport as Report, AlfredTransferRequest as Request, AlfredTransferRoute as Route } from "../generated/protocol.ts";

export const LOCATIONS = "alfred_agent_location_v1";
export const TRANSFER = "alfred_owner_transfer_v1";
export type Connections = { hosts: HostEntry[]; backend(id: string): Backend };
export type Move = {
  source: Report; destination: Report;
  sourceName: string; destinationName: string;
  local: Backend; remote: Backend; selected?: Route;
};
export type Step = Exclude<Request["step"], "cancelOffer" | "inspect" | "locations" | "inspectRoute" | "readPiece" | "acceptPiece" | "clearPieces" | "reviewSchedule" | "prepareReturn" | "checkReturn">;

function owner(backend: Backend, paired = false): string {
  const status = backend.host?.connection.get().status;
  if (status?.kind !== "connected" || !status.hostId || status.hostId === "local" || !backend.supports?.(paired ? LOCATIONS : TRANSFER)) {
    throw new Error("Reconnect both machines and update Deck to move this agent.");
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

function check(connections: Connections, move: Pick<Move, "source" | "local" | "remote" | "selected">) {
  const route = move.source.approval.route;
  const entry = destination(connections, route);
  if (!move.remote.supports?.("alfred_paired_setup_v1")) throw new Error("Update the paired destination before moving Alfred.");
  if (connections.backend("local") !== move.local || connections.backend(entry.id) !== move.remote
      || owner(move.local, !!move.selected) !== route.sourceHostId || owner(move.remote, !!move.selected) !== route.destinationHostId) {
    throw new Error("The connected machine changed. Review the move again.");
  }
}

export function destinationProblem(connections: Connections, entry: HostEntry): string | undefined {
  if (entry.transport !== "paired" || entry.tier !== "full" || !entry.daemonHostId || !entry.hostEndpointId)
    return "Pair with full access";
  if (connections.hosts.some(h => h.id !== entry.id && (h.daemonHostId === entry.daemonHostId || h.hostEndpointId === entry.hostEndpointId)))
    return "Check duplicate connections";
  try {
    const route = connections.backend(entry.id);
    const status = route.host?.connection.get().status;
    if (status?.kind !== "connected") return "Offline";
    if (status.hostId !== entry.daemonHostId) return "Identity changed";
    if (![LOCATIONS, "alfred_return_preview_v1", "alfred_paired_setup_v1"].every(cap => route.supports?.(cap))) return "Update Deck";
  } catch { return "Reconnect"; }
}

export async function moveLocations(live: () => Connections, entry?: HostEntry): Promise<Locations> {
  const key = entry?.id ?? "local";
  const backend = live().backend(key);
  const hostId = owner(backend, true);
  const verify = () => {
    const current = live().hosts.find(host => host.id === key);
    if (live().backend(key) !== backend || owner(backend, true) !== hostId ||
      (entry && (!current || current.hostEndpointId !== entry.hostEndpointId || current.daemonHostId !== entry.daemonHostId ||
        destinationProblem(live(), current)))) throw new Error("The connection changed. Check your machines again.");
  };
  verify();
  const result = await backend.call<Locations>("personal_transfer", {
    request: { step: "locations" }, ...(entry ? { expectedHostId: hostId } : {}),
  });
  verify();
  if (result.hostId !== hostId || !result.endpointId || (entry
      ? result.endpointId !== entry.hostEndpointId || !result.clientEndpointId
      : result.clientEndpointId != null)) throw new Error("The machine identity changed. Check your machines again.");
  return result;
}

export async function cancellableOffer(live: () => Connections, route: Route) {
  const local = await moveLocations(live);
  return local.pending.find(p => p.canCancel && sameRoute(p.route, route))?.targetId;
}

export async function cancelOffer(live: () => Connections, route: Route, targetId: string) {
  const local = live().backend("local");
  if (!targetId || owner(local, true) !== route.sourceHostId ||
      await cancellableOffer(live, route) !== targetId || live().backend("local") !== local)
    throw new Error("The original changed. Check the move again.");
  const request: Request = { step: "cancelOffer", route, targetId };
  const {approval} = await local.call<Report>("personal_transfer", {request});
  if (approval.phase !== "discarded" || !sameRoute(approval.route, route) || live().backend("local") !== local)
    throw new Error("Check this computer to confirm the move stopped.");
}

export async function inspectMove(live: () => Connections, selected?: Route): Promise<Move> {
  const local = live().backend("local");
  const id = owner(local, !!selected);
  const request: Request = selected ? { step: "inspectRoute", route: selected } : { step: "inspect" };
  if (selected && (id !== selected.sourceHostId || destinationProblem(live(), destination(live(), selected))))
    throw new Error("Reconnect the original and the paired destination before continuing.");
  const source = await local.call<Report>("personal_transfer", { request });
  if (selected && !sameRoute(selected, source.approval.route)) throw new Error("The selected route changed.");
  if (source.role !== "source" || source.approval.route.sourceHostId !== id) throw new Error("Check the original machine's identity.");
  const entry = destination(live(), source.approval.route);
  const remote = live().backend(entry.id);
  const pair = { source, local, remote, selected };
  check(live(), pair);
  const other = await call(pair, "destination", request);
  check(live(), pair);
  if (other.role !== "destination" || !sameRoute(source.approval.route, other.approval.route)) {
    throw new Error("The two machines disagree about which assistant to move. Review both settings.");
  }
  return { ...pair, destination: other, sourceName: "This computer", destinationName: entry.name };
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
  return inspectMove(live, move.selected);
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
  let offered: Report | undefined;
  switch (step) {
    case "offer": offered = await call(move, "source", { step, approval: source.approval, ready: target.ready!, files, confirmCopy: true }); break;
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
  const next = await inspectMove(live, move.selected);
  const attempt = offered?.approval.attempt ?? source.approval.attempt;
  if (move.selected && (!attempt || next.source.approval.attempt !== attempt ||
      next.local !== move.local || next.remote !== move.remote)) {
    throw new Error("Another move changed this agent. Review both machines again.");
  }
  return next;
}

/** One explicit review authorizes this specific sequence. A disconnect or
 * stale checkpoint ends the sequence. Reopening never resumes writes. */
export async function performMove(live: () => Connections, move: Move, step: Step,
  files: AlfredTransferAsset[], progress: (step: Step) => void) {
  const forward: Step[] = ["offer", "stage", "freeze", "activate"];
  const plan: Step[] = !move.selected ? [step]
    : forward.includes(step) ? forward.slice(forward.indexOf(step))
    : step === "release" && move.destination.approval.phase === "active" ? ["release", "restore"]
    : [step];
  for (const action of plan) {
    progress(action);
    move = await advanceMove(live, move, action, files);
  }
  return move;
}
