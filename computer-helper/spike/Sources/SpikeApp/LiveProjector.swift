#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import ImageIO
import SpikeCore
import UniformTypeIdentifiers

/// Reads the bound window's AX tree (read-only, bounded) and builds the §3.2 projection.
/// The only SpikeApp piece of h4; every decision lives in SpikeCore and is tested there.
final class LiveProjector {
  /// Rich Electron and browser windows routinely exceed 8,000 AX nodes.
  /// Raise the safety-scan cap while still walking every node to preserve protected-field checks.
  static let maxDepth = 24, maxNodes = 40_000, maxJPEGBytes = 1_500_000
  static let longEdge = 1280.0

  enum BatchSlot: Equatable {
    case present
    case absent
    case failed
  }

  /// Distinguish missing AX attributes (normal on leaves) from real read errors.
  static func classifyBatchValue(_ value: AnyObject) -> BatchSlot {
    let cf = value as CFTypeRef
    guard CFGetTypeID(cf) == AXValueGetTypeID(),
      AXValueGetType(cf as! AXValue) == .axError else { return .present }
    var error = AXError.failure
    if AXValueGetValue(cf as! AXValue, .axError, &error),
      error == .attributeUnsupported || error == .noValue {
      return .absent
    }
    return .failed
  }

  private static let imageNodeKeys: CFArray = [
    kAXRoleAttribute, kAXSubroleAttribute, kAXChildrenAttribute,
  ] as [CFString] as CFArray
  private static let geometryEnabledKeys: CFArray = [
    kAXPositionAttribute, kAXSizeAttribute, kAXEnabledAttribute,
  ] as [CFString] as CFArray
  private static let displayMetadataKeys: CFArray = [
    kAXValueAttribute, kAXTitleAttribute, kAXDescriptionAttribute,
  ] as [CFString] as CFArray
  private static let protectedDisplayMetadataKeys: CFArray = [
    kAXTitleAttribute, kAXDescriptionAttribute,
  ] as [CFString] as CFArray

  /// Convert a batched subrole slot into an optional string.
  /// `.absent` means genuinely no subrole (`""`); `.failed` or a non-string `.present`
  /// value returns `nil` so callers treat it as protected rather than ordinary.
  static func decodeSubrole(_ value: CFTypeRef?, slot: BatchSlot) -> String? {
    switch slot {
    case .absent: return ""
    case .present: return value as? String
    case .failed: return nil
    }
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
    return decodeSubrole(status: AXUIElementCopyAttributeValue(e, kAXSubroleAttribute as CFString, &out), value: out)
  }

  static func displayMetadataSpec(role: String, subrole: String?) -> (keys: CFArray, count: Int, includesValue: Bool) {
    guard let subrole, !Policy.protectedRole(role, subrole) else {
      return (protectedDisplayMetadataKeys, 2, false)
    }
    return (displayMetadataKeys, 3, true)
  }

  /// Never request `kAXValueAttribute` for protected roles/subroles or unreadable
  /// (`nil`) subroles, on either the batched read path or the per-attribute fallback path.
  static func readDisplayMetadata(
    role: String,
    subrole: String?,
    batch: (_ keys: CFArray, _ count: Int) -> [CFTypeRef?]?,
    valueFallback: () -> String?,
    titleFallback: () -> String?,
    descriptionFallback: () -> String?
  ) -> (value: String?, title: String?, description: String?) {
    let spec = displayMetadataSpec(role: role, subrole: subrole)
    let meta = batch(spec.keys, spec.count)
    if spec.includesValue {
      return (
        meta != nil ? decodeValueText(meta![0]) : valueFallback(),
        meta != nil ? (meta![1] as? String) : titleFallback(),
        meta != nil ? (meta![2] as? String) : descriptionFallback()
      )
    }
    return (
      nil,
      meta != nil ? (meta![0] as? String) : titleFallback(),
      meta != nil ? (meta![1] as? String) : descriptionFallback()
    )
  }

  private static func unpackRect(_ position: CFTypeRef?, _ size: CFTypeRef?) -> CGRect? {
    guard let p = position, let s = size,
      CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID()
    else { return nil }
    var point = CGPoint.zero
    var cgSize = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &point),
      AXValueGetValue(s as! AXValue, .cgSize, &cgSize)
    else { return nil }
    return CGRect(origin: point, size: cgSize)
  }

  static func deadline(now: Double, budget: Double, outer: Double?) -> Double {
    min(now + budget,outer ?? .infinity)
  }

  // The two AppKit practice tables have no headers or non-row children.
  // Other applications can expose extra controls, so retain the full tree there.
  private let practiceTables: Bool
  init(practiceTables: Bool = false) { self.practiceTables = practiceTables }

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

  struct Read {
    let nodes: [LiveNode<AXUIElement>]
    let ax: LiveAXRead<AXUIElement>
    var imageSafe = false
    var imageSkipReason: ImageSkipReason? = nil
    var timedOut = false
    var editTree: LiveEditScene<AXUIElement>.Tree?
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

  /// Depth-first read of `window`. Elements appear only if on-screen within the window frame.
  /// Pass `includeMetadata: false` for coherence re-reads that discard `nodes` and only verify
  /// privacy safety, window structure, and prioritized element identities.
  func read(window: AXUIElement, windowID: CGWindowID, frame: CGRect, budget: Double = 1.5, checkImage: Bool = false,
    requireWebArea: Bool = false, forEdit: Bool = false, identify: Bool = false,
    includeMetadata: Bool = true) -> Read {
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
    func imageAttribute(_ e: AXUIElement, _ key: String) -> CFTypeRef? {
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining > 0 else { scan.incomplete(.timeout); return nil }
      AXUIElementSetMessagingTimeout(e, Float(min(remaining, 0.1)))
      var result: CFTypeRef?
      switch AXUIElementCopyAttributeValue(e, key as CFString, &result) {
      case .success: return result
      case .attributeUnsupported, .noValue: return nil
      default: scan.incomplete(ProcessInfo.processInfo.systemUptime >= deadline ? .timeout : .incompleteAX); return nil
      }
    }
    func imageBatch(_ e: AXUIElement, _ keys: CFArray, count: Int) -> [(CFTypeRef?, BatchSlot)]? {
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining > 0 else { scan.incomplete(.timeout); return nil }
      AXUIElementSetMessagingTimeout(e, Float(min(remaining, 0.1)))
      var raw: CFArray?
      guard AXUIElementCopyMultipleAttributeValues(e, keys, [], &raw) == .success,
        let values = raw as? [AnyObject], values.count == count else {
        scan.incomplete(ProcessInfo.processInfo.systemUptime >= deadline ? .timeout : .incompleteAX)
        return nil
      }
      var out: [(CFTypeRef?, BatchSlot)] = []
      out.reserveCapacity(count)
      for item in values {
        let slot = Self.classifyBatchValue(item)
        if slot == .failed {
          scan.incomplete(ProcessInfo.processInfo.systemUptime >= deadline ? .timeout : .incompleteAX)
        }
        out.append((slot == .present ? item as CFTypeRef : nil, slot))
      }
      return out
    }
    func optionalBatch(_ e: AXUIElement, _ keys: CFArray, count: Int) -> [CFTypeRef?]? {
      let remaining = deadline - ProcessInfo.processInfo.systemUptime
      guard remaining > 0 else { return nil }
      AXUIElementSetMessagingTimeout(e, Float(min(remaining, 0.1)))
      var raw: CFArray?
      guard AXUIElementCopyMultipleAttributeValues(e, keys, [], &raw) == .success,
        let values = raw as? [AnyObject], values.count == count else { return nil }
      return values.map { Self.classifyBatchValue($0) == .present ? $0 as CFTypeRef : nil }
    }
    // `area`: the nearest scroll area above `e` (`LiveArea`), carried down so a list records the one it sits in.
    func walk(_ e: AXUIElement, depth: Int, zone inherited: LiveZone, area: LiveArea<AXUIElement>) {
      guard depth <= (checkImage ? Policy.maxAncestry : Self.maxDepth) else { scan.incomplete(.depthLimit); return }
      guard visited < Self.maxNodes else { scan.incomplete(.nodeLimit); return }
      guard ProcessInfo.processInfo.systemUptime < deadline else { scan.incomplete(.timeout); return }
      visited += 1
      let role: String
      let subrole: String?
      let rawChildren: CFTypeRef?
      if checkImage {
        guard let batch = imageBatch(e, Self.imageNodeKeys, count: 3) else { return }
        role = batch[0].0 as? String ?? ""
        let roleReadable = batch[0].1 != .failed
        subrole = Self.decodeSubrole(batch[1].0, slot: batch[1].1)
        if roleReadable {
          if let subrole {
            scan.visit(role, subrole)
          } else {
            if Policy.protectedRole(role, "") { scan.visit(role, "") }
            scan.incomplete(.incompleteAX)
          }
        } else if Policy.protectedRole("AXGroup", subrole ?? "") {
          scan.visit("AXGroup", subrole ?? "")
        }
        if practiceTables && role == "AXTable" {
          rawChildren = imageAttribute(e, kAXVisibleRowsAttribute)
        } else {
          rawChildren = batch[2].0
        }
      } else {
        role = string(e, kAXRoleAttribute) ?? ""
        subrole = nil
        let childrenKey = practiceTables && role == "AXTable" ? kAXVisibleRowsAttribute : kAXChildrenAttribute
        rawChildren = attr(e, childrenKey)
      }
      if forEdit {
        guard scan.safe, !role.isEmpty, visited <= LiveObservationBuilder.maxElements,
          let attributes = LiveEditAttributes.read(e,remaining:&remainingUnits,identify:identify)
        else { scan.incomplete(.incompleteAX); return }
        editTree.append((e, role, subrole ?? "", depth, attributes))
      }
      let zone = Self.zone(role: role, inherited: inherited, element: e, subrole: subrole)
      if depth > 0, LiveObservationBuilder.allowedRoles.contains(role) || role == "AXSecureTextField" {
        let geom = optionalBatch(e, Self.geometryEnabledKeys, count: 3)
        let frameOpt = geom.flatMap { Self.unpackRect($0[0], $0[1]) } ?? (geom == nil ? rect(e) : nil)
        if let f = frameOpt, f.intersects(frame) {
          let actualSubrole: String? = checkImage ? subrole : Self.readSubrole(e)
          let enabledRead = geom != nil ? (geom![2] as? Bool) : (attr(e, kAXEnabledAttribute) as? Bool)
          let value: String?
          let title: String?
          let description: String?
          let label: String
          let nodeActions: [String]
          if includeMetadata {
            let meta = Self.readDisplayMetadata(
              role: role,
              subrole: actualSubrole,
              batch: { optionalBatch(e, $0, count: $1) },
              valueFallback: { Self.valueText(e) },
              titleFallback: { string(e, kAXTitleAttribute) },
              descriptionFallback: { string(e, kAXDescriptionAttribute) }
            )
            value = meta.value
            title = meta.title
            description = meta.description
            label = Self.label(role:role,subrole:actualSubrole,title:title,description:description) {
              string(e,kAXPlaceholderValueAttribute)
            }
            nodeActions = actions(e)
          } else {
            value = nil; title = nil; description = nil; label = ""; nodeActions = []
          }
          var node = LiveNode(role: role, subrole: actualSubrole ?? "", label: label,
                              value: value, enabled: enabledRead ?? true, frame: f, actions: nodeActions, handle: e,
                              zone: zone, focused: focusedElement.map { CFEqual($0, e) } ?? false)
          node.subroleReadable = actualSubrole != nil
          node.enabledRead = enabledRead
          node.titleRead = title; node.descriptionRead = description
          if includeMetadata, LiveArea<AXUIElement>.recorded.contains(role) { node.area = area }
          nodes.append(node)
        }
      }
      if checkImage, let rawChildren, !(rawChildren is [AXUIElement]) { scan.incomplete(.incompleteAX) }
      // Read exactly as every check before a wheel event reads it, so the two compare like for like.
      let inner = includeMetadata
        ? area.below(role: role, handle: e, read: { LiveHelperBackend.liveRead(e).exact })
        : .outside
      for kid in (rawChildren as? [AXUIElement]) ?? [] { walk(kid, depth: depth + 1, zone: zone, area: inner) }
    }
    walk(window, depth: 0, zone: .body, area: .outside)
    // At most `maxElements`, most useful first (focus, sheets, toolbar, sidebar, enabled controls), in reading order.
    let complete = forEdit && checkImage && editTree.count == visited && nodes.count <= LiveObservationBuilder.maxElements
    nodes = LiveObservationBuilder.prioritize(nodes)

    let projected = nodes
      .map { (handle: $0.handle, role: $0.role == "AXSecureTextField" ? "AXTextField" : $0.role) }
    let ax = LiveAXRead(windowID: windowID, frame: rect(window) ?? frame, elements: Array(projected),
                        childSurfaces: Self.childSurfaces(window))
    let endedOnTime = ProcessInfo.processInfo.systemUptime < deadline
    if checkImage && !endedOnTime { scan.incomplete(.timeout) }
    let timedOut = scan.timedOut || !endedOnTime
    let imageSafe = checkImage && scan.permitsImage(requireWebArea: requireWebArea) && ax.childSurfaces == 0 && endedOnTime
    let skipReason: ImageSkipReason? = checkImage && !imageSafe
      ? scan.skipReason(requireWebArea: requireWebArea, childSurfaces: ax.childSurfaces)
      : nil
    return Read(nodes: nodes, ax: ax, imageSafe: imageSafe, imageSkipReason: skipReason,
      timedOut: timedOut, editTree: complete ? editTree : nil)
  }

  /// Which region of the window `e` starts, so its descendants rank accordingly. A sheet stays a sheet.
  static func zone(role: String, inherited: LiveZone, element e: AXUIElement, subrole: String? = nil) -> LiveZone {
    if inherited == .sheet { return .sheet }
    switch role {
    case "AXSheet", "AXDrawer", "AXPopover": return .sheet
    case "AXToolbar": return .toolbar
    case "AXOutline", "AXList", "AXScrollArea", "AXSplitGroup", "AXGroup":
      let sub = subrole ?? string(e, kAXSubroleAttribute) ?? ""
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

  static func decodeValueText(_ v: CFTypeRef?) -> String? {
    guard let v else { return nil }
    if let s = v as? String { return s }
    if let n = v as? NSNumber { return "\(n)" }
    return nil
  }

  static func valueText(_ e: AXUIElement) -> String? {
    decodeValueText(attr(e, kAXValueAttribute))
  }

  /// Builds the observation, installs the table (latest view only) and returns the projection.
  /// `frozen` nil ⇒ AX-only with a virtual image size.
  func project(view: UInt64, scene: UInt64, app: String, title: String, read: Read, frozen: FrozenSample?,
               wantImage: Bool, withheld: LiveWithheld?, table: inout ViewTable<AXUIElement>) throws -> LiveObservation {
    let frame = frozen?.windowFrame ?? read.ax.frame
    let geometry: LiveGeometry
    if let frozen {
      // The smaller of the two axes, so the rounded content size can never exceed the image on either one.
      let s = min(Double(frozen.image.width) / Double(frame.width), Double(frozen.image.height) / Double(frame.height))
      geometry = try LiveGeometry(windowFrame: frame, scale: s,
                                  imageSize: IntSize(frozen.image.width, frozen.image.height), generation: view)
    } else {
      geometry = try LiveGeometry.virtual(windowFrame: frame, generation: view)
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
