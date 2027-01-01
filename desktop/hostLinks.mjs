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
    // A protected local move may only name an independently connected full
    // pairing in this window. Recheck both generations after broker approval.
    bindAgentMove(windowId, localId, gen, request, currentHosts, clientId) {
      const local = slot(windowId, localId);
      const changed = () => { throw new Error('The paired computer changed. Reconnect and review the move.'); };
      if (!local?.live || local.gen !== gen || !local.link) return changed();
      const policy = local.link.localMovePolicy();
      if (!policy.locations || request?.step === 'locations') return () => {};
      const cancel = request?.step === 'cancelOffer';
      const route = (cancel || request?.step === 'inspectRoute') ? request.route : request?.approval?.route;
      if (!route || route.sourceHostId !== policy.hostId || route.clientEndpointId !== clientId()) return changed();
      const checkLocal = () => {
        if (local !== slot(windowId, localId) || !local.live || clientId() !== route.clientEndpointId) changed();
      };
      // The Host also checks the precise stored attempt is still Offered.
      if (cancel && request.targetId) return checkLocal;
      const destination = () => {
        const matches = currentHosts().filter(h => h.daemonHostId === route.destinationHostId || h.hostEndpointId === route.destinationEndpointId);
        if (matches.length !== 1) return changed();
        const host = matches[0], peer = slot(windowId, host.id);
        if (!peer?.live || !peer.link?.acceptsMove(route, host)) return changed();
        return peer;
      };
      const peer = destination();
      return () => {
        checkLocal();
        if (destination() !== peer) changed();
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
