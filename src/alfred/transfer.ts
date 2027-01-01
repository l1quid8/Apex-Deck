import type { HostConnectionStore } from "../hostConnections";
import type { Backend, HostEntry } from "../backend";
import type { AlfredTransferLocations as Locations, AlfredScheduleReview, AlfredTransferAsset, AlfredTransferReport as Report, AlfredTransferRequest as Request, AlfredTransferRoute as Route } from "../generated/protocol.ts";

export const LOCATIONS = "alfred_agent_location_v1";
export const TRANSFER = "alfred_owner_transfer_v1";
export type Connections = { hosts: HostEntry[]; backend(id: string): Backend };
export type Move = {
  source: Report; destination: Report;
  sourceName: string; destinationName: string;
  sourceBackend: Backend; destinationBackend: Backend; selected?: Route;
};
export type Step = Exclude<Request["step"], "returnReceipt" | "activationReceipt" | "acknowledgeReturn" | "acknowledgeActivation" | "cancelOffer" | "inspect" | "locations" | "inspectRoute" | "readPiece" | "acceptPiece" | "clearPieces" | "reviewSchedule" | "prepareReturn" | "checkReturn">;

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

type Side = Report["role"];

function pairedSide(route: Route, side: Side) {
  return side === "source" ? route.controller != null : route.controller !== "destination";
}

function connection(connections: Connections, route: Route, side: Side) {
  if (!pairedSide(route, side)) return undefined;
  const matches = connections.hosts.filter(entry => entry.remote && entry.transport === "paired"
    && entry.tier === "full" && entry.hostEndpointId === route[`${side}EndpointId`] && entry.daemonHostId === route[`${side}HostId`]);
  if (matches.length !== 1) throw new Error("Reconnect the paired " + side + " with full access. A frozen agent stays read-only.");
  return matches[0];
}

function sameRoute(a: Route, b: Route): boolean {
  return a.sourceHostId === b.sourceHostId && a.sourceEndpointId === b.sourceEndpointId
    && a.destinationHostId === b.destinationHostId && a.destinationEndpointId === b.destinationEndpointId
    && a.sourceAssistantId === b.sourceAssistantId && a.profileAssistantId === b.profileAssistantId
    && a.clientEndpointId === b.clientEndpointId && (a.controller ?? null) === (b.controller ?? null);
}

function resolve(connections: Connections, route: Route, side: Side, paired: boolean) {
  const entry = connection(connections, route, side);
  const backend = connections.backend(entry?.id ?? "local");
  if (owner(backend, paired) !== route[`${side}HostId`]) throw new Error("The connected machine changed. Review the move again.");
  if (entry && (!backend.supports?.("alfred_paired_setup_v1") || (paired && destinationProblem(connections, entry)))) {
    throw new Error("Update and reconnect the paired " + side + " with full access.");
  }
  return { backend, name: entry?.name ?? "This computer" };
}

function check(connections: Connections, move: Pick<Move, "source" | "sourceBackend" | "destinationBackend" | "selected">) {
  const route = move.source.approval.route;
  if ((move.selected && !sameRoute(move.selected, route))
      || resolve(connections, route, "source", !!move.selected).backend !== move.sourceBackend
      || resolve(connections, route, "destination", !!move.selected).backend !== move.destinationBackend) {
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
  const source = await moveLocations(live, connection(live(), route, "source"));
  return source.pending.find(p => p.canCancel && sameRoute(p.route, route))?.targetId;
}

function submit<T = Report>(backend: Backend, side: Side, route: Route, request: Request) {
  const expectedHostId = side === "source" ? route.sourceHostId : route.destinationHostId;
  return backend.call<T>("personal_transfer", { request, ...(pairedSide(route, side) ? { expectedHostId } : {}) });
}

// Retry only receipt delivery. Never infer activation from a disconnected
// client, and never use a newer offer on the same route to retire an old one.
async function recoverActivation(live: () => Connections, route: Route, targetId: string) {
  const sourceBackend = resolve(live(), route, "source", true).backend;
  const destinationBackend = resolve(live(), route, "destination", true).backend;
  const source = await submit(sourceBackend, "source", route, { step: "inspectRoute", route });
  const pair = { source, sourceBackend, destinationBackend, selected: route };
  const { approval } = source;
  if (source.role !== "source" || approval.phase !== "frozen" || !source.proof ||
      !approval.attempt || !targetId || targetId !== source.targetId || targetId !== "alfred-" + approval.attempt) return;
  check(live(), pair);
  const active = await submit<NonNullable<Report["proof"]>>(destinationBackend, "destination", route,
    {step: "activationReceipt", approval});
  check(live(), pair);
  if (!active?.body || !active.signature || active.count !== 0 || active.part != null) throw new Error("Missing activation receipt.");
  await call(pair, "source", {step: "acknowledgeActivation", approval, active});
}

function sameAttempt(move: Move, targetId: string | null | undefined) {
  const attempt = move.source.approval.attempt;
  return !!attempt && targetId === "alfred-" + attempt && move.source.targetId === targetId &&
    move.destination.targetId === targetId && move.destination.approval.attempt === attempt;
}

function restoredReceipt(move: Move) {
  const {source, destination} = move;
  const receipt = source.proof;
  if (!move.selected || source.approval.phase !== "restored" || destination.approval.phase !== "released" ||
      !sameAttempt(move, source.targetId) || destination.approval.revision === 0 ||
      !receipt?.body || !receipt.signature || receipt.count !== 0 || receipt.part != null) return;
  return receipt;
}

async function acknowledgeReturn(live: () => Connections, move: Move) {
  const restored = restoredReceipt(move);
  if (!restored || !move.destination.proof) return;
  check(live(), move);
  await call(move, "destination", {step: "acknowledgeReturn", approval: move.destination.approval, restored});
}

// The original machine may already be forwarding the agent. Its ordinary
// route inspection must stay closed until that newer move is resolved.
async function recoverReturn(live: () => Connections, backend: Backend,
    item: NonNullable<Locations["returnReceipts"]>[number]) {
  const {route, targetId, revision, digest} = item;
  const attempt = targetId?.startsWith("alfred-") && targetId.slice("alfred-".length);
  const legacy = revision === undefined && digest === undefined;
  if (!attempt || (!legacy && (typeof digest !== "string" || !digest || !Number.isSafeInteger(revision) || revision <= 0))) return;
  const source = resolve(live(), route, "source", true).backend;
  if (resolve(live(), route, "destination", true).backend !== backend) return;
  // The destination lists the visit, but only the source knows whether
  // it can serve a receipt independently of ordinary route inspection.
  if (legacy || !source.supports?.("alfred_return_receipt_v1")) {
    const saved = await inspectMove(live, route);
    const approval = saved.destination.approval;
    if (saved.sourceBackend !== source || saved.destinationBackend !== backend || !sameAttempt(saved, targetId) ||
        approval.phase !== "released" || !saved.destination.proof ||
        (!legacy && (approval.revision !== revision || approval.digest !== digest))) return;
    if (saved.source.approval.phase === "frozen") throw new Error("Waiting for the return.");
    return acknowledgeReturn(live, saved);
  }
  const restored = await submit<NonNullable<Report["proof"]>>(source, "source", route,
    {step: "returnReceipt", route, targetId});
  if (resolve(live(), route, "source", true).backend !== source ||
      resolve(live(), route, "destination", true).backend !== backend) throw new Error("Connection changed.");
  if (!restored?.body || !restored.signature || restored.count !== 0 || restored.part != null)
    throw new Error("Missing return receipt.");
  await submit(backend, "destination", route, {step: "acknowledgeReturn", restored,
    approval: {route, phase: "released", attempt, revision, digest}});
}

// A wake carries no approval or dialog state. Re-read the locked machine's
// checkpoint and the writer's receipt even if the original dialog has closed.
const receiptWakes = new Set<(machine: Backend) => void>();

function watchMachineReceipts(connections: Connections, connected: HostEntry[], entry?: HostEntry) {
  const backend = connections.backend(entry?.id ?? "local");
  let stopped = false, running = false, requested = false;
  let delay = 1000;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const live = () => {
    if (stopped) throw new Error("Connection changed.");
    return connections;
  };
  const schedule = () => {
    if (stopped || running || timer !== undefined) return;
    timer = setTimeout(run, delay);
    delay = Math.min(60_000, delay * 2);
  };
  const wake = (machine: Backend) => {
    if (machine !== backend || stopped) return;
    // Give the foreground acknowledgement first chance. Also cover a
    // move or return whose response never comes back to the dialog.
    requested = true;
    clearTimeout(timer);
    timer = undefined;
    delay = 1000;
    schedule();
  };
  async function run() {
    if (stopped) return;
    timer = undefined;
    running = true;
    requested = false;
    try {
      const owner = await moveLocations(live, entry);
      for (const item of owner.returnReceipts ?? []) {
        const {route} = item;
        if (route.destinationHostId !== owner.hostId || route.destinationEndpointId !== owner.endpointId ||
            pairedSide(route, "destination") !== !!entry || (entry && owner.clientEndpointId !== route.clientEndpointId)) continue;
        if (pairedSide(route, "source") && !connected.some(h => h.daemonHostId === route.sourceHostId
            && h.hostEndpointId === route.sourceEndpointId)) continue;
        try { await recoverReturn(live, backend, item); }
        catch { requested = true; } // Still restoring or a receipt was lost.
      }
      for (const item of owner.pending) {
        const route = item.route;
        if (!item.needsReceipt || item.canCancel || route.sourceHostId !== owner.hostId ||
            route.sourceEndpointId !== owner.endpointId || pairedSide(route, "source") !== !!entry ||
            (entry && owner.clientEndpointId !== route.clientEndpointId)) continue;
        if (pairedSide(route, "destination") && !connected.some(h => h.daemonHostId === route.destinationHostId
            && h.hostEndpointId === route.destinationEndpointId)) continue;
        try { await recoverActivation(live, route, item.targetId); }
        catch { requested = true; } // Still staged or a receipt was lost.
      }
    } catch {
      requested = true; // Transient failure reading the source.
    } finally {
      running = false;
      if (requested) schedule();
    }
  }
  receiptWakes.add(wake);
  void run();
  return () => {
    stopped = true;
    clearTimeout(timer);
    receiptWakes.delete(wake);
  };
}

export function watchActivationReceipts(connections: Connections, connection: (id: string) => HostConnectionStore) {
  const peers = connections.hosts.filter(h => h.remote && h.transport === "paired" && h.tier === "full");
  if (!peers.length) return;
  const online = (id: string) => {
    try {
      const status = connection(id).get().status;
      return status.kind === "connected" ? status.hostId : undefined;
    } catch { return undefined; }
  };
  const cleanups: (() => void)[] = [];
  const reset = () => cleanups.splice(0).forEach(stop => stop());
  const scan = () => {
    reset();
    if (!online("local") || !connections.backend("local").supports?.(LOCATIONS)) return;
    const connected = peers.filter(h => h.daemonHostId && online(h.id) === h.daemonHostId && !destinationProblem(connections, h));
    if (!connected.length) return;

    // One retry loop per machine. A slow or outdated machine must not block
    // another machine's receipts. A connection change retires all old work.
    for (const entry of [undefined, ...connected]) {
      cleanups.push(watchMachineReceipts(connections, connected, entry));
    }
  };
  const stops = ["local", ...peers.map(h => h.id)].flatMap(id => {
    try {
      let last = online(id);
      return [connection(id).subscribe(() => {
        const now = online(id);
        if (last === now) return;
        last = now;
        scan();
      })];
    } catch { return []; }
  });
  scan();
  return () => { reset(); stops.forEach(stop => stop()); };
}

export async function cancelOffer(live: () => Connections, route: Route, targetId: string) {
  const source = () => resolve(live(), route, "source", true).backend;
  const original = source();
  if (!targetId || await cancellableOffer(live, route) !== targetId || source() !== original)
    throw new Error("The original changed. Check the move again.");
  const {approval} = await submit(original, "source", route, { step: "cancelOffer", route, targetId });
  if (approval.phase !== "discarded" || !sameRoute(approval.route, route) || source() !== original)
    throw new Error("Check the source computer to confirm the move stopped.");
}

export async function inspectMove(live: () => Connections, selected?: Route): Promise<Move> {
  const from = selected ? resolve(live(), selected, "source", true) : { backend: live().backend("local"), name: "This computer" };
  const id = owner(from.backend, !!selected);
  const request: Request = selected ? { step: "inspectRoute", route: selected } : { step: "inspect" };
  if (selected) resolve(live(), selected, "destination", true);
  const source = selected ? await submit(from.backend, "source", selected, request)
    : await from.backend.call<Report>("personal_transfer", { request });
  const route = source.approval.route;
  if (selected && !sameRoute(selected, route)) throw new Error("The selected route changed.");
  if (source.role !== "source" || route.sourceHostId !== id || (!selected && route.controller != null))
    throw new Error("Check the original machine's identity.");
  const to = resolve(live(), route, "destination", !!selected);
  const pair = { source, sourceBackend: from.backend, destinationBackend: to.backend, selected };
  check(live(), pair);
  const other = await call(pair, "destination", request);
  check(live(), pair);
  if (other.role !== "destination" || !sameRoute(route, other.approval.route)) {
    throw new Error("The two machines disagree about which assistant to move. Review both settings.");
  }
  return { ...pair, destination: other, sourceName: from.name, destinationName: to.name };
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

function call(move: Pick<Move, "sourceBackend" | "destinationBackend" | "source">, side: Side, request: Request) {
  return submit(side === "source" ? move.sourceBackend : move.destinationBackend, side, move.source.approval.route, request);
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

// Even if the reply was lost, the destination may have committed and the
// watcher may already have folded the source. Check both saved checkpoints.
// Only the frozen digest is stable once the new agent starts taking work.
async function verifyActivation(live: () => Connections, move: Move): Promise<Move> {
  check(live(), move);
  const saved = await inspectMove(live, move.selected);
  const { attempt, digest, route } = move.source.approval;
  const targetId = move.source.targetId;
  if (!attempt || targetId !== "alfred-" + attempt ||
      saved.sourceBackend !== move.sourceBackend || saved.destinationBackend !== move.destinationBackend ||
      !sameRoute(route, saved.source.approval.route) ||
      saved.source.approval.phase !== "frozen" || saved.source.approval.digest !== digest ||
      saved.destination.approval.phase !== "active" ||
      [saved.source, saved.destination].some(report => report.approval.attempt !== attempt || report.targetId !== targetId)) {
    throw new Error("Could not verify this move on both machines.");
  }
  return saved;
}

// Only the released copy is immutable. Cleanup increments its revision once
// and removes its proof. The restored owner may already have received work.
function sameRelease(before: Move, saved: Move) {
  const release = before.destination.approval, current = saved.destination.approval;
  return saved.sourceBackend === before.sourceBackend && saved.destinationBackend === before.destinationBackend &&
    sameRoute(release.route, current.route) && release.phase === "released" && current.phase === "released" &&
    sameAttempt(saved, before.destination.targetId) && current.digest === release.digest &&
    (current.revision === release.revision || (!!before.selected && release.revision > 0 &&
      current.revision === release.revision + 1 && !saved.destination.proof));
}

export async function checkSavedReturn(live: () => Connections, before: Move) {
  check(live(), before);
  const saved = await inspectMove(live, before.selected);
  if (!sameRelease(before, saved)) throw new Error("The return changed. Review both machines again.");
  if (saved.source.approval.phase === "frozen" && saved.destination.proof) return saved;
  if (saved.source.approval.phase !== "restored" ||
      (saved.selected && saved.destination.approval.revision > 0 && !restoredReceipt(saved))) {
    throw new Error("Could not verify the restored agent.");
  }
  await acknowledgeReturn(live, saved).catch(() => {}); // Cleanup can retry independently.
  check(live(), saved);
  return saved;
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
  if (step === "offer") {
    try {
      await acknowledgeReturn(live, move);
    } catch (error) {
      // The watcher may have delivered this exact receipt first.
      const saved = await inspectMove(live, move.selected);
      if (!sameRelease(move, saved) || !restoredReceipt(saved) || saved.destination.proof ||
          saved.destination.approval.revision !== target.approval.revision + 1) throw error;
    }
    check(live(), move);
  }
  let offered: Report | undefined;
  switch (step) {
    case "offer": offered = await call(move, "source", { step, approval: source.approval, ready: target.ready!, files, confirmCopy: true }); break;
    case "stage": await call(move, "destination", { step, approval: target.approval, offer: source.proof! }); break;
    case "discard": await call(move, "source", { step, approval: source.approval }); break;
    case "freeze": await call(move, "source", { step, approval: source.approval, staged: target.proof!, confirmReadOnly: true }); break;
    case "activate": {
      const retry = async () => {
        if (move.selected && source.targetId)
          await recoverActivation(live, move.selected, source.targetId).catch(() => {});
      };
      if (move.selected) receiptWakes.forEach(wake => wake(move.sourceBackend));
      let active: Report;
      try {
        active = await call(move, "destination", { step, approval: target.approval, frozen: source.proof!, confirmProvider: true, confirmNewAccess: true });
      } catch (error) {
        // Preserve the original refusal if the move did not commit.
        return verifyActivation(live, move).catch(() => { throw error; });
      }
      if (move.selected && active.approval.phase === "active" && active.proof
          && active.approval.attempt === source.approval.attempt && active.targetId === source.targetId
          && sameRoute(source.approval.route, active.approval.route)) {
        check(live(), move);
        await call(move, "source", { step: "acknowledgeActivation", approval: source.approval, active: active.proof }).catch(retry);
      }
      return verifyActivation(live, move);
    }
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
    case "restore": {
      if (move.selected && target.approval.revision > 0) receiptWakes.forEach(wake => wake(move.destinationBackend));
      let failure: unknown;
      try {
        await call(move, "source", { step, approval: source.approval, released: target.proof!, confirmRestore: true });
      } catch (error) { failure = error; }
      const saved = await checkSavedReturn(live, move).catch(error => { throw failure ?? error; });
      if (saved.source.approval.phase !== "restored") throw failure ?? new Error("The original is still read-only.");
      return saved;
    }
  }
  check(live(), move);
  const next = await inspectMove(live, move.selected);
  const attempt = offered?.approval.attempt ?? source.approval.attempt;
  if (move.selected && (!attempt || next.source.approval.attempt !== attempt ||
      next.sourceBackend !== move.sourceBackend || next.destinationBackend !== move.destinationBackend)) {
    throw new Error("Another move changed this agent. Review both machines again.");
  }
  return next;
}

/** One explicit review authorizes this specific sequence. A disconnect or
 * stale checkpoint ends the sequence. Reopening never resumes writes. */
export async function performMove(live: () => Connections, move: Move, step: Step,
  files: AlfredTransferAsset[], progress: (step: Step, checkpoint: Move) => void) {
  const forward: Step[] = ["offer", "stage", "freeze", "activate"];
  const plan: Step[] = !move.selected ? [step]
    : forward.includes(step) ? forward.slice(forward.indexOf(step))
    : step === "release" && move.destination.approval.phase === "active" ? ["release", "restore"]
    : [step];
  for (const action of plan) {
    progress(action, move);
    move = await advanceMove(live, move, action, files);
  }
  return move;
}
