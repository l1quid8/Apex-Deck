#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import SpikeCore

struct LivePlayerButton: Equatable {
  let exact: LiveExact
  let actions: [String]

  /// Keep the optional subrole exactly as read for ActionCheck. The
  /// projector represents its absence with an empty subrole.
  func pressBaseline(_ raw: [String?]?) -> [String?]? {
    guard let raw, raw.count == 6, exact.subroleReadable, exact.enabled == true, raw[5] == "1",
      exact.role == "AXButton", raw[0] == exact.role, (raw[1] ?? "") == exact.subrole,
      raw[2].map({Array($0.utf16)}) == exact.title,
      raw[3].map({Array($0.utf16)}) == exact.description,
      raw[4].map({Array($0.utf16)}) == exact.value else { return nil }
    return raw
  }

  /// Only the first sample after the authorized pointer move may expand
  /// the button's existing, single-letter shortcut hint. Pin that sample.
  func holds(_ next: Self, pause: Bool, afterHover: Bool) -> Bool {
    guard exact.subroleReadable, next.exact.subroleReadable, exact.role == "AXButton", exact.enabled == true,
      !Policy.protectedRole(exact.role,exact.subrole),
      actions.contains("AXPress"), actions == next.actions else { return false }
    if exact == next.exact { return true }
    let current = next.exact
    let verb = pause ? "Pause" : "Play"
    let prefix = Array((verb + " (").utf16)
    guard afterHover, current.role == exact.role, current.subrole == exact.subrole,
      current.enabled == true, current.value == exact.value,
      exact.title == exact.label, exact.description == exact.label,
      current.title == current.label, current.description == current.label,
      exact.label.count == prefix.count + 2, exact.label.starts(with:prefix), exact.label.last == 41
    else { return false }
    let key = exact.label[prefix.count]
    return (97...122).contains(key) && current.label == Array((verb + " keyboard shortcut ").utf16) + [key]
  }
}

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
  let control: LivePlayerButton
  let slider: H
  let sliderFrame: CGRect
  let groups: [H]
  let playerFrame: CGRect
  let playerName: [UInt16]
  let duration: Double
  let position: Double
  var buttonPoint: CGPoint { CGPoint(x:buttonFrame.midX,y:buttonFrame.midY) }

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
      guard node.enabledRead == true, node.recognized == nil, !node.isProtected,
        let rect = node.frame, !rect.isEmpty, bounds.contains(rect) else { return nil }
    }
    return (button,seek)
  }

  func matches(_ next: Self, advance: Bool, afterPress: Bool = false) -> Bool {
    window == next.window && frame == next.frame && epoch == next.epoch
      && document == next.document && page == next.page && bounds == next.bounds
      && (focus == next.focus || (afterPress && button == next.focus))
      && button == next.button && buttonFrame == next.buttonFrame && control.actions == next.control.actions
      && slider == next.slider && sliderFrame == next.sliderFrame
      && groups == next.groups && playerFrame == next.playerFrame && playerName == next.playerName
      && duration.isFinite && duration == next.duration && position > 0 && position < duration
      && (advance ? next.position > position : next.position >= position) && next.position < duration
  }

  /// A compact Play hint and a whole-second clock can be a stale
  /// projection while the controls are hidden. That view may authorize
  /// a pointer move only. It cannot supply a mouse-down baseline.
  var needsReveal: Bool {
    let label = control.exact.label
    return position.isFinite && position > 0 && position < duration && position.rounded() == position
      && label.starts(with:Array("Play (".utf16))
      && Self.pauseLabel(String(decoding:label,as:UTF16.self)) == false
      && control.holds(control,pause:false,afterHover:false)
  }

  func stationary(_ next: Self) -> Bool {
    matches(next,advance:false) && control == next.control && position == next.position
  }

  /// Proof for the move alone. Exposing a different whole-second position
  /// requires the same shortcut to expand. It establishes neither elapsed
  /// time nor playback. Pin the first visible sample for all later reads.
  func revealed(open: () -> Bool, read: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Self? {
    let deadline = now() + 2.6
    guard needsReveal, open(), let first = read(), matches(first,advance:false),
      control.holds(first.control,pause:false,afterHover:true),
      first.position.rounded() == first.position,
      position == first.position || control != first.control, open(), now() < deadline else { return nil }
    return first.paused(since:first.position,open:{ now() < deadline && open() },read:{
      guard let next = read(), first.stationary(next) else { return nil }
      return next
    },now:now,wait:wait)
  }

  /// A hidden whole-second clock may finish one tick on the same hover
  /// that expands its shortcut. That tick cannot prove playback. Establish
  /// a fresh stationary baseline across a full tick before allowing Play.
  func paused(since start: Double, open: () -> Bool, read: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Self? {
    let deadline = now() + 2.2
    guard position == start, open(), let before = read(), matches(before,advance:false),
      control.holds(before.control,pause:false,afterHover:true), open(), now() < deadline else { return nil }
    let tick = before.position != start
    if tick {
      guard control != before.control, start.rounded() == start, before.position - start == 1 else { return nil }
    }
    let stable = now()
    for index in 1...18 {
      guard open(), now() < deadline else { return nil }
      wait(0.1)
      guard open(), now() < deadline, let current = read(), before.matches(current,advance:false),
        current.control == before.control, current.position == before.position, open(), now() < deadline
      else { return nil }
      if index >= 2 && now() - stable >= (before.position.rounded() == before.position ? 1.1 : 0.3) {
        return current
      }
    }
    return nil
  }

  /// Require the opposite control on the same player, plus actual progress
  /// after Play or a stationary position across a full clock tick after Pause.
  /// Every poll is read-only. A failed sample never restarts the proof.
  func confirmed(pause: Bool, open: () -> Bool, opposite: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Bool {
    let started = now(), deadline = started + (pause ? 2.6 : 3.6)
    var previous: Self?
    var stable = started
    var advances = 0
    for _ in 0..<25 {
      guard open(), now() < deadline, let current = opposite(), open(), now() < deadline,
        matches(current,advance:false,afterPress:true),
        previous?.matches(current,advance:false) != false else { return false }
      if let previous {
        guard previous.control == current.control else { return false }
        if pause {
          guard previous.position == current.position else { return false }
          if now() - stable >= 1.1 { return true }
        } else if current.position > previous.position {
          advances += 1
          if advances >= 2 && now() - stable >= 0.3 { return true }
        }
      } else { stable = now() }
      previous = current
      wait(0.15)
    }
    return false
  }

  /// Navigation alone does not prove playback. Establish a new player
  /// only at the exact approved destination. Once observed, never rebase
  /// to another player, a seek, a reset clock or an interrupted session.
  static func confirmPlayback(expected: Double, open: () -> Bool, read: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Bool {
    let deadline = now() + 4.5
    var previous: Self?
    var start = 0.0, firstPosition = 0.0, advances = 0
    for _ in 0..<30 {
      guard expected.isFinite, expected > 0, open(), now() < deadline else { return false }
      guard let current = read() else {
        guard previous == nil, open(), now() < deadline else { return false }
        wait(0.15)
        continue
      }
      let time = now()
      guard time < deadline, open(), abs(current.duration - expected) <= 1,
        current.position.isFinite, current.position > 0, current.position < current.duration,
        Self.pauseLabel(String(decoding:current.control.exact.label,as:UTF16.self)) == true
      else { return false }
      if let previous {
        guard previous.matches(current,advance:false), current.control == previous.control,
          current.position - firstPosition <= 2 * (time - start) + 1 else { return false }
        if current.position > previous.position { advances += 1 }
        if advances >= 2 && time - start >= 0.3 && current.position - firstPosition >= 0.25 {
          return open() && now() < deadline
        }
      } else {
        firstPosition = current.position
        start = time
      }
      previous = current
      wait(0.17)
    }
    return false
  }

  /// Poll state only while the same approved control is under the pointer.
  /// There is no retry of a press, missing player or failed ownership proof.
  func waitForMotion(since start: Double, open: () -> Bool, read: () -> Self?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Self? {
    let deadline = now() + 1.4
    var pin: LivePlayerButton?
    var last = position
    for _ in 0..<30 {
      guard open(), now() < deadline, let current = read(),
        matches(current,advance:false), current.position >= last,
        (pin ?? control).holds(current.control,pause:true,afterHover:pin == nil),
        open(), now() < deadline else { return nil }
      // Revealing hidden controls can flush a stale timestamp. Only a
      // subsequent advance with that same control is evidence of motion.
      if pin != nil, current.position > start, current.position > last { return current }
      pin = current.control
      last = current.position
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
      focus:focus,epoch:epoch,button:button.handle,buttonFrame:buttonFrame,
      control:LivePlayerButton(exact:LiveExact(role:button.role,subrole:button.subrole,label:button.label,
        value:button.value,enabled:button.enabledRead,title:button.titleRead,description:button.descriptionRead,
        subroleReadable:button.subroleReadable),
        actions:button.actions),slider:seek.handle,sliderFrame:sliderFrame,
      groups:groups,playerFrame:box,playerName:Array(name.utf16),duration:duration,position:position),button)
  }
}
#endif
