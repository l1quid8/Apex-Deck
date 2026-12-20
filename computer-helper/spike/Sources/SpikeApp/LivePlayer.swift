#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// A player observed through Accessibility. No images, addresses, timing
/// values or handles from this proof leave the helper. Only the exact
/// button is proposed. The seek bar supplies independent motion evidence.
struct LivePlayer<H: Equatable> {
  let window: H
  let frame: CGRect
  let document: H
  let page: LiveWebProof.Page
  let bounds: CGRect
  let focus: H
  let epoch: UInt64
  let button: H
  let buttonFrame: CGRect
  let slider: H
  let sliderFrame: CGRect
  let groups: [H]
  let playerFrame: CGRect
  let playerName: [UInt16]
  let duration: Double
  let position: Double

  static func pauseLabel(_ raw: String) -> Bool? {
    let tokens = raw.lowercased().split(whereSeparator:{ $0.isWhitespace })
    guard let name = tokens.first, name == "pause" || name == "play" else { return nil }
    if tokens.count > 1 {
      let suffix = tokens.dropFirst().joined(separator:" ")
      let key: Substring
      if suffix.hasPrefix("("), suffix.hasSuffix(")") { key = suffix.dropFirst().dropLast() }
      else if suffix.hasPrefix("keyboard shortcut ") { key = suffix.dropFirst("keyboard shortcut ".count) }
      else { return nil }
      guard key.utf8.count == 1, let byte = key.utf8.first, (97...122).contains(byte) else { return nil }
    }
    return name == "pause"
  }

  static func controls(_ nodes: [LiveNode<H>], in bounds: CGRect, pause: Bool) -> (LiveNode<H>,LiveNode<H>)? {
    let controls = nodes.filter { pauseLabel($0.label) != nil }
    let sliders = nodes.filter { $0.role == "AXSlider" && ["seek","seek slider"].contains($0.label.lowercased()) }
    guard controls.count == 1, sliders.count == 1, let button = controls.first, let seek = sliders.first,
      pauseLabel(button.label) == pause, button.role == "AXButton", button.actions.contains("AXPress"),
      button.handle != seek.handle else { return nil }
    for node in [button,seek] {
      guard node.enabledRead == true, node.recognized == nil, !Policy.protectedRole(node.role,node.subrole),
        let rect = node.frame, !rect.isEmpty, bounds.contains(rect) else { return nil }
    }
    return (button,seek)
  }

  func matches(_ next: Self, advance: Bool, afterPress: Bool = false) -> Bool {
    window == next.window && frame == next.frame && epoch == next.epoch
      && document == next.document && page == next.page && bounds == next.bounds
      && (focus == next.focus || (afterPress && button == next.focus))
      && button == next.button && buttonFrame == next.buttonFrame
      && slider == next.slider && sliderFrame == next.sliderFrame
      && groups == next.groups && playerFrame == next.playerFrame && playerName == next.playerName
      && duration.isFinite && duration == next.duration && position > 0 && position < duration
      && (advance ? next.position > position : next.position >= position) && next.position < duration
  }

  /// A Play button at a moving position can be buffering or belong to a
  /// different item. Require the same paused position through the last read.
  func paused(since start: Double, open: () -> Bool, read: () -> Self?,
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Self? {
    guard position == start, open(), let before = read(), matches(before,advance:false),
      before.position == start, open() else { return nil }
    wait(0.3)
    guard open(), let after = read(), before.matches(after,advance:false),
      after.position == start, open() else { return nil }
    return after
  }

  /// Require the opposite control on the same player, plus actual progress
  /// after Play or a stationary position across a full clock tick after Pause.
  /// Every poll is read-only. A failed sample never restarts the proof.
  func confirmed(pause: Bool, open: () -> Bool, opposite: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Bool {
    let started = now(), deadline = started + 2.6
    var previous: Self?
    var stable = started
    for _ in 0..<20 {
      guard open(), now() < deadline, let current = opposite(), open(), now() < deadline,
        matches(current,advance:false,afterPress:true),
        previous?.matches(current,advance:false) != false else { return false }
      if let previous {
        if pause {
          guard previous.position == current.position else { return false }
          if now() - stable >= 1.1 { return true }
        } else if current.position > position { return true }
      } else { stable = now() }
      previous = current
      wait(0.15)
    }
    return false
  }

  /// Poll state only while the same approved control is under the pointer.
  /// There is no retry of a press, missing player or failed ownership proof.
  func waitForMotion(since start: Double, open: () -> Bool, read: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Self? {
    let deadline = now() + 1.4
    for _ in 0..<30 {
      guard open(), now() < deadline, let current = read(),
        matches(current,advance:false), open(), now() < deadline else { return nil }
      if current.position > start { return current }
      wait(0.05)
    }
    return nil
  }
}

extension LivePlayer where H == AXUIElement {
  /// Both paths must meet inside a common control group and then a named
  /// player. A slider elsewhere in the document cannot qualify a button.
  private static func groupPath(_ item: AXUIElement) -> [AXUIElement] {
    var path = [AXUIElement]()
    var current = item
    for _ in 0..<5 {
      guard let group = element(current,kAXParentAttribute), string(group,kAXRoleAttribute) == "AXGroup",
        !path.contains(group) else { break }
      path.append(group)
      current = group
    }
    return path
  }

  static func read(_ read: LiveProjector.Read, document doc: LiveWebView.Document,
    window: AXUIElement, focus: AXUIElement, epoch: UInt64, pause: Bool) -> (Self,LiveNode<AXUIElement>)? {
    guard read.imageSafe, read.ax.childSurfaces == 0, read.nodes.count < LiveObservationBuilder.maxElements,
      let (button,seek) = controls(read.nodes,in:doc.bounds,pause:pause),
      let buttonFrame = button.frame, let sliderFrame = seek.frame,
      LiveWebView.topDocument(button.handle,is:doc.area), LiveWebView.topDocument(seek.handle,is:doc.area)
    else { return nil }
    let buttons = groupPath(button.handle), sliders = groupPath(seek.handle)
    guard let common = buttons.first(where:sliders.contains),
      let joined = buttons.firstIndex(of:common), joined <= 2,
      let other = sliders.firstIndex(of:common), other <= 2,
      let player = buttons.dropFirst(joined+1).first, player == sliders.dropFirst(other+1).first,
      let box = rect(player), box.contains(buttonFrame), box.contains(sliderFrame),
      let name = [string(player,kAXTitleAttribute),string(player,kAXDescriptionAttribute)]
        .compactMap({ $0 }).first(where:{ !$0.isEmpty && $0.utf16.count <= 512 }) else { return nil }
    func number(_ key: String) -> Double? {
      guard let value = attr(seek.handle,key), CFGetTypeID(value) == CFNumberGetTypeID(),
        let number = value as? NSNumber, number.doubleValue.isFinite else { return nil }
      return number.doubleValue
    }
    guard number(kAXMinValueAttribute) == 0, let duration = number(kAXMaxValueAttribute),
      let position = number(kAXValueAttribute), position > 0, position < duration else { return nil }
    let groups = Array(buttons.prefix(joined)) + [common] + Array(sliders.prefix(other)) + [player]
    return (Self(window:window,frame:read.ax.frame,document:doc.area,page:doc.page,bounds:doc.bounds,
      focus:focus,epoch:epoch,button:button.handle,buttonFrame:buttonFrame,slider:seek.handle,sliderFrame:sliderFrame,
      groups:groups,playerFrame:box,playerName:Array(name.utf16),duration:duration,position:position),button)
  }
}
#endif
