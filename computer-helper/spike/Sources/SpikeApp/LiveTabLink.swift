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
  var point: CGPoint { CGPoint(x:frame.midX,y:frame.midY) }

  init?(_ goal: LiveTabTitle, origin: LiveWebProof.Page, bounds: CGRect, nodes: [LiveNode<H>],
    proof: (H) -> LiveWebProof?, safe: (H) -> Bool) {
    guard goal.opensLink, nodes.count < LiveObservationBuilder.maxElements else { return nil }
    var match: (LiveNode<H>,LiveWebProof)?
    for node in nodes where node.role == "AXLink" {
      let candidate = proof(node.handle)
      let named = node.label.utf16.elementsEqual(goal.units)
      let child = candidate?.title?.utf16.elementsEqual(goal.units) == true
      guard named || child else { continue }
      guard match == nil, let candidate, candidate.stillAtOrigin(origin), candidate.target != nil,
        candidate.query == nil, node.enabled, node.enabledRead == true, node.recognized == nil,
        !Policy.protectedRole(node.role,node.subrole), node.actions.contains(kAXPressAction),
        let frame = node.frame, !frame.isEmpty, !frame.isInfinite, bounds.contains(frame),
        safe(node.handle) else { return nil }
      match = (node,candidate)
    }
    guard let (node,link) = match, let frame = node.frame, let target = link.target else { return nil }
    handle = node.handle
    self.frame = frame
    actions = node.actions
    exact = LiveExact(role:node.role,subrole:node.subrole,label:node.label,value:node.value,
      enabled:node.enabledRead,title:node.titleRead,description:node.descriptionRead)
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
