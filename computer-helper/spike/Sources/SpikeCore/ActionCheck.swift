import Foundation
import CoreGraphics

/// What the target looked like just before or just after an action. Cheap to take:
/// a few accessibility reads and, when Screen Recording allows, a tiny greyscale thumbnail.
public struct ActionView: Equatable {
  public var frontPID: Int32?
  public var frontName: String
  public var windowID: UInt32?
  public var windowTitle: String
  public var windowCount: Int
  /// Hash of the focused element, consistent with CFEqual.
  public var focusedElement: Int?
  public var focusedRole: String
  public var focusedValue: Int?
  /// The focused element's text, kept in the helper only: typing is proven against it exactly (`typedExactly`).
  public var focusedText: String?
  public var selection: [Int]?
  /// Greyscale thumbnail of the target window, or nil if it could not be captured.
  public var pixels: [UInt8]?
  /// Set by `ActionCheck.run` on the final post-action view: whether a pixel-only change held in two
  /// consecutive samples outside the quiet range. nil on views `run` never judged.
  public var pixelsConfirmed: Bool?
  /// The acted element's own attributes, one reading each in a fixed order (role, subrole, title, description, value,
  /// enabled), when the act named one and its role could be read; an attribute that couldn't be read is nil. Set by
  /// the caller's `observe`; only `confirmed` reads it. An unreadable element is nil, never empty readings (primitive
  /// review of 0a262acf: a click target whose reads all failed counted as changed).
  public var targetState: [String?]?
  /// How far the scrolled area's own scroll bar stands, signed so that the requested direction is larger. Set by
  /// the caller's `observe` for a scroll whose scroll bar could be read; only `confirmed` reads it.
  public var targetScroll: Double?

  /// Bounds of the target window's static title on the thumbnail grid.
  public struct TitleLabel: Equatable {
    let text: String
    let pixels: CGRect
    let frame: CGRect
    public init?(text: String, frame: CGRect, window: CGRect) {
      guard !text.isEmpty, !frame.isEmpty, !window.isEmpty, window.contains(frame),
        window.width.isFinite, window.height.isFinite else { return nil }
      let size = ThumbnailGrid.size(windowWidth: window.width, windowHeight: window.height)
      let sx = CGFloat(size.width) / window.width, sy = CGFloat(size.height) / window.height
      self.text = text
      self.frame = frame
      pixels = CGRect(x: (frame.minX - window.minX) * sx, y: (frame.minY - window.minY) * sy,
        width: frame.width * sx, height: frame.height * sy).integral
    }
  }
  public var titleLabel: TitleLabel?

  public init(frontPID: Int32? = nil, frontName: String = "", windowID: UInt32? = nil, windowTitle: String = "",
    windowCount: Int = 0, focusedElement: Int? = nil, focusedRole: String = "", focusedValue: Int? = nil,
    selection: [Int]? = nil, pixels: [UInt8]? = nil, pixelsConfirmed: Bool? = nil) {
    self.frontPID = frontPID; self.frontName = frontName; self.windowID = windowID; self.windowTitle = windowTitle
    self.windowCount = windowCount; self.focusedElement = focusedElement; self.focusedRole = focusedRole
    self.focusedValue = focusedValue; self.selection = selection; self.pixels = pixels
    self.pixelsConfirmed = pixelsConfirmed
  }
}

/// Argument checks that need no app, run before anything is brought to the front,
/// so a refused command never interrupts the person.
public enum InputRequest {
  public static let buttons: Set<String> = ["left", "right", "middle"]
  public static func point(_ p: CGPoint, in frame: CGRect) throws {
    guard p.x.isFinite, p.y.isFinite, frame.contains(p) else { throw Refusal("point_outside_window") }
  }
  public static func click(button: String, count: Int) throws {
    guard buttons.contains(button), (1...3).contains(count) else { throw Refusal("invalid_arguments") }
  }
  public static func scroll(direction: String, amount: Int) throws {
    guard ["up", "down", "left", "right"].contains(direction), (1...20).contains(amount) else { throw Refusal("invalid_arguments") }
  }
  public static func type(_ text: String) throws {
    guard text.utf16.count <= 65_536 else { throw Refusal("invalid_arguments") }
  }
  /// Typing, plus the field it clicks first when one was named.
  public static func typing(_ text: String, field: CGPoint?, in frame: CGRect) throws {
    try type(text)
    if let field { try point(field, in: frame) }
  }
  @discardableResult
  public static func key(_ name: String) throws -> (UInt16, UInt64) {
    guard let (code, flags) = Policy.key(name) else { throw Refusal("unsupported_key") }
    guard !Policy.blockedShortcut(code: code, flags: flags) else { throw Refusal("shortcut_blocked") }
    return (code, flags)
  }
}

/// Decides whether an action did anything, so a reply never claims a success it can't see.
public enum ActionCheck {
  /// The order every checked action runs in. Validation comes before focus, so a refusal leaves
  /// the front app alone. The baseline is taken after `prepare` (such as clicking a field before
  /// typing), so that step's own effect can't stand in for the action's. `strayFront` is the first
  /// sample after the action that identified an app other than the target in front, kept even when
  /// a later sample replaces it, so an app that came forward and went away again is still reported.
  /// A sample where macOS named no front app is unknown, not a switch, and never takes that slot.
  ///
  /// In `background` delivery the app in front should stay whatever the person had in front, so a
  /// stray sample is one that names any other app, including the target bringing itself forward.
  ///
  /// `front` reads only the app in front. It runs before `prepare`, so a field click that raises
  /// the target can't become the baseline's front app; the rest of the baseline stays after it.
  /// If `prepare` or `act` throws, `recover` gets that front app before the error is rethrown,
  /// so a failed action gets the same guarded front-app restore as a successful one.
  ///
  /// `quietThumbnail` can reuse the target's filter for the pre-input burst without
  /// repeating accessibility reads. A failed capture leaves the visual check unavailable.
  ///
  /// `envelope` (ApexDriver Live only) supplies the recent stream frames. When it holds at least one
  /// frame on the same grid as the baseline, the per-pixel range of those frames replaces the baseline
  /// and quiet one-shot captures as the reference, and no probe is taken. If the range says
  /// too much moves on its own (`Envelope.maxMovingShare`) the pixels are treated as unavailable
  /// ("couldn't check"). `streamAfter(t)` then yields the newest stream frame captured after clock
  /// reading `t`, so after-samples need no one-shot capture; no such frame within the budget
  /// means the window did not repaint. With `envelope` nil or unusable, everything below behaves
  /// exactly as without it.
  ///
  /// `dispatch` is a clock read taken at the caller's own last check, so it can be earlier than the
  /// first event by the whole pointer move. `dispatched` is the instant the first event really went,
  /// recorded inside `act` at the key, mouse-down or first wheel event; it is the stamp used. A frame
  /// at or before it was captured before anything was sent, so it can never count as the effect: a
  /// hover repaint between the baseline and the event is not the action. Each confirming sample must
  /// also use a *newer* frame than the last one spent, so polling one cached frame twice can no
  /// longer satisfy the two-sample rule.
  public static func run(targetPID: Int32, background: Bool = false, validate: () throws -> Void, focus: () throws -> Void,
    front: (() -> (pid: Int32?, name: String))? = nil,
    prepare: () throws -> Void, observe: () -> ActionView, quietThumbnail: (() -> [UInt8]?)? = nil,
    act: () throws -> Void, dispatch: () throws -> Double? = { nil }, dispatched: (() -> Double?)? = nil,
    wait: (Double) -> Void, now: () -> Double,
    recover: ((pid: Int32?, name: String)?) -> Void = { _ in },
    envelope: (() -> ChangeEvidence.Envelope?)? = nil,
    streamAfter: ((Double) -> ChangeEvidence.Frame?)? = nil,
    settled: ((ActionView, ActionView) -> Bool)? = nil) throws
    -> (before: ActionView, after: ActionView, strayFront: ActionView?) {
    try validate()
    try focus()
    let original = front?()
    var before: ActionView
    var quietReference: ChangeEvidence.Envelope.Reference?
    var ambient = [Bool]()
    var reference: ChangeEvidence.Envelope.Reference?
    var actStamp = 0.0
    do {
      try prepare()
      before = observe()
      if let original { before.frontPID = original.pid; before.frontName = original.name }
      if let env = envelope?(), let newest = env.frames.last, let ref = env.reference(now: now()),
        before.pixels.map({ $0.count == ref.pixelCount }) ?? true {
        // The stream's own recent range is the reference: no second quiet sample.
        reference = ref
        before.pixels = ref.tooBusy ? nil : newest.pixels
      } else if let warmup = before.pixels {
        // Discard the first thumbnail. Stagger capture starts so a periodic blink
        // can't hide in a matching pair. Capture time counts toward each deadline.
        var quiet = ChangeEvidence.Envelope()
        let offsets = [0.0, 0.07, 0.155, 0.25]
        let start = now()
        for offset in offsets {
          let remaining = start + offset - now()
          if remaining > 0 { wait(remaining) }
          let shot: [UInt8]?
          if let quietThumbnail { shot = quietThumbnail() } else { shot = observe().pixels }
          guard let pixels = shot, pixels.count == warmup.count else { break }
          quiet.add(pixels, at: now())
        }
        // A missing or resized capture leaves too little evidence to rule out a blink.
        if quiet.frameCount == offsets.count, let ref = quiet.reference(), !ref.tooBusy {
          quietReference = ref
          ambient = ChangeEvidence.ambientMask(ref.low, ref.high)
          before.pixels = quiet.frames.last?.pixels
        } else {
          before.pixels = nil
        }
      }
      // The clock reading is only a floor. The caller's own stamp is taken inside `act`, at the
      // actual key, mouse-down or first wheel event, after the pointer move: a frame captured
      // during the hover repaint is not the act's effect, and a returned reading (taken before the
      // move) can never stand in for it (review of 805f34df).
      if reference != nil { actStamp = try dispatch() ?? now() }
      try act()
      if reference != nil, let dispatched {
        // A missing stamp or one from preparation cannot prove the input time. In either case
        // accept only samples displayed after the act returned.
        if let stamp = dispatched(), stamp >= actStamp { actStamp = stamp }
        else { actStamp = now() }
      }
    } catch {
      // A field click can raise the target and the typing then fail: put the front right,
      // then hand back the original error unchanged.
      recover(original)
      throw error
    }
    let until = now() + 1
    wait(0.25)
    var after = observe()
    // Envelope mode: the pixels `after` carries are the newest stream frame seen after the input
    // (the baseline's own newest frame until one arrives, so "no repaint" reads as unchanged).
    var shown = before.pixels
    func adopt() {
      guard reference != nil else { return }
      if before.pixels == nil { after.pixels = nil }  // too busy to judge
      else if streamAfter != nil { after.pixels = shown }
    }
    adopt()
    func stray(_ view: ActionView) -> Bool { isStray(view, targetPID: targetPID, background: background, before: before) }
    var strayFront = stray(after) ? after : nil
    // Pages and menus can take a moment to react. Accessibility evidence is believed at once; a
    // pixel-only change must hold in two samples at least 150 ms apart, so the first sample alone
    // can never say "changed". Only "nothing changed yet" is worth waiting out.
    var persistence = ChangeEvidence.Persistence()
    // The capture time of the last stream frame judged: the same frame handed back again is not a second sample.
    var lastFrame = -Double.infinity
    // One clock read per sample at most: the same reading stamps a pixel hit and ends the budget check.
    var stamp: Double?
    func clock() -> Double { if let stamp { return stamp }; let t = now(); stamp = t; return t }
    func sample() -> Bool? {  // nil: undecided, keep waiting
      // `settled`: the caller's own end state (typing: exactly the expected text). Until it holds, an AX change is
      // only progress, so a field still taking the keys is waited out, not judged half-typed.
      if axChanged(before, after) { return settled.map { $0(before, after) ? true : nil } ?? true }
      if let reference {
        guard before.pixels != nil else { return false }  // too busy to judge: stop waiting
        if let streamAfter {
          // A window that has not repainted since the input has nothing new to show: keep waiting
          // (the budget ends it as "no visible change"). The newest frame is the window's current look.
          // Each frame counts once, stamped with its own capture time (primitive review of 9b2760b5: one cached
          // frame looked up twice got two polling times and passed as two samples).
          guard let frame = streamAfter(actStamp), frame.time > actStamp, frame.time > lastFrame else { return nil }
          lastFrame = frame.time
          shown = frame.pixels
          adopt()
          guard let b = after.pixels else { return false }
          let hit = reference.differs(b)
          persistence.add(hit: hit, at: hit ? frame.time : 0)
          return persistence.confirmed ? true : nil
        }
        guard let b = after.pixels else { return false }
        let hit = reference.differs(b)
        persistence.add(hit: hit, at: hit ? clock() : 0)
        return persistence.confirmed ? true : nil
      }
      guard let quietReference, let b = after.pixels else { return false }  // can't tell: stop waiting
      let stableTitle = background && before.titleLabel == after.titleLabel ? before.titleLabel?.pixels : nil
      let hit = ChangeEvidence.pixelsDiffer(quietReference, b, mask: ambient, ignoring: stableTitle)
      persistence.add(hit: hit, at: hit ? clock() : 0)
      return persistence.confirmed ? true : nil
    }
    var verdict = sample()
    while verdict == nil, clock() < until {
      wait(0.2)
      after = observe()
      adopt()
      stamp = nil
      if strayFront == nil, stray(after) { strayFront = after }
      verdict = sample()
    }
    if before.pixels != nil, after.pixels != nil {
      after.pixelsConfirmed = persistence.confirmed
    }
    return (before, after, strayFront)
  }
  /// The app that should be in front after the action: the target for foreground delivery, the
  /// person's own front app for background delivery. nil when macOS couldn't name it beforehand.
  public static func expectedFront(targetPID: Int32, background: Bool, before: ActionView) -> Int32? {
    background ? before.frontPID : targetPID
  }
  /// Which app to hand the front back to after a background action, or nil to leave it alone.
  /// Only the target pulling itself forward is undone. Any other app in front may be the person's
  /// own switch (to Mail, say), and taking that away from them is worse than the stray tab.
  /// `liveFront` must be read immediately before activating, not taken from the action's last
  /// sample: the person may have switched apps while that sample's screenshot was being captured.
  public static func restoreTo(targetPID: Int32, original: Int32?, liveFront: Int32?) -> Int32? {
    guard let original, original != targetPID, liveFront == targetPID else { return nil }
    return original
  }
  /// The whole restore: read the front app live, activate the original only if the target is
  /// still the one in front, then report what macOS says is in front once it settled.
  /// `activate` returns false when the original app is gone. nil means nothing was attempted.
  /// `tookOver` is true when the person used the target during the action (such as clicking into
  /// Brave and typing while the agent typed there). Then the target in front is their choice and stays.
  public static func restore(targetPID: Int32, original: Int32?, originalName: String, liveFront: () -> Int32?,
    tookOver: () -> Bool = { false }, targetName: String = "the app",
    activate: (Int32) -> Bool, settled: (Int32) -> (pid: Int32?, name: String)) -> String? {
    guard let pid = restoreTo(targetPID: targetPID, original: original, liveFront: liveFront()) else { return nil }
    if tookOver() { return "front_app_kept: the person used \(targetName) during this action, so it was left in front." }
    guard activate(pid) else { return nil }
    let now = settled(pid)
    return restoreNote(original: pid, originalName: originalName, nowFront: now.pid, nowName: now.name)
  }
  /// The reply line after trying to restore, from what macOS says is in front once it settled.
  public static func restoreNote(original: Int32, originalName: String, nowFront: Int32?, nowName: String) -> String {
    if nowFront == original { return "front_app_restored: \(originalName) was put back in front." }
    let now = nowFront == nil ? "the app in front couldn't be determined" : "\(nowName.isEmpty ? "another app" : nowName) is in front"
    return "front_app_not_restored: tried to put \(originalName) back in front, but \(now)."
  }
  /// A sample that identified the wrong app in front. An unidentified front app is never a switch.
  public static func isStray(_ view: ActionView, targetPID: Int32, background: Bool, before: ActionView) -> Bool {
    guard let front = view.frontPID else { return false }
    if let expected = expectedFront(targetPID: targetPID, background: background, before: before) { return front != expected }
    // Background with no known starting app: only the target taking the front is known to be wrong.
    return front == targetPID
  }
  /// Adds the thumbnail to an accessibility view. Pixels always come from the action's target
  /// window; a dialog holding focus is a separate signal (`windowID`), never the one photographed.
  public static func observe(_ view: ActionView, targetWindowID: UInt32, thumbnail: (UInt32) -> [UInt8]?) -> ActionView {
    var view = view
    view.pixels = thumbnail(targetWindowID)
    return view
  }
  /// The thumbnail window: the exact window the view observed, never just the app's first one.
  public static func thumbnailWindow<W>(_ windows: [W], windowID: UInt32, pid: Int32,
    id: (W) -> UInt32, owner: (W) -> Int32?) -> W? {
    windows.first { id($0) == windowID && owner($0) == pid }
  }
  public static let textRoles: Set<String> = ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"]
  /// A blinking caret or antialiasing jitter is not a change; a scrolled page or new text is.
  public static func pixelsDiffer(_ a: [UInt8], _ b: [UInt8]) -> Bool { ChangeEvidence.pixelsDiffer(a, b) }
  /// Window, focus, value or selection changed: evidence that needs no screenshot.
  public static func axChanged(_ before: ActionView, _ after: ActionView) -> Bool {
    // Accessibility.view is deadline-limited. Losing a field (or getting it back)
    // cannot establish an effect. Leave those cases to the visual check.
    func differs<T: Equatable>(_ a: T?, _ b: T?) -> Bool {
      guard let a, let b else { return false }
      return a != b
    }
    // Failed title/role reads become empty strings and a failed window list becomes [].
    return differs(before.windowID, after.windowID)
      || (!before.windowTitle.isEmpty && !after.windowTitle.isEmpty && before.windowTitle != after.windowTitle)
      || (before.windowCount > 0 && after.windowCount > 0 && before.windowCount != after.windowCount)
      || differs(before.focusedElement, after.focusedElement)
      || (!before.focusedRole.isEmpty && !after.focusedRole.isEmpty && before.focusedRole != after.focusedRole)
      || differs(before.focusedValue, after.focusedValue)
      || differs(before.selection, after.selection)
  }
  /// true: something changed. false: nothing did. nil: the accessibility view matched and
  /// there was no thumbnail to compare, so this can't tell.
  public static func changed(_ before: ActionView, _ after: ActionView) -> Bool? {
    if axChanged(before, after) { return true }
    guard let a = before.pixels, let b = after.pixels else { return nil }
    // A view `run` judged carries its two-sample verdict; a bare pair falls back to one comparison.
    return after.pixelsConfirmed ?? pixelsDiffer(a, b)
  }
  /// What kind of input an act was, for `confirmed`.
  public enum EffectKind { case text, key, click, scroll }

  /// Whether the act's OWN effect is seen, from the target's own accessibility state only. Typing: the field it went
  /// into holds exactly the text `typed` at the selection leaves there (`typedExactly`). A key: the focused field's
  /// value changed in place. A click: the acted element's own signature changed. A key or click may also open a new
  /// window of the app (focus on another window and one more window than before). Another app in front at any sample
  /// makes it unknown (nil).
  ///
  /// Pixels never verify (primitive review of the 9b2760b5 candidate: a hover's highlight, a resize, or another
  /// focused window passed as a click's or scroll's effect). A held pixel change leaves it unknown; still pixels with
  /// no accessibility change at all is "no visible change" (false). A scroll is verified only by its own scroll bar.
  public static func confirmed(_ kind: EffectKind, before: ActionView, after: ActionView, strayFront: ActionView?,
    typed: String? = nil) -> Bool? {
    if strayFront != nil { return nil }
    let own: Bool
    switch kind {
    case .text: own = typed.map { typedExactly(before, after, typed: $0) } ?? false
    // A key with a known character must leave exactly that character (primitive review of 0a262acf: an unrelated
    // draft replacing the field counted as the minus key's edit). Other keys: the focused value changed in place.
    case .key: own = typed.map { typedExactly(before, after, typed: $0) } ?? (valueChangedInPlace(before, after) || newWindow(before, after))
    case .click: own = targetChanged(before.targetState, after.targetState) || newWindow(before, after)
    // A scroll: the scrolled area's own scroll bar moved the requested way. No scroll bar, no proof.
    case .scroll: own = scrolled(before, after)
    }
    if own { return true }
    guard before.pixels != nil, after.pixels != nil, let held = after.pixelsConfirmed else { return nil }
    return held || axChanged(before, after) ? nil : false
  }

  /// The clicked element itself changed: some attribute read both times reads differently. Every attribute must have
  /// read the same way both times (a value both times, or none both times): a read that failed on one side only is no
  /// evidence, so it never verifies (primitive review of the 0a262acf candidate: a lost title or value read as a
  /// change of the flattened signature).
  public static func targetChanged(_ before: [String?]?, _ after: [String?]?) -> Bool {
    guard let before, let after, !before.isEmpty, before.count == after.count,
      zip(before, after).allSatisfy({ ($0 == nil) == ($1 == nil) }) else { return false }
    return zip(before, after).contains { a, b in
      guard let a, let b else { return false }
      return !a.utf16.elementsEqual(b.utf16)
    }
  }

  /// The scrolled area's scroll bar moved the requested way (`targetScroll` is signed so that way is larger).
  public static func scrolled(_ before: ActionView, _ after: ActionView) -> Bool {
    guard let a = before.targetScroll, let b = after.targetScroll, a.isFinite, b.isFinite else { return false }
    return b > a + 0.0001
  }

  /// Focus moved to another window of the app and the app has one more window than before: the act opened it. Focus
  /// moving between windows that were already there is not an act's effect.
  public static func newWindow(_ before: ActionView, _ after: ActionView) -> Bool {
    guard let a = before.windowID, let b = after.windowID, a != b else { return false }
    return before.windowCount > 0 && after.windowCount > before.windowCount
  }

  /// The focused element is the same one before and after, in the same window, and its value changed: typing or a
  /// key landed in that field.
  public static func valueChangedInPlace(_ before: ActionView, _ after: ActionView) -> Bool {
    guard before.focusedElement != nil, before.focusedElement == after.focusedElement else { return false }
    if let a = before.windowID, let b = after.windowID, a != b { return false }
    guard let a = before.focusedValue, let b = after.focusedValue else { return false }
    return a != b
  }

  /// What the field holds once `typed` replaces the selection `before` read in it, in UTF-16 units; nil when the
  /// field's text or selection couldn't be read, or the selection doesn't fit the text.
  public static func expectedText(_ before: ActionView, typing typed: String) -> [UInt16]? {
    guard let text = before.focusedText, let sel = before.selection, sel.count == 2 else { return nil }
    let units = Array(text.utf16)
    let (start, length) = (sel[0], sel[1])
    guard start >= 0, length >= 0, start <= units.count, length <= units.count - start else { return nil }
    return Array(units[..<start]) + Array(typed.utf16) + Array(units[(start + length)...])
  }

  /// Typing landed whole and only where it was aimed (primitive review of the 9b2760b5 candidate: a field that took
  /// "hel" of "hello", or other text, counted as typed): the same focused field in the same window, holding exactly
  /// the text before it with `typed` in place of the selection, compared unit by unit.
  /// Typing that would leave the field exactly as it was (the same text typed over its own selection) proves nothing:
  /// a dropped input looks the same (primitive review of the ab9f59fb candidate: the ignored edit armed a Return), so
  /// it is never confirmed, as `ApexDriver.replace` refuses a field that already matches.
  public static func typedExactly(_ before: ActionView, _ after: ActionView, typed: String) -> Bool {
    guard before.focusedElement != nil, before.focusedElement == after.focusedElement,
      let a = before.windowID, a == after.windowID, let was = before.focusedText,
      let expected = expectedText(before, typing: typed), !was.utf16.elementsEqual(expected),
      let now = after.focusedText else { return false }
    return now.utf16.elementsEqual(expected)
  }

  /// Lines to add to an action's reply. Empty when the action visibly worked in the target.
  /// `strayFront` is a sample that saw another app in front even if `after` no longer does.
  public static func note(action: String, target: String, targetPID: Int32, before: ActionView, after: ActionView,
    strayFront: ActionView? = nil, background: Bool = false) -> String {
    var lines = [String]()
    func name(_ view: ActionView) -> String {
      view.frontPID == targetPID ? target : (view.frontName.isEmpty ? "another app" : view.frontName)
    }
    let expected = expectedFront(targetPID: targetPID, background: background, before: before)
    let expectedName = background ? (before.frontName.isEmpty ? "the app you were using" : before.frontName) : target
    if isStray(after, targetPID: targetPID, background: background, before: before) {
      if background {
        lines.append("front_app_changed: \(name(after)) came to the front during this \(action), although the input was sent in the background. "
          + (after.frontPID == targetPID ? "\(target) brought itself forward." : "\(target) may have opened something that runs as a separate app."))
      } else {
        lines.append("front_app_changed: \(name(after)) is now in front, not \(target). The input may have gone to \(name(after)), or \(target) opened something that runs as a separate app.")
      }
    } else if let stray = strayFront, isStray(stray, targetPID: targetPID, background: background, before: before) {
      let tail = background ? "" : " The input may have gone to \(name(stray))."
      if let expected, after.frontPID == expected {
        lines.append("front_app_changed: \(name(stray)) briefly came to the front during this \(action); \(expectedName) is in front again.\(tail)")
      } else {
        lines.append("front_app_changed: \(name(stray)) came to the front during this \(action), and the app in front now couldn't be determined.\(tail)")
      }
    }
    switch changed(before, after) {
    case .some(false):
      var line = "no_visible_change: \(target)'s window looked the same afterwards, so this \(action) may not have reached anything."
      if action == "typing", !textRoles.contains(before.focusedRole) { line += " No text field had focus; click one first." }
      lines.append(line)
    case .none:
      lines.append("change_not_checked: no screenshot was possible (Screen Recording off?) and the window's text didn't change.")
    case .some(true): break
    }
    return lines.map { "\n" + $0 }.joined()
  }
}
