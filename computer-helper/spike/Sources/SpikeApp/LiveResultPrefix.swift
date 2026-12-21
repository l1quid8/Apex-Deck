#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// A positional request requires stronger evidence than a named link.
/// The first N native branches must correspond one-for-one to N rows.
/// Preserve the bounded subtrees, including children of wrappers that
/// never appeared in the visible projection, until the actual press.
struct LiveResultPrefix<H: Equatable>: Equatable {
  struct Member: Equatable {
    let handle: H
    let role: String
    let subrole: String
    let identifier: String
    let children: [H]

    // Pin the identifier for change detection only. Neither a web
    // author's choice of identifier nor the accessible name can prove
    // the media type. Generic browser groups remain unclassified.
    var video: Bool? {
      if subrole == "AXAudio" || role == "AXAudio" { return nil }
      return subrole == "AXVideo" || role == "AXVideo"
    }
  }

  let members: [Member]
  let headings: [H]

  init?(list: LiveResultList<H>, links: [H], position: UInt64, read: (H) -> Member?) {
    guard (1...5).contains(position), list.branches.count == links.count, links.count >= position,
      list.children.prefix(Int(position)).elementsEqual(list.branches.prefix(Int(position))) else { return nil }
    var all = [Member]()
    var anchors = [H]()
    for index in 0..<Int(position) {
      let target = links[index]
      var heading: Member?
      var link: Member?
      var embedded = false
      func visit(_ node: H, depth: Int, underHeading: Bool, inside: Bool) -> Bool {
        guard depth <= Policy.maxAncestry, all.count < LiveObservationBuilder.maxElements,
          !all.contains(where:{ $0.handle == node }), let member = read(node), member.handle == node,
          member.children.count <= LiveObservationBuilder.maxElements else { return false }
        all.append(member)
        if member.role == "AXHeading" {
          guard heading == nil else { return false }
          heading = member
        }
        if member.handle == target {
          guard member.role == "AXLink", underHeading else { return false }
          link = member
        } else if member.role == "AXLink" && (underHeading || member.video != false) {
          return false
        }
        if member.video == nil { return false }
        if member.video == true && member.role != "AXHeading" && member.handle != target {
          guard inside, !embedded else { return false }
          embedded = true
        }
        for child in member.children where !visit(child,depth:depth+1,underHeading:underHeading || member.role == "AXHeading",
          inside:inside || member.handle == target) {
          return false
        }
        return true
      }
      guard visit(list.branches[index],depth:0,underHeading:false,inside:false),
        let heading, let headingVideo = heading.video, let linkVideo = link?.video, headingVideo || linkVideo || embedded
      else { return nil }
      anchors.append(heading.handle)
    }
    members = all
    headings = anchors
  }

  func holds(read: (H) -> Member?) -> Bool {
    members.reversed().allSatisfy { member in read(member.handle) == member }
  }
}

extension LiveResultPrefix where H == AXUIElement {
  static func read(_ node: H, owner: pid_t) -> Member? {
    guard pid(node) == owner, let deadline = Thread.current.threadDictionary["axDeadline"] as? Double else { return nil }
    let remaining = deadline - ProcessInfo.processInfo.systemUptime
    guard remaining > 0.001,
      AXUIElementSetMessagingTimeout(node,Float(min(0.08,remaining))) == .success
    else { return nil }
    let names = [kAXRoleAttribute,kAXSubroleAttribute,"AXDOMIdentifier",kAXChildrenAttribute]
    var values: CFArray?
    guard AXUIElementCopyMultipleAttributeValues(node,names as CFArray,[],&values) == .success,
      ProcessInfo.processInfo.systemUptime < deadline,
      let array = values as? [AnyObject], array.count == names.count else { return nil }
    func absent(_ i: Int) -> Bool {
      guard CFGetTypeID(array[i]) == AXValueGetTypeID() else { return false }
      let value = array[i] as! AXValue
      var error = AXError.failure
      return AXValueGetType(value) == .axError && AXValueGetValue(value,.axError,&error)
        && (error == .attributeUnsupported || error == .noValue)
    }
    func text(_ i: Int) -> String? { (array[i] as? String) ?? (absent(i) ? "" : nil) }
    guard let role = text(0), !role.isEmpty, let subrole = text(1), !Policy.protectedRole(role,subrole),
      let identifier = text(2), identifier.utf16.count <= 512,
      let children = (array[3] as? [AXUIElement]) ?? (absent(3) ? [] : nil),
      children.count <= LiveObservationBuilder.maxElements else { return nil }
    return Member(handle:node,role:role,subrole:subrole,identifier:identifier,children:children)
  }
}
#endif
