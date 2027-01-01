// These requests identify a route directly, before or outside a move approval.
export function agentMoveRoute(request) {
  return ['inspectRoute', 'cancelOffer', 'returnReceipt'].includes(request?.step)
    ? request.route : request?.approval?.route;
}

/** Byte pipes are independent for every window and saved host. */
export function createHostLinks({ open, emit }) {
  const windows = new Map();
  let generation = 0;
  function slot(windowId, hostId) { return windows.get(windowId)?.get(hostId); }
  function stop(state) { if (!state) return; state.live = false; state.link?.close(); state.link = null; }
  return {
    async connect(windowId, hostId) {
      let hosts = windows.get(windowId);
      if (!hosts) windows.set(windowId, hosts = new Map());
      const old = hosts.get(hostId); stop(old);
      const state = { gen: ++generation, live: true, link: null };
      hosts.set(hostId, state);
      const publish = (channel, value) => {
        if (state.live && slot(windowId, hostId) === state) emit(windowId, hostId, state.gen, channel, value);
      };
      try {
        const link = await open(hostId, {
          onLine: line => publish('daemon:line', line),
          onClose: reason => { publish('daemon:close', reason); state.live = false; state.link = null; },
        }, windowId);
        if (!state.live || slot(windowId, hostId) !== state) { link.close(); throw new Error('Connection closed or replaced.'); }
        state.link = link;
        return state.gen;
      } catch (error) { stop(state); throw error; }
    },
    send(windowId, hostId, gen, line, gitClick) { const s = slot(windowId, hostId); if (s?.live && s.gen === gen) s.link?.send(line, gitClick); },
    // For either direction, check the paired side(s) in this window. Local
    // receipts also pin the exact connections across the async broker call.
    bindAgentMove(windowId, localId, gen, request, currentHosts, clientId) {
      const local = slot(windowId, localId);
      const changed = () => { throw new Error('The paired computer changed. Reconnect and review the move.'); };
      if (!local?.live || (gen != null && local.gen !== gen) || !local.link) return changed();
      const policy = local.link.localMovePolicy();
      const receipt = request?.step === 'returnReceipt';
      if (!policy.locations) {
        if (receipt || gen == null || (request?.route ?? request?.approval?.route)?.controller != null) return changed();
        return () => {};
      }
      if (request?.step === 'locations') return () => {};
      const cancel = request?.step === 'cancelOffer';
      const route = agentMoveRoute(request);
      if (!route || route.clientEndpointId !== clientId() || route.sourceHostId === route.destinationHostId) return changed();
      // Only local submissions have a generation here. The source alone signs
      // a return receipt, and a paired source checks its own capability on send.
      if (receipt) {
        const localSource = route.controller == null;
        if (localSource !== (gen != null) || (localSource && !policy.returnReceipts)) return changed();
      }
      const check = () => {
        if (local !== slot(windowId, localId) || !local.live || clientId() !== route.clientEndpointId) changed();
        const peer = side => {
          const id = route[side + 'HostId'], endpoint = route[side + 'EndpointId'];
          if (id === policy.hostId) return changed();
          const matches = currentHosts().filter(h => h.daemonHostId === id || h.hostEndpointId === endpoint);
          if (matches.length !== 1) return changed();
          const host = matches[0], state = slot(windowId, host.id);
          if (!state?.live || !state.link?.acceptsMove(route, host, side)) return changed();
          return state;
        };
        const sides = [];
        if (route.controller == null) {
          if (route.sourceHostId !== policy.hostId) return changed();
        } else if (route.controller === 'destination' || route.controller === 'paired') {
          sides.push(peer('source'));
        } else return changed();
        // The exact offer can be retired solely by its writable owner.
        if (route.controller === 'destination') {
          if (route.destinationHostId !== policy.hostId) return changed();
        } else if (!cancel || !request.targetId) sides.push(peer('destination'));
        return sides;
      };
      const pinned = check();
      return () => {
        if (check().some((peer, i) => peer !== pinned[i])) changed();
      };
    },
    sendPairedAlfred(windowId, hostId, gen, frame, current) {
      const s = slot(windowId, hostId);
      if (s?.live && s.gen === gen && current?.id === hostId && s.link?.sendPairedAlfred(frame, current)) return true;
      const failure = frame.cmd !== 'personal_send_checked'
        ? { err: 'Reconnect to the original paired host with full access and check this action again.' }
        : current?.transport === 'paired'
          ? {reason:'alfred_link_changed', err:'Reconnect to the original paired machine to confirm this message.'}
          : {err:'Shared messages need a paired connection. This SSH connection can only read this conversation.'};
      emit(windowId, hostId, gen, 'daemon:line', JSON.stringify({id:frame.id, ...failure}));
      return false;
    },
    close(windowId, hostId, gen) { const s = slot(windowId, hostId); if (s?.gen === gen) s.link?.close(); },
    destroy(windowId) { const hosts = windows.get(windowId); windows.delete(windowId); hosts?.forEach(stop); },
    removeHost(hostId) { windows.forEach(hosts => { const s = hosts.get(hostId); hosts.delete(hostId); stop(s); }); },
  };
}
