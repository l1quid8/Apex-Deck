#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import ImageIO
import SpikeCore
import UniformTypeIdentifiers

/// Reads the bound window's AX tree (read-only, bounded) and builds the §3.2 projection.
/// The only SpikeApp piece of h4; every decision lives in SpikeCore and is tested there.
final class LiveProjector {
  /// One depth for every look, with a picture or without: a step is checked on a look without one.
  static let maxDepth = Policy.maxAncestry, maxNodes = 40_000, maxJPEGBytes = 1_500_000
  static let longEdge = 1280.0
  /// Which of a list's own children is drawn at a point. Tests answer for it.
  var drawn: (_ list: AXUIElement, _ point: CGPoint) -> AXUIElement? = LiveProjector.child

  static func deadline(now: Double, budget: Double, outer: Double?) -> Double {
    min(now + budget,outer ?? .infinity)
  }

  /// Convert a direct `kAXSubroleAttribute` AX read into an optional string.
  /// Only `.attributeUnsupported` / `.noValue` mean "no subrole"; failures and
  /// non-string `.success` values return `nil` so callers treat them as protected.
  static func decodeSubrole(status: AXError, value: CFTypeRef?) -> String? {
    switch status {
    case .success: return value as? String
    case .attributeUnsupported, .noValue: return ""
    default: return nil
    }
  }

  static func readSubrole(_ e: AXUIElement) -> String? {
    if let deadline = Thread.current.threadDictionary["axDeadline"] as? Double,
      ProcessInfo.processInfo.systemUptime >= deadline
    {
      return nil
    }
    AXUIElementSetMessagingTimeout(e, 0.1)
    var out: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(e, kAXSubroleAttribute as CFString, &out)
    return decodeSubrole(status: status, value: out)
  }

  // Values and placeholders must never enter a speculative batch. Read only after proving the role and subrole.
  static func displayValue(role: String, subrole: String?, read: () -> String?) -> String? {
    guard let subrole, !Policy.protectedRole(role, subrole) else { return nil }
    return read()
  }

  /// Some web inputs expose their only name in AXPlaceholderValue.
  /// Use the same precedence for observation and every later proof.
  static func label(role: String, subrole: String?, title: String?, description: String?,
    placeholder: () -> String?) -> String {
    if let title, !title.isEmpty { return title }
    if let description, !description.isEmpty { return description }
    guard let subrole, ActionCheck.textRoles.contains(role), !Policy.protectedRole(role, subrole),
      subrole != "AXSecureTextField" else { return "" }
    return placeholder() ?? ""
  }

  enum ImageSkipReason: String, Equatable {
    case protectedRole = "protected_role"
    case timeout = "timeout"
    case nodeLimit = "node_limit"
    case depthLimit = "depth_limit"
    case incompleteAX = "incomplete_ax"
    case missingWebArea = "missing_web_area"
    case childSurface = "child_surface"
    case screenRecordingOff = "screen_recording_off"
    case captureNotStarted = "capture_not_started"
    case minimized = "minimized"
    case captureFailed = "capture_failed"
    case coherenceFailed = "coherence_failed"
    case windowChanged = "window_changed"
    case jpegEncodeFailed = "jpeg_encode_failed"
    case osUnsupported = "os_unsupported"
  }

  enum PixelCheck: Equatable {
    case safe
    case textOnly(ImageSkipReason)
    case withheld(LiveWithheld)
  }

  struct Read {
    var nodes: [LiveNode<AXUIElement>]
    let ax: LiveAXRead<AXUIElement>
    var imageSafe = false
    var imageSkipReason: ImageSkipReason? = nil
    var timedOut = false
    var editTree: LiveEditScene<AXUIElement>.Tree?

    func canTryStreamOCR(wantImage: Bool, skipped: ImageSkipReason?) -> Bool {
      imageSafe && !timedOut && nodes.count < LiveObservationBuilder.maxElements
        && (!wantImage || skipped == .captureFailed || skipped == .osUnsupported)
    }

    /// Both a screenshot and words from a frame require two safe reads. A
    /// timed-out recheck can't establish that missing controls disappeared.
    func pixelCheck(sampleWindowFrame: CGRect, after: Read) -> PixelCheck {
      guard imageSafe, !timedOut else { return .textOnly(imageSkipReason ?? .incompleteAX) }
      if after.timedOut {
        if let reason = LiveVerifier.windowChange(before: ax, sampleWindowFrame: sampleWindowFrame, after: after.ax) {
          return .withheld(reason)
        }
        return .textOnly(after.imageSkipReason ?? .timeout)
      }
      if let reason = LiveVerifier.coherence(before: ax, sampleWindowFrame: sampleWindowFrame,
        after: after.ax, same: { CFEqual($0, $1) }) {
        return .withheld(reason)
      }
      guard after.imageSafe else { return .textOnly(after.imageSkipReason ?? .incompleteAX) }
      return .safe
    }
  }

  /// Check the unfiltered tree, including nodes that won't fit the 400-element projection.
  struct ImageScan {
    private(set) var safe = true
    private(set) var reason: ImageSkipReason?
    private(set) var timedOut = false
    private var hasPage = false
    func permitsImage(requireWebArea: Bool) -> Bool { safe && (!requireWebArea || hasPage) }
    func skipReason(requireWebArea: Bool, childSurfaces: Int = 0) -> ImageSkipReason? {
      if let reason { return reason }
      if !safe { return .incompleteAX }
      if requireWebArea && !hasPage { return .missingWebArea }
      if childSurfaces != 0 { return .childSurface }
      return nil
    }
    mutating func visit(_ role: String, _ subrole: String) {
      if role == "AXWebArea" { hasPage = true }
      if Policy.protectedRole(role, subrole) {
        safe = false
        reason = .protectedRole
      }
    }
    mutating func incomplete(_ cause: ImageSkipReason = .incompleteAX) {
      safe = false
      if cause == .timeout { timedOut = true }
      if reason == nil { reason = cause }
    }
  }

  /// One element's attributes, asked for in one message instead of one each. Every attribute keeps its own answer or its
  /// own error, so "there is none" and "it couldn't be read" stay as different as they are one by one. The value is never
  /// part of it: whether it may be read at all depends on the role.
  struct NodeRead {
    static let keys = [kAXRoleAttribute, kAXSubroleAttribute, kAXPositionAttribute, kAXSizeAttribute, kAXTitleAttribute,
      kAXDescriptionAttribute, kAXEnabledAttribute, kAXChildrenAttribute, kAXSelectedAttribute]
    static let coherenceKeys = [kAXRoleAttribute, kAXSubroleAttribute, kAXPositionAttribute, kAXSizeAttribute,
      kAXEnabledAttribute, kAXChildrenAttribute]
    let element: AXUIElement
    private let deadline: Double
    private var answers: [String: (AXError, CFTypeRef?)] = [:]

    init(_ e: AXUIElement, deadline: Double = .infinity, includeMetadata: Bool = true) {
      element = e
      self.deadline = deadline
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining > 0 else { return }
      AXUIElementSetMessagingTimeout(e, Float(min(remaining, 0.1)))
      let keys = includeMetadata ? Self.keys : Self.coherenceKeys
      var raw: CFArray?
      guard AXUIElementCopyMultipleAttributeValues(e, keys as CFArray, [], &raw) == .success,
        let values = raw as? [AnyObject], values.count == keys.count else { return }
      for (key, value) in zip(keys, values) { answers[key] = Self.decode(value) }
    }

    static func decode(_ value: AnyObject) -> (AXError, CFTypeRef?) {
      let v = value as CFTypeRef
      if CFGetTypeID(v) == CFNullGetTypeID() { return (.noValue, nil) }
      if CFGetTypeID(v) == AXValueGetTypeID(), AXValueGetType(v as! AXValue) == .axError {
        var error = AXError.failure
        guard AXValueGetValue(v as! AXValue, .axError, &error), error != .success else { return (.failure, nil) }
        return (error, nil)
      }
      return (.success, v)
    }

    func copy(_ key: String) -> (AXError, CFTypeRef?) {
      if let known = answers[key] { return known }
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining > 0 else { return (.cannotComplete, nil) }
      AXUIElementSetMessagingTimeout(element, Float(min(remaining, 0.1)))
      var result: CFTypeRef?
      let error = AXUIElementCopyAttributeValue(element, key as CFString, &result)
      return (error, error == .success ? result : nil)
    }
    func attr(_ key: String) -> CFTypeRef? { copy(key).1 }
    func string(_ key: String) -> String? { attr(key) as? String }
    var rect: CGRect? {
      guard let p = attr(kAXPositionAttribute), let s = attr(kAXSizeAttribute),
        CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
      var point = CGPoint.zero, size = CGSize.zero
      guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size) else { return nil }
      return CGRect(origin: point, size: size)
    }
  }

  /// Depth-first read of `window`. Elements appear only if on-screen within the window frame.
  /// Coherence checks omit display metadata but still check protection and rank the same element identities.
  func read(window: AXUIElement, windowID: CGWindowID, frame: CGRect, budget: Double = 1.5, checkImage: Bool = false,
    requireWebArea: Bool = false, forEdit: Bool = false, identify: Bool = false, includeMetadata: Bool = true) -> Read {
    var nodes: [LiveNode<AXUIElement>] = []
    var editTree: LiveEditScene<AXUIElement>.Tree = []
    var remainingUnits = 200_000
    var visited = 0
    var scan = ImageScan()
    let key = "axDeadline"
    let dict = Thread.current.threadDictionary
    let previous = dict[key]
    let deadline = Self.deadline(now:ProcessInfo.processInfo.systemUptime,budget:budget,outer:previous as? Double)
    dict[key] = deadline
    defer { if let previous { dict[key] = previous } else { dict.removeObject(forKey: key) } }

    // The app's focused element, so it survives the cap even if it sits deep in the tree.
    var pid: pid_t = 0
    AXUIElementGetPid(window, &pid)
    let focusedElement = pid > 0 ? element(AXUIElementCreateApplication(pid), kAXFocusedUIElementAttribute) : nil

    // Leaf nodes commonly lack these attributes. An AX timeout or failed read
    // must not be mistaken for a leaf or a non-secure subrole.
    func imageAttribute(_ e: NodeRead, _ key: String, emptyIf: Bool = false) -> CFTypeRef? {
      guard ProcessInfo.processInfo.systemUptime < deadline else { scan.incomplete(.timeout); return nil }
      let (error, result) = e.copy(key)
      switch error {
      case .success: return result
      case .attributeUnsupported, .noValue: return nil
      case .failure where !forEdit && !requireWebArea && emptyIf: return nil
      default: scan.incomplete(ProcessInfo.processInfo.systemUptime >= deadline ? .timeout : .incompleteAX); return nil
      }
    }
    // `area`: the nearest scroll area above `e` (`LiveArea`), carried down so a list records the one it sits in.
    func walk(_ e: AXUIElement, depth: Int, zone inherited: LiveZone, area: LiveArea<AXUIElement>, side: Side, page: Bool = false) {
      guard depth <= Self.maxDepth else { scan.incomplete(.depthLimit); return }
      guard visited < Self.maxNodes else { scan.incomplete(.nodeLimit); return }
      guard ProcessInfo.processInfo.systemUptime < deadline else { scan.incomplete(.timeout); return }
      visited += 1
      let seen = NodeRead(e, deadline: deadline, includeMetadata: includeMetadata)
      let role = seen.string(kAXRoleAttribute) ?? ""
      let (status, rawSubrole) = seen.copy(kAXSubroleAttribute)
      let subrole = Self.decodeSubrole(status: status, value: rawSubrole)
      if checkImage {
        // The native no-text exception only affects the picture. Never infer a readable subrole for metadata or input.
        let nativeEmpty = status == .failure && !forEdit && !requireWebArea && !page && Self.holdsNoText(role)
        if role.isEmpty || (subrole == nil && !nativeEmpty) {
          scan.incomplete(ProcessInfo.processInfo.systemUptime >= deadline ? .timeout : .incompleteAX)
        }
        if !role.isEmpty { scan.visit(role, subrole ?? "") }
      }
      if forEdit {
        guard scan.safe, let subrole, !Policy.protectedRole(role, subrole), visited <= LiveObservationBuilder.maxElements,
          let attributes = LiveEditAttributes.read(e,remaining:&remainingUnits,identify:identify)
        else { scan.incomplete(); return }
        editTree.append((e, role, subrole, depth, attributes))
      }
      let zone = Self.zone(role: role, inherited: inherited) { subrole }
      if depth > 0, LiveObservationBuilder.allowedRoles.contains(role) || role == "AXSecureTextField",
        let f = seen.rect, f.intersects(frame) {
        let value = includeMetadata ? Self.displayValue(role: role, subrole: subrole) { Self.valueText(e) } : nil
        let title = includeMetadata ? seen.string(kAXTitleAttribute) : nil
        let description = includeMetadata ? seen.string(kAXDescriptionAttribute) : nil
        let label = includeMetadata ? Self.label(role:role,subrole:subrole,title:title,description:description) {
          string(e,kAXPlaceholderValueAttribute)
        } : ""
        let enabledRead = seen.attr(kAXEnabledAttribute) as? Bool
        var node = LiveNode(role: role, subrole: subrole ?? "", label: label,
                            value: value, enabled: enabledRead ?? true, frame: f, actions: includeMetadata ? actions(e) : [], handle: e,
                            zone: zone, focused: focusedElement.map { CFEqual($0, e) } ?? false)
        node.subroleReadable = subrole != nil
        node.enabledRead = enabledRead
        node.titleRead = title; node.descriptionRead = description
        if includeMetadata, LiveArea<AXUIElement>.recorded.contains(role) { node.area = area }
        node.sidebar = Self.picksPage(role: role, frame: f, side: side)
        node.selected = includeMetadata && Self.picked.contains(role) && seen.attr(kAXSelectedAttribute) as? Bool == true
        nodes.append(node)
      }
      let raw = checkImage ? imageAttribute(seen, kAXChildrenAttribute, emptyIf: !page && Self.foldedAway(role, seen.rect))
        : seen.attr(kAXChildrenAttribute)
      if let raw, !(raw is [AXUIElement]) { scan.incomplete() }
      // Read exactly as every check before a wheel event reads it, so the two compare like for like.
      let inner = includeMetadata
        ? area.below(role: role, handle: e, read: { LiveHelperBackend.liveRead(e).exact })
        : .outside
      var kids = (raw as? [AXUIElement]) ?? []
      // An edit's own proof counts every text box in the window, off screen or not.
      if !forEdit, role == "AXTable" || role == "AXOutline" {
        let top: (Set<AXUIElement>) -> Set<AXUIElement>? = { visible in
          let points = Self.topEdge(seen.rect, scroll: element(e, kAXParentAttribute).flatMap { rect($0) }, window: frame)
          return Self.pinned(at: points, visible: visible) { self.drawn(e, $0) }
        }
        kids = Self.onScreen(kids, rows: seen.attr(kAXRowsAttribute) as? [AXUIElement],
          visible: seen.attr(kAXVisibleRowsAttribute) as? [AXUIElement],
          drawn: checkImage ? top : nil)
      }
      let below = Self.side(role: role, inherited: side, window: frame, frame: { seen.rect }) {
        kids.compactMap { kid in
          guard string(kid, kAXRoleAttribute) == "AXSplitter",
            string(kid, kAXOrientationAttribute) == kAXVerticalOrientationValue as String else { return nil }
          return rect(kid)?.minX
        }
      }
      for (i, kid) in kids.enumerated() {
        if scan.timedOut { break }
        if visited >= Self.maxNodes { scan.incomplete(.nodeLimit); break }
        // Only what comes first in a split view can be its sidebar.
        let first = role != "AXSplitGroup" || i == 0
        walk(kid, depth: depth + 1, zone: zone, area: inner, side: first ? below : .none, page: page || role == "AXWebArea")
      }
    }
    walk(window, depth: 0, zone: .body, area: .outside, side: .none)
    // At most `maxElements`, most useful first (focus, sheets, toolbar, sidebar, enabled controls), in reading order.
    let complete = forEdit && checkImage && editTree.count == visited && nodes.count <= LiveObservationBuilder.maxElements
    nodes = LiveObservationBuilder.prioritize(nodes)

    let projected = nodes
      .map { (handle: $0.handle, role: $0.role == "AXSecureTextField" ? "AXTextField" : $0.role) }
    let ax = LiveAXRead(windowID: windowID, frame: rect(window) ?? frame, elements: Array(projected),
                        childSurfaces: Self.childSurfaces(window))
    if ProcessInfo.processInfo.systemUptime >= deadline { scan.incomplete(.timeout) }
    let skip = checkImage ? scan.skipReason(requireWebArea: requireWebArea, childSurfaces: ax.childSurfaces) : nil
    return Read(nodes: nodes, ax: ax, imageSafe: checkImage && skip == nil, imageSkipReason: skip,
      timedOut: scan.timedOut, editTree: complete ? editTree : nil)
  }

  /// Finder, Font Book and other apps built with SwiftUI answer `.failure` for every attribute a control has no value
  /// for, so for the subrole of one of these it means there is none (2026-12-22: no picture of a Finder window was ever
  /// sent). A text box, an unknown role, a timeout and any other error still stop the picture.
  static func holdsNoText(_ role: String) -> Bool {
    ["AXGroup", "AXToolbar", "AXSplitGroup"].contains(role)
      || LiveObservationBuilder.allowedRoles.contains(role) && !ActionCheck.textRoles.contains(role)
        && !["AXDateField", "AXTimeField"].contains(role)
  }

  /// A list row with no height, which a list keeps for what it isn't showing now: SwiftUI counts something in it and can't
  /// say what (2026-12-22: one in System Settings' sidebar kept every picture of that window back).
  static func foldedAway(_ role: String, _ frame: CGRect?) -> Bool {
    ["AXCell", "AXRow"].contains(role) && frame?.height == 0
  }

  /// What a list holds without the rows it says are off screen, in its own order: several hundred of them use up the look
  /// before the ones on screen and the rest of the window are read. AppKit counts a row as visible if any of its place
  /// shows, so the one thing left out that can show is a section header pinned at the top after its place scrolled off.
  /// For a picture `drawn` looks for one, and it is kept, since a picture shows whatever it holds.
  /// Everything the list holds when its answers don't add up: none visible, a gap between two that are, one it doesn't
  /// have, one inside another row, or nothing found where the list starts.
  static func onScreen<H: Hashable>(_ children: [H], rows: [H]?, visible: [H]?, drawn: ((Set<H>) -> Set<H>?)? = nil) -> [H] {
    guard let rows, let visible, let top = visible.first.flatMap({ rows.firstIndex(of: $0) }),
      rows[top...].starts(with: visible), Set(visible).isSubset(of: children) else { return children }
    var off = Set(rows).subtracting(visible)
    if top > 0, let drawn {
      guard let pinned = drawn(Set(visible)) else { return children }
      off.subtract(pinned)
    }
    return children.filter { !off.contains($0) }
  }

  /// What is drawn over the top of a list, from its edge down to the first row it says is visible. nil: that row never
  /// came, so it can't be told.
  static func pinned<H: Hashable>(at points: [CGPoint], visible: Set<H>, drawn: (CGPoint) -> H?) -> Set<H>? {
    var found = Set<H>()
    for point in points {
      guard let row = drawn(point) else { continue }
      if visible.contains(row) { return found }
      found.insert(row)
    }
    return nil
  }

  /// Points down the first part of what a list shows, close enough together that no header fits between two.
  static func topEdge(_ list: CGRect?, scroll: CGRect?, window: CGRect) -> [CGPoint] {
    guard let list else { return [] }
    var shown = list.intersection(window)
    if let scroll, scroll.intersects(shown) { shown = shown.intersection(scroll) }
    guard !shown.isNull, shown.width > 0, shown.height > 0 else { return [] }
    return stride(from: shown.minY + 3, to: min(shown.maxY, shown.minY + 100), by: 8).map { CGPoint(x: shown.midX, y: $0) }
  }

  private static func child(of list: AXUIElement, at point: CGPoint) -> AXUIElement? {
    var owner: pid_t = 0
    AXUIElementGetPid(list, &owner)
    let app = AXUIElementCreateApplication(owner)
    AXUIElementSetMessagingTimeout(app, 0.1)
    var cursor: AXUIElement?
    guard owner > 0, AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &cursor) == .success else { return nil }
    for _ in 0..<12 {
      guard let here = cursor, !CFEqual(here, list), let above = element(here, kAXParentAttribute) else { return nil }
      if CFEqual(above, list) { return here }
      cursor = above
    }
    return nil
  }

  /// What a list says is selected: its rows, or in a list of icons the icons.
  static let picked: Set<String> = ["AXRow", "AXCell", "AXImage"]

  /// Where a node is with respect to the window's sidebar: nowhere near it, in the pane that may hold it (up to this x),
  /// in the list itself, or in a row of it with this frame.
  enum Side: Equatable { case none, pane(CGFloat), list, row(CGRect) }

  /// A row, its words, or the button it starts with picks a page (System Settings sizes that button to its words). A
  /// button further along the row does something else.
  static func picksPage(role: String, frame: CGRect, side: Side) -> Bool {
    guard case .row(let row) = side else { return side == .list && role == "AXRow" }
    return role != "AXButton" || frame.minX - row.minX <= 28
  }

  /// How apps build one: an outline against the window's left edge, in the first pane of a split view, before a vertical
  /// divider in the left half. Never anything inside a page.
  static func side(role: String, inherited: Side, window: CGRect, frame: () -> CGRect?, dividers: () -> [CGFloat]) -> Side {
    if role == "AXWebArea" { return .none }
    if case .row = inherited { return inherited }
    if inherited == .list { return role == "AXRow" ? frame().map { .row($0) } ?? .none : .list }
    if role == "AXSplitGroup" {
      guard let x = dividers().min(), x > window.minX + 40, x - window.minX <= window.width * 0.45 else { return .none }
      return .pane(x)
    }
    if role == "AXOutline", case .pane(let edge) = inherited, let f = frame(), abs(f.minX - window.minX) <= 12, f.maxX <= edge + 2 { return .list }
    return inherited
  }

  /// Which region of the window `e` starts, so its descendants rank accordingly. A sheet stays a sheet.
  static func zone(role: String, inherited: LiveZone, subrole: () -> String?) -> LiveZone {
    if inherited == .sheet { return .sheet }
    switch role {
    case "AXSheet", "AXDrawer", "AXPopover": return .sheet
    case "AXToolbar": return .toolbar
    case "AXOutline", "AXList", "AXScrollArea", "AXSplitGroup", "AXGroup":
      let sub = subrole() ?? ""
      if sub == "AXSourceList" || sub == "AXSidebar" { return .sidebar }
    default: break
    }
    return inherited
  }

  /// Sheets and other child windows attached to the window (a new one ⇒ `modal_inserted`).
  static func childSurfaces(_ window: AXUIElement) -> Int {
    ((attr(window, kAXChildrenAttribute) as? [AXUIElement]) ?? []).filter {
      let r = string($0, kAXRoleAttribute)
      return r == "AXSheet" || r == "AXDrawer" || r == "AXPopover" || r == "AXWindow"
    }.count
  }

  static func valueText(_ e: AXUIElement) -> String? {
    guard let v = attr(e, kAXValueAttribute) else { return nil }
    if let s = v as? String { return s }
    if let n = v as? NSNumber { return "\(n)" }
    return nil
  }

  /// Builds the observation, installs the table (latest view only) and returns the projection.
  /// `frozen` nil ⇒ AX-only with a virtual image size, `density` pixels to a point.
  func project(view: UInt64, scene: UInt64, app: String, title: String, read: Read, frozen: FrozenSample?,
               wantImage: Bool, withheld: LiveWithheld?, density: CGFloat = 1,
               table: inout ViewTable<AXUIElement>) throws -> LiveObservation {
    let frame = frozen?.windowFrame ?? read.ax.frame
    let geometry: LiveGeometry
    if let frozen {
      // The smaller of the two axes, so the rounded content size can never exceed the image on either one.
      let s = min(Double(frozen.image.width) / Double(frame.width), Double(frozen.image.height) / Double(frame.height))
      geometry = try LiveGeometry(windowFrame: frame, scale: s,
                                  imageSize: IntSize(frozen.image.width, frozen.image.height), generation: view)
    } else {
      geometry = try LiveGeometry.virtual(windowFrame: frame, generation: view, longEdge: Self.longEdge, density: density)
    }
    let image = wantImage && read.imageSafe && withheld == nil ? frozen.flatMap { Self.jpeg($0.image) } : nil
    let (obs, entries) = LiveObservationBuilder.build(view: view, scene: scene, app: app, windowTitle: title,
                                                      geometry: geometry, nodes: read.nodes, image: image, withheld: withheld)
    try table.install(view: view, geometry: geometry, entries: entries)
    return obs
  }

  /// JPEG, long edge ≤ 1280, quality 0.7 (stepping down only if over 1.5 MiB); nil if it can't fit.
  static func jpeg(_ image: CGImage) -> LiveImage? {
    var img = image
    let long = Double(max(image.width, image.height))
    if long > longEdge, let down = resized(image, factor: longEdge / long) { img = down }
    for q in [0.7, 0.5, 0.35] {
      let data = NSMutableData()
      guard let dest = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
      CGImageDestinationAddImage(dest, img, [kCGImageDestinationLossyCompressionQuality: q] as CFDictionary)
      guard CGImageDestinationFinalize(dest) else { return nil }
      if data.length <= maxJPEGBytes { return LiveImage(base64: (data as Data).base64EncodedString()) }
    }
    return nil
  }

  private static func resized(_ image: CGImage, factor: Double) -> CGImage? {
    let w = max(1, Int(Double(image.width) * factor)), h = max(1, Int(Double(image.height) * factor))
    guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                              space: CGColorSpaceCreateDeviceRGB(),
                              bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
    ctx.interpolationQuality = .medium
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
    return ctx.makeImage()
  }
}
#endif
