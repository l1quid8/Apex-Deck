import AppKit
import SpikeCore

/// One UCU replacement. A readback proves only the value in the field. It never
/// proves that the app submitted a form or navigated to the intended destination.
struct ApexDriver {
  // Keep background event counts bounded within the eight-second action budget.
  static let maxUTF16Units = 512
  let text: String
  let submit: Bool

  init(_ args: [String: Any]) throws {
    guard Set(args.keys).isSubset(of: ["snapshot", "element", "text", "submit"]),
      let snapshot = args["snapshot"] as? String, !snapshot.isEmpty,
      let number = args["element"] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
      let index = Int(exactly: number.doubleValue), index > 0,
      let text = args["text"] as? String, !text.isEmpty
    else { throw Refusal("invalid_arguments; enter_text requires a numbered field and non-empty text") }
    guard text.utf16.count <= Self.maxUTF16Units else {
      throw Refusal("invalid_arguments; enter_text accepts at most \(Self.maxUTF16Units) UTF-16 units")
    }
    guard text.allSatisfy({ $0.utf16.count <= 16 }), Policy.text(text),
      text.rangeOfCharacter(from: .newlines.union(CharacterSet(charactersIn: "\t"))) == nil
    else { throw Refusal("invalid_arguments; enter_text requires one line without tabs or unsupported characters") }
    self.text = text
    if let raw = args["submit"] {
      guard let value = raw as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else { throw Refusal("invalid_arguments") }
      submit = value.boolValue
    } else { submit = false }
  }

  enum Key: Equatable { case text([UInt16]), enter }
  struct State {
    let value: String
    let selection: NSRange
    func validateDispatch(_ live: State) throws {
      guard matches(live.value, live.selection) else { throw Refusal("field_changed_before_dispatch") }
    }
    func matches(_ expected: String, _ range: NSRange) -> Bool {
      selection == range && value.utf16.elementsEqual(expected.utf16)
    }
  }

  enum Focus { case matched, absent, other }

  /// Only a window that started without app-level focus and stayed that way
  /// can take the single recovery click. Never chase focus after losing it.
  static func acquireFocus(read: () throws -> Focus, request: () throws -> Void,
    recover: () throws -> Void, wait: () -> Void,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime }) throws {
    let initial = try read()
    if initial == .matched { return }
    try request()
    var canRecover = initial == .absent
    func converged() throws -> Bool {
      let deadline = now() + 0.2
      while true {
        switch try read() {
        case .matched: return true
        case .other: canRecover = false
        case .absent: break
        }
        if now() >= deadline { return false }
        wait()
      }
    }
    if try converged() { return }
    guard canRecover else { throw Refusal("field_focus_changed") }
    try recover()
    guard try converged() else { throw Refusal("field_focus_changed") }
  }

  /// Re-read the named control and caret after every wake. Bursts of events
  /// must not use up the settling budget before the renderer updates. `beforeText` may refuse
  /// without sending a key. Once `post` begins the key may have reached the app, even if it throws.
  func replace(original: String, inspect: () throws -> State, beforeText: (State) throws -> Void = { _ in },
    post: (Key, State) throws -> Void,
    wait: () -> Void = { Thread.sleep(forTimeInterval: 0.02) }) throws -> String {
    try edit(original:original,appending:false,inspect:inspect,beforeText:beforeText,post:post,wait:wait)
  }

  /// Only a collapsed end caret, without Return. No selection or focus write.
  func append(original: String, inspect: () throws -> State, post: (Key, State) throws -> Void) throws {
    guard !submit, !original.isEmpty else { throw Refusal("invalid_arguments") }
    _ = try edit(original:original,appending:true,inspect:inspect,beforeText:{ _ in },post:post,
      wait:{ Thread.sleep(forTimeInterval:0.02) })
  }

  private func edit(original: String, appending: Bool, inspect: () throws -> State,
    beforeText: (State) throws -> Void, post: (Key, State) throws -> Void, wait: () -> Void) throws -> String {
    var sent = false
    var remaining = text[...]
    func settle(_ value: String, _ selection: NSRange) throws {
      let deadline = ProcessInfo.processInfo.systemUptime + 0.3
      while true {
        if try inspect().matches(value, selection) { return }
        if ProcessInfo.processInfo.systemUptime >= deadline { break }
        wait()
      }
      throw Refusal(sent ? "field_unverified" : "selection_unverified")
    }
    // A dropped event on an unchanged field is indistinguishable from a
    // successful edit. In particular it must never authorize a Return.
    guard appending || !original.utf16.elementsEqual(text.utf16) else { throw Refusal("field_already_matches; no keys sent") }
    do {
      var expected = original
      var selection = appending ? NSRange(location:original.utf16.count,length:0)
        : NSRange(location:0,length:original.utf16.count)
      while !remaining.isEmpty {
        // Keep grapheme clusters together, with a hard cap on each Unicode event.
        var chunk = ""
        while let next = remaining.first, chunk.utf16.count + next.utf16.count <= 16 {
          chunk.append(next)
          remaining.removeFirst()
        }
        guard !chunk.isEmpty else { throw Refusal("character_too_long") }
        try settle(expected, selection)
        let before = State(value: expected, selection: selection)
        expected = sent || appending ? expected + chunk : chunk
        let key = Key.text(Array(chunk.utf16))
        try beforeText(before)
        sent = true
        try post(key, before)
        selection = NSRange(location: expected.utf16.count, length: 0)
      }
      try settle(expected, selection)
      if submit { try post(.enter, State(value: expected, selection: selection)) }
      let result = submit ? "return=posted submission=unknown; verify the destination or outcome before continuing"
        : "return=not_requested"
      return "method=background_keyboard field=verified \(result)"
    } catch let error as Refusal {
      guard sent else { throw error }
      throw Refusal("\(error.code); delivery=delivery_uncertain; retry=unsafe; read_screen before continuing")
    }
  }
}

extension Accessibility {
  /// A timeout, unsupported attribute or another target must never be
  /// mistaken for Electron explicitly reporting no keyboard destination.
  func entryFocus(root: AXUIElement, window: AXUIElement, field: AXUIElement) -> ApexDriver.Focus {
    func read(_ name: String, _ expected: AXUIElement) -> ApexDriver.Focus {
      var result: CFTypeRef?
      let status = AXUIElementCopyAttributeValue(root, name as CFString, &result)
      if status == .noValue { return .absent }
      guard status == .success, let result, CFEqual(result, expected) else { return .other }
      return .matched
    }
    AXUIElementSetMessagingTimeout(root, 0.1)
    let focusedWindow = read(kAXFocusedWindowAttribute, window)
    let focusedField = read(kAXFocusedUIElementAttribute, field)
    return focusedWindow == focusedField ? focusedWindow : .other
  }

  /// Secure fields have no retained reference. Recheck the live role and full
  /// ancestry as well, since a page can replace or protect a field after a read.
  func entryField(_ target: WindowTarget, _ ref: ElementRef, focused: Bool) throws -> AXUIElement {
    let owner = target.app.processIdentifier
    guard let field = ref.element, ref.ownerPID == owner, pid(field) == owner,
      ref.role == kAXTextFieldRole, string(field, kAXRoleAttribute) == ref.role,
      !ref.frame.isEmpty, target.frame.intersects(ref.frame), rect(field) == ref.frame,
      same(element(field, kAXWindowAttribute), target.window),
      attr(field, kAXEnabledAttribute) as? Bool == true,
      withDeadline(0.5, { safe(field, root: owner) })
    else { throw Refusal("field_not_safe_or_changed; read_screen again") }
    if focused {
      let root = AXUIElementCreateApplication(owner)
      guard same(element(root, kAXFocusedWindowAttribute), target.window),
        same(element(root, kAXFocusedUIElementAttribute), field)
      else { throw Refusal("field_focus_changed") }
    }
    return field
  }
}
