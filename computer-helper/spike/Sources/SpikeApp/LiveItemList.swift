#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import ApplicationServices
import SpikeCore

/// Preserve the actual native reply. An error can arrive after the effect.
final class LiveItemAttempt {
  private(set) var sent = false

  func invoke(check: () throws -> Void, _ submit: () -> AXError) throws -> AXError {
    guard !sent else { throw Refusal("action_replayed") }
    try check()
    sent = true
    let reply = submit()
    try check()
    return reply
  }
}

/// Complete, unscrolled list and the native handles used to address it.
/// A visible name alone cannot authorize either operation.
struct LiveItemList<H: Equatable>: Equatable {
  struct Row: Equatable {
    let row, cell, label: H
    let name: [UInt16]
    let location: LiveItemLocation
    let box, field: CGRect
  }
  let window, outline: H
  let frame: CGRect
  let parent: LiveItemLocation
  let rows: [Row]
  let selected: Int?

  init?(window: H, outline: H, frame: CGRect, parent: LiveItemLocation, path: [String],
    rows: [Row], all: [H], visible: [H], selected: [H]) {
    guard !frame.isEmpty, !frame.isInfinite, rows.count <= 32, all == visible, rows.map(\.row) == all,
      selected.count <= 1, selected.allSatisfy(all.contains) else { return nil }
    for (i,item) in rows.enumerated() {
      guard item.location.child(of:parent), item.name == item.location.parts.last,
        item.row != item.cell, item.row != item.label, item.cell != item.label,
        !item.box.isEmpty, !item.field.isEmpty, frame.contains(item.box), item.box.contains(item.field),
        rows.prefix(i).allSatisfy({ prior in
          prior.row != item.row && prior.label != item.label && prior.cell != item.cell
          && prior.location.chain.last != item.location.chain.last && prior.box.maxY <= item.box.minY
          && String(decoding:prior.name,as:UTF16.self).caseInsensitiveCompare(
               String(decoding:item.name,as:UTF16.self)) != .orderedSame
        }) else { return nil }
    }
    let index = selected.first.flatMap { all.firstIndex(of:$0) }
    guard parent.shows(path,selected:index.map { rows[$0].name }) else { return nil }
    self.window = window
    self.outline = outline
    self.frame = frame
    self.parent = parent
    self.rows = rows
    self.selected = index
  }

  func target(_ request: LiveItemRequest) -> Int? {
    guard selected == nil, let i = rows.firstIndex(where:{ $0.name == request.name }),
      request.action != .openFolder || rows[i].location.directory,
      request.action != .openDocument || !rows[i].location.directory else { return nil }
    return i
  }

  func matches(_ later: Self, for request: LiveItemRequest) -> Bool {
    guard let i = target(request), later.window == window, later.frame == frame else { return false }
    switch request.action {
    case .select:
      return later.parent == parent && later.outline == outline && later.rows == rows && later.selected == i
    case .openFolder:
      return later.parent == rows[i].location && later.selected == nil
    case .openDocument: return false
    }
  }

  enum Effect: Equatable {
    case single(LiveItemList)
    case pair(source: LiveItemList, destination: LiveItemList, id: CGWindowID)
    case conflict
  }

  private func chosen(_ later: Self, _ index: Int) -> Bool {
    later.window == window && later.frame == frame && later.parent == parent
      && later.outline == outline && later.rows == rows && later.selected == index
  }

  /// No second write. An interrupted read or a different result cannot
  /// turn a successful API return into proof of the requested effect.
  func confirmEffect(_ request: LiveItemRequest, sourceID: CGWindowID, reply: AXError,
    check: () throws -> Void, read: () -> Effect?,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.045) }) rethrows -> Bool {
    // An advertised AXOpen can return attributeUnsupported even after
    // selecting the directory and opening a second window. Accept only
    // that independent two-window proof, never that status by itself.
    guard request.action != .openDocument, sourceID != 0, let index = target(request),
      reply == .success || (request.action == .openFolder && reply == .attributeUnsupported)
    else { return false }
    let end = now() + 1.6
    var confirmed: Effect?
    for _ in 0..<18 {
      try check()
      guard now() < end else { return false }
      let next = read()
      try check()
      guard now() < end else { return false }
      let matched: Bool
      switch next {
      case nil: matched = false
      case .conflict: return false
      case .single(let current):
        matched = reply == .success && matches(current,for:request)
        if !matched && current != self && !(request.action == .openFolder && chosen(current,index)) {
          return false
        }
      case .pair(let source,let destination,let id):
        guard request.action == .openFolder, id != 0, id != sourceID, chosen(source,index),
          destination.window != window, destination.outline != outline,
          destination.parent == rows[index].location, destination.selected == nil else { return false }
        matched = true
      }
      if let confirmed { return matched && next == confirmed }
      if matched { confirmed = next }
      wait()
    }
    return false
  }
}
#endif
