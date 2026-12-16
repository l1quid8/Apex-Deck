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

  /// No repeat on timeouts. Poll only the named control, including the caret,
  /// so an unrelated repaint or another field accepting input cannot count.
  func replace(original: String, inspect: () throws -> State, post: (Key, State) throws -> Void,
    wait: () -> Void = { Thread.sleep(forTimeInterval: 0.02) }) throws -> String {
    var sent = false
    var remaining = text[...]
    func settle(_ value: String, _ selection: NSRange) throws {
      for attempt in 0...15 {
        if try inspect().matches(value, selection) { return }
        if attempt < 15 { wait() }
      }
      throw Refusal(sent ? "field_unverified" : "selection_unverified")
    }
    // A dropped event on an unchanged field is indistinguishable from a
    // successful edit. In particular it must never authorize a Return.
    guard !original.utf16.elementsEqual(text.utf16) else { throw Refusal("field_already_matches; no keys sent") }
    do {
      var expected = original
      var selection = NSRange(location: 0, length: original.utf16.count)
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
        expected = sent ? expected + chunk : chunk
        sent = true
        try post(.text(Array(chunk.utf16)), before)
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
