#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices
import ImageIO
import SpikeCore
import UniformTypeIdentifiers

/// Reads the bound window's AX tree (read-only, bounded) and builds the §3.2 projection.
/// The only SpikeApp piece of h4; every decision lives in SpikeCore and is tested there.
final class LiveProjector {
  static let maxDepth = 14, maxNodes = 4000, maxJPEGBytes = 1_500_000
  static let longEdge = 1280.0

  // The two AppKit practice tables have no headers or non-row children.
  // Other applications can expose extra controls, so retain the full tree there.
  private let practiceTables: Bool
  init(practiceTables: Bool = false) { self.practiceTables = practiceTables }

  struct Read {
    let nodes: [LiveNode<AXUIElement>]
    let ax: LiveAXRead<AXUIElement>
  }

  /// Depth-first read of `window`. Elements appear only if on-screen within the window frame.
  func read(window: AXUIElement, windowID: CGWindowID, frame: CGRect, budget: Double = 1.0) -> Read {
    var nodes: [LiveNode<AXUIElement>] = []
    var visited = 0
    let key = "axDeadline"
    let dict = Thread.current.threadDictionary
    let previous = dict[key]
    dict[key] = ProcessInfo.processInfo.systemUptime + budget
    defer { if let previous { dict[key] = previous } else { dict.removeObject(forKey: key) } }

    func walk(_ e: AXUIElement, depth: Int) {
      guard depth <= Self.maxDepth, visited < Self.maxNodes else { return }
      visited += 1
      let role = string(e, kAXRoleAttribute) ?? ""
      if depth > 0, LiveObservationBuilder.allowedRoles.contains(role) || role == "AXSecureTextField",
        let f = rect(e), f.intersects(frame) {
        let value = Self.valueText(e)
        let label = string(e, kAXTitleAttribute).flatMap { $0.isEmpty ? nil : $0 }
          ?? string(e, kAXDescriptionAttribute) ?? ""
        let enabled = (attr(e, kAXEnabledAttribute) as? Bool) ?? true
        nodes.append(LiveNode(role: role, subrole: string(e, kAXSubroleAttribute) ?? "", label: label,
                              value: value, enabled: enabled, frame: f, actions: actions(e), handle: e))
      }
      let children = practiceTables && role == "AXTable" ? kAXVisibleRowsAttribute : kAXChildrenAttribute
      for kid in (attr(e, children) as? [AXUIElement]) ?? [] { walk(kid, depth: depth + 1) }
    }
    walk(window, depth: 0)

    let projected = nodes.filter { LiveObservationBuilder.allowedRoles.contains($0.role == "AXSecureTextField" ? "AXTextField" : $0.role) }
      .prefix(LiveObservationBuilder.maxElements)
      .map { (handle: $0.handle, role: $0.role == "AXSecureTextField" ? "AXTextField" : $0.role) }
    let ax = LiveAXRead(windowID: windowID, frame: rect(window) ?? frame, elements: Array(projected),
                        childSurfaces: Self.childSurfaces(window))
    return Read(nodes: nodes, ax: ax)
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
  /// `frozen` nil ⇒ AX-only with a virtual image size.
  func project(view: UInt64, scene: UInt64, app: String, title: String, read: Read, frozen: FrozenSample?,
               wantImage: Bool, withheld: LiveWithheld?, table: inout ViewTable<AXUIElement>) throws -> LiveObservation {
    let frame = frozen?.windowFrame ?? read.ax.frame
    let geometry: LiveGeometry
    if let frozen {
      let s = Double(frozen.image.width) / Double(frame.width)
      geometry = try LiveGeometry(windowFrame: frame, scale: s,
                                  imageSize: IntSize(frozen.image.width, frozen.image.height), generation: view)
    } else {
      geometry = try LiveGeometry.virtual(windowFrame: frame, generation: view)
    }
    let image = wantImage && withheld == nil ? frozen.flatMap { Self.jpeg($0.image) } : nil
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
