#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// In a short viewport a second heading may be clipped at the bottom.
/// It can corroborate the source of an edit to the visible search form.
/// It is never projected as a result, a link target or a media candidate.
struct LiveQueryPeer<H: Equatable>: Equatable {
  struct Part: Equatable {
    let handle, parent: H
    let role: String
    let frame: CGRect
    let children: [H]
    let title: [UInt16]
    let address: String?
  }
  let link, container: H
  let branches: [H]
  private let parts: [Part]

  init?(row: LiveSearchResults<H>.Row, area: H, page: LiveWebProof.Page,
    bounds: CGRect, read: (H) -> Part?) {
    var seen = [Part]()
    func take(_ h: H) -> Part? {
      guard h != area, seen.count < 64, !seen.contains(where:{ $0.handle == h }),
        let p = read(h), p.handle == h, p.parent != h, !p.frame.isInfinite,
        p.frame.width > 0, p.children.count < LiveObservationBuilder.maxElements else { return nil }
      seen.append(p)
      return p
    }
    guard let visible = take(row.control.handle), visible.role == "AXLink",
      visible.frame == row.control.frame, visible.title == row.control.exact.label,
      visible.address?.utf8.elementsEqual(row.address) == true, !visible.title.isEmpty,
      let heading = take(visible.parent), heading.role == "AXHeading", heading.children == [visible.handle],
      heading.frame == visible.frame, heading.title == visible.title else { return nil }

    // Mirror the exact child indices from the first branch. A link or
    // label guessed from elsewhere in the same document cannot qualify.
    var path = [Int]()
    var current = heading
    for _ in 0..<Policy.maxAncestry {
      guard let parent = take(current.parent), ["AXGroup","AXList"].contains(parent.role),
        parent.frame.contains(visible.frame), let at = parent.children.firstIndex(of:current.handle),
        parent.children.lastIndex(of:current.handle) == at else { return nil }
      if current.role == "AXGroup" && !path.isEmpty {
        for h in parent.children.dropFirst(at+1) {
          guard let sibling = take(h), sibling.parent == parent.handle else { return nil }
          if sibling.role == "AXEmptyGroup" && sibling.children.isEmpty && sibling.frame.height == 0 { continue }
          // The first following non-empty branch is the only possible peer.
          guard sibling.role == "AXGroup", sibling.frame.minX == current.frame.minX,
            sibling.frame.width == current.frame.width, sibling.frame.minY == bounds.maxY,
            sibling.frame.height == 0 else { break }
          var match = sibling
          for offset in path.reversed() {
            guard match.role == "AXGroup", match.children.indices.contains(offset),
              let child = take(match.children[offset]), child.parent == match.handle,
              match.children.lastIndex(of:child.handle) == offset, match.children.firstIndex(of:child.handle) == offset
            else { return nil }
            match = child
          }
          guard match.role == "AXHeading", match.children.count == 1, let other = take(match.children[0]),
            other.parent == match.handle, other.role == "AXLink", other.frame == match.frame,
            other.frame.minY == bounds.maxY, other.frame.height == 0, other.frame.minX == visible.frame.minX,
            !other.title.isEmpty, other.title == match.title, other.title != visible.title,
            let address = other.address, let url = URL(string:address),
            url.absoluteString.utf8.elementsEqual(address.utf8),
            let target = LiveWebProof(origin:page,link:url,title:nil)?.target,
            !target.address.utf8.elementsEqual(row.address) else { return nil }
          link = other.handle
          container = parent.handle
          branches = [current.handle,sibling.handle]
          parts = seen
          return
        }
      }
      // Only group steps can be mirrored. A list may own both branches,
      // but crossing a nested list would compare unrelated structures.
      guard parent.role == "AXGroup" else { return nil }
      path.append(at)
      current = parent
    }
    return nil
  }

  func holds(read: (H) -> Part?) -> Bool {
    parts.allSatisfy { read($0.handle) == $0 }
  }
}

extension LiveQueryPeer where H == AXUIElement {
  /// The projector's deadline may already have gone out of scope by
  /// the time we inspect a peer. Bound the whole proof as one operation,
  /// respecting any tighter caller deadline, including during dispatch.
  static func bounded<T>(_ body: () -> T?) -> T? {
    Accessibility().withDeadline(0.1) {
      guard let limit = Thread.current.threadDictionary["axDeadline"] as? Double,
        ProcessInfo.processInfo.systemUptime < limit, let value = body(),
        ProcessInfo.processInfo.systemUptime < limit else { return nil }
      return value
    }
  }

  static func capture(row: LiveSearchResults<H>.Row, area: H, page: LiveWebProof.Page,
    bounds: CGRect, owner: pid_t) -> Self? {
    bounded {
      Self(row:row,area:area,page:page,bounds:bounds,read:{ read($0,owner:owner) })
    }
  }

  func current(owner: pid_t, inventory: LiveResultList<H>) -> Bool {
    Self.bounded {
      holds(read:{ Self.read($0,owner:owner) }) && inventory.current()
    } == true
  }

  private static func read(_ h: H, owner: pid_t) -> Part? {
    guard owner > 0, pid(h) == owner, let limit = Thread.current.threadDictionary["axDeadline"] as? Double
    else { return nil }
    let remaining = limit - ProcessInfo.processInfo.systemUptime
    var raw: CFArray?
    let keys = [kAXRoleAttribute,kAXSubroleAttribute,kAXParentAttribute,kAXChildrenAttribute,
      kAXPositionAttribute,kAXSizeAttribute,kAXTitleAttribute,kAXURLAttribute]
    guard remaining > 0.001, AXUIElementSetMessagingTimeout(h,Float(min(0.08,remaining))) == .success,
      AXUIElementCopyMultipleAttributeValues(h,keys as CFArray,[],&raw) == .success,
      let data = raw as? [AnyObject], data.count == keys.count,
      let role = data[0] as? String, !role.isEmpty, CFGetTypeID(data[2]) == AXUIElementGetTypeID(),
      CFGetTypeID(data[4]) == AXValueGetTypeID(), CFGetTypeID(data[5]) == AXValueGetTypeID(),
      let children = data[3] as? [H], children.count < LiveObservationBuilder.maxElements else { return nil }
    let parent = data[2] as! AXUIElement
    var position = CGPoint.zero, size = CGSize.zero
    guard pid(parent) == owner, AXValueGetValue(data[4] as! AXValue,.cgPoint,&position),
      AXValueGetValue(data[5] as! AXValue,.cgSize,&size), position.x.isFinite, position.y.isFinite,
      size.width.isFinite, size.height.isFinite, size.width >= 0, size.height >= 0 else { return nil }
    let subrole: String
    if let name = data[1] as? String { subrole = name }
    else {
      var error = AXError.failure
      guard CFGetTypeID(data[1]) == AXValueGetTypeID(),
        AXValueGetValue(data[1] as! AXValue,.axError,&error),
        error == .attributeUnsupported || error == .noValue else { return nil }
      subrole = ""
    }
    guard !Policy.protectedRole(role,subrole) else { return nil }
    let title: [UInt16]
    if role == "AXHeading" || role == "AXLink" {
      guard subrole.isEmpty, let text = data[6] as? String, !text.isEmpty, text.utf16.count <= 512,
        LiveText.clean(text).utf16.elementsEqual(text.utf16) else { return nil }
      title = Array(text.utf16)
    } else { title = [] }
    let address: String?
    if role == "AXLink" {
      guard CFGetTypeID(data[7]) == CFURLGetTypeID(), let url = data[7] as? URL,
        url.baseURL == nil, url.absoluteString.utf8.count <= 8192 else { return nil }
      address = url.absoluteString
    } else { address = nil }
    guard ProcessInfo.processInfo.systemUptime < limit else { return nil }
    let kind = role == "AXGroup" && subrole == "AXEmptyGroup" ? "AXEmptyGroup" : (subrole.isEmpty ? role : "other")
    return Part(handle:h,parent:parent,role:kind,frame:CGRect(origin:position,size:size),
      children:children,title:title,address:address)
  }
}
#endif
