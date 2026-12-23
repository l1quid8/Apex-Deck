#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// A visible native link, never a model-supplied address. Pin both the raw
/// control and the complete, private same-host destination through approval.
struct LiveTabLink<H: Equatable>: Equatable {
  let handle: H
  let frame: CGRect
  let exact: LiveExact
  let actions: [String]
  let address: [UInt8]
  private let title: [UInt16]?
  let results: LiveSearchResults<H>?
  var point: CGPoint { CGPoint(x:frame.midX,y:frame.midY) }

  init?(_ goal: LiveTabTitle, origin: LiveWebProof.Page, bounds: CGRect, nodes: [LiveNode<H>],
    results: LiveSearchResults<H>? = nil, proof: (H) -> LiveWebProof?, safe: (H) -> Bool) {
    guard goal.opensLink, nodes.count < LiveObservationBuilder.maxElements,
      (goal.source == .results) == (results != nil) else { return nil }
    // Count matching visible names before URL or enabled-state filtering.
    // Overlapping text can veto a choice but never authorize a press.
    let labels = nodes.compactMap { node -> CGRect? in
      guard node.role == "AXStaticText", node.recognized == nil,
        (node.label.isEmpty ? node.value ?? "" : node.label).utf16.elementsEqual(goal.units),
        let frame = node.frame, !frame.isEmpty else { return nil }
      return frame
    }
    var match: (LiveNode<H>,LiveWebProof)?
    for node in nodes where node.role == "AXLink" {
      let candidate = proof(node.handle)
      let named = node.label.utf16.elementsEqual(goal.units)
      let child = candidate?.title?.utf16.elementsEqual(goal.units) == true
      let possible = node.frame.map { box in labels.contains(where:{ box.insetBy(dx:-1,dy:-1).contains($0) }) } ?? false
      guard named || child || possible else { continue }
      guard named || child, match == nil, let candidate, candidate.stillAtOrigin(origin), candidate.target != nil,
        candidate.query == nil, node.enabled, node.enabledRead == true, node.recognized == nil,
        !Policy.protectedRole(node.role,node.subrole), node.actions.contains(kAXPressAction),
        let frame = node.frame, !frame.isEmpty, !frame.isInfinite, bounds.contains(frame),
        safe(node.handle) else { return nil }
      match = (node,candidate)
    }
    guard let (node,link) = match, let frame = node.frame, let target = link.target else { return nil }
    if let results {
      guard results.queryPeer == nil, results.rows.count >= 2,
        results.revision == origin.revision, origin.address.utf8.elementsEqual(results.address),
        bounds == results.bounds, results.rows.contains(where:{
          $0.control.handle == node.handle && $0.control.frame == frame && $0.title == goal.units &&
            target.address.utf8.elementsEqual($0.address)
        }) else { return nil }
    }
    self.results = results
    handle = node.handle
    self.frame = frame
    actions = node.actions
    exact = LiveExact(role:node.role,subrole:node.subrole,label:node.label,value:node.value,
      enabled:node.enabledRead,title:node.titleRead,description:node.descriptionRead,
      subroleReadable:node.subroleReadable)
    address = Array(target.address.utf8)
    title = link.title.map { Array($0.utf16) }
  }
}

enum LiveOpenedTab {
  enum Sample<T> { case pending, loaded(T), conflict }

  /// No event closure. A conflicting first read or a discontinuity after
  /// one good load ends the attempt, even if a later page might match.
  static func confirm<T>(check: () throws -> Void, read: () -> Sample<T>, same: (T,T) -> Bool,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.09) }) rethrows -> Bool {
    let deadline = now() + 3.4
    // A browser can expose the new web area while the native tab strip
    // is still expanding. Let it settle once before comparing geometry.
    // The pause consumes the original budget and cannot repeat a click.
    for _ in 0..<3 {
      try check()
      guard now() < deadline else { return false }
      wait()
    }
    var first: T?
    for _ in 0..<32 {
      try check()
      guard now() < deadline else { return false }
      let sample = read()
      try check()
      guard now() < deadline else { return false }
      switch sample {
      case .conflict: return false
      case .pending: if first != nil { return false }
      case .loaded(let snapshot):
        if let first { return same(first,snapshot) }
        first = snapshot
      }
      wait()
    }
    return false
  }
}
#endif
