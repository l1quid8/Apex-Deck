import Foundation

// Strict decoder for the one-proposal-per-decision contract (swarm spec §3.1, C1).
// Model output is data: no repair, no fence stripping, no partial acceptance.
// The Rust twin is `apex_core::computer_live`; both must accept/reject the same documents.

public struct LiveProposalError: Error, Equatable, CustomStringConvertible {
  /// One of: malformed_json duplicate_key unknown_verb unknown_key missing_key bad_value
  /// too_large multiple_proposals incomplete cancelled stale
  public let code: String
  public init(_ code: String) { self.code = code }
  public var description: String { code }
}

public struct LiveProposal: Equatable {
  public enum Target: Equatable {
    case ref(String)
    case crop([Int])   // x, y, w, h
    case at([Int])     // x, y
  }
  public enum Verb: Equatable {
    case inspect(Target)
    case point(Target)
    case click(ref: String)
    /// A click on a pixel of the screenshot the model was shown (x, y in image pixels).
    case clickAt([Int])
    /// What a double-click on a listed item does. The Host's own step.
    case openItem(ref: String)
    case scroll(ref: String, direction: String, steps: Int)
    case scrollAt([Int], direction: String, steps: Int)
    case replaceField(ref: String, value: String)
    /// Insert text at the caret without replacing anything. `ref` (optional) is focused first.
    case typeText(ref: String?, value: String)
    /// type_text that first clicks a screenshot pixel, which must land in an editable field.
    case typeTextAt([Int], value: String)
    /// A key or shortcut; `keys` always passes `LiveKeys.isCombo`.
    case pressKey(keys: String)
    case wait(predicate: String, ref: String?, seconds: Int)
    case ask(reason: String, candidates: [String])
    case finish(refs: [String])
    case stop(reason: String)
  }
  public let view: UInt64
  public let verb: Verb
  /// Display-only, untrusted. Dropped (not an error) when it reads as code-like text.
  public let note: String?

  public static let maxBytes = 4096
  public static let maxDepth = 3

  public static func decode(_ data: Data) throws -> LiveProposal {
    guard data.count <= maxBytes else { throw LiveProposalError("too_large") }
    guard let text = String(data: data, encoding: .utf8) else { throw LiveProposalError("malformed_json") }
    var parser = StrictJSON(Array(text.utf8))
    let root = try parser.parseDocument()
    guard case .object(let pairs) = root else { throw LiveProposalError("bad_value") }
    return try build(pairs)
  }

  public static func isRef(_ s: String) -> Bool { matches(s, prefix: "e", maxDigits: 4) }
  public static func isValueHandle(_ s: String) -> Bool { matches(s, prefix: "v", maxDigits: 3) }
  private static func matches(_ s: String, prefix: Character, maxDigits: Int) -> Bool {
    var it = s.utf8.makeIterator()
    guard it.next() == prefix.asciiValue else { return false }
    let digits = Array(s.utf8.dropFirst())
    guard (1...maxDigits).contains(digits.count), digits[0] != 0x30,
      digits.allSatisfy({ (0x30...0x39).contains($0) }) else { return false }
    return true
  }

  // MARK: building

  private static func build(_ pairs: [(String, StrictJSON.Value)]) throws -> LiveProposal {
    var dict: [String: StrictJSON.Value] = [:]
    for (k, v) in pairs { dict[k] = v }   // duplicates already rejected by the tokenizer
    guard let verbValue = dict["verb"] else { throw LiveProposalError("missing_key") }
    guard case .string(let verb) = verbValue else { throw LiveProposalError("bad_value") }
    // required / optional keys beyond verb, view, note
    let required: Set<String>, optional: Set<String>
    switch verb {
    case "inspect": (required, optional) = ([], ["ref", "crop"])
    case "point": (required, optional) = ([], ["ref", "at"])
    case "click": (required, optional) = ([], ["ref", "at"])
    case "open_item": (required, optional) = (["ref"], [])
    case "scroll": (required, optional) = (["direction", "steps"], ["ref", "at"])
    case "replace_field": (required, optional) = (["ref", "value"], [])
    case "type_text": (required, optional) = (["value"], ["ref", "at"])
    case "press_key": (required, optional) = (["keys"], [])
    case "wait": (required, optional) = (["predicate", "seconds"], ["ref"])
    case "ask": (required, optional) = (["reason", "candidates"], [])
    case "finish": (required, optional) = (["refs"], [])
    case "stop": (required, optional) = (["reason"], [])
    default: throw LiveProposalError("unknown_verb")
    }
    let allowed = required.union(optional).union(["verb", "view", "note"])
    guard Set(dict.keys).isSubset(of: allowed) else { throw LiveProposalError("unknown_key") }
    guard dict["view"] != nil, required.isSubset(of: Set(dict.keys)) else { throw LiveProposalError("missing_key") }

    let view = try uint(dict["view"]!)
    guard view >= 1 else { throw LiveProposalError("bad_value") }

    func ref(_ key: String) throws -> String {
      guard let v = dict[key], case .string(let s) = v, isRef(s) else { throw LiveProposalError("bad_value") }
      return s
    }
    func refs(_ key: String, max: Int) throws -> [String] {
      guard let v = dict[key], case .array(let items) = v, items.count <= max else { throw LiveProposalError("bad_value") }
      return try items.map {
        guard case .string(let s) = $0, isRef(s) else { throw LiveProposalError("bad_value") }
        return s
      }
    }
    func oneOf(_ key: String, _ set: [String]) throws -> String {
      guard let v = dict[key], case .string(let s) = v, set.contains(s) else { throw LiveProposalError("bad_value") }
      return s
    }
    func ints(_ key: String, count: Int) throws -> [Int] {
      guard let v = dict[key], case .array(let items) = v, items.count == count else { throw LiveProposalError("bad_value") }
      return try items.map {
        let n = try uint($0)
        guard n <= UInt64(Int32.max) else { throw LiveProposalError("bad_value") }
        return Int(n)
      }
    }
    func bounded(_ key: String, _ range: ClosedRange<Int>) throws -> Int {
      let n = try uint(dict[key]!)
      guard n <= UInt64(Int32.max), range.contains(Int(n)) else { throw LiveProposalError("bad_value") }
      return Int(n)
    }
    func target(_ second: String) throws -> Target {
      let hasRef = dict["ref"] != nil, hasOther = dict[second] != nil
      if hasRef && hasOther { throw LiveProposalError("bad_value") }
      if !hasRef && !hasOther { throw LiveProposalError("missing_key") }
      if hasRef { return .ref(try ref("ref")) }
      if second == "crop" {
        let c = try ints("crop", count: 4)
        guard c[2] >= 1, c[3] >= 1 else { throw LiveProposalError("bad_value") }
        return .crop(c)
      }
      return .at(try ints("at", count: 2))
    }

    let v: Verb
    switch verb {
    case "inspect": v = .inspect(try target("crop"))
    case "point": v = .point(try target("at"))
    case "click":
      switch try target("at") {
      case .ref(let r): v = .click(ref: r)
      case .at(let a): v = .clickAt(a)
      case .crop: throw LiveProposalError("bad_value")
      }
    case "open_item": v = .openItem(ref: try ref("ref"))
    case "scroll":
      let spot = try target("at")
      let direction = try oneOf("direction", ["up", "down"]), steps = try bounded("steps", 1...100)
      switch spot {
      case .ref(let r): v = .scroll(ref: r, direction: direction, steps: steps)
      case .at(let a): v = .scrollAt(a, direction: direction, steps: steps)
      case .crop: throw LiveProposalError("bad_value")
      }
    case "replace_field":
      guard case .string(let h) = dict["value"]!, isValueHandle(h) else { throw LiveProposalError("bad_value") }
      v = .replaceField(ref: try ref("ref"), value: h)
    case "type_text":
      guard case .string(let h) = dict["value"]!, isValueHandle(h) else { throw LiveProposalError("bad_value") }
      if dict["ref"] != nil && dict["at"] != nil { throw LiveProposalError("bad_value") }
      if dict["at"] != nil {
        v = .typeTextAt(try ints("at", count: 2), value: h)
      } else {
        v = .typeText(ref: dict["ref"] == nil ? nil : try ref("ref"), value: h)
      }
    case "press_key":
      guard case .string(let k) = dict["keys"]!, LiveKeys.isCombo(k) else { throw LiveProposalError("bad_value") }
      v = .pressKey(keys: k)
    case "wait":
      let p = try oneOf("predicate", ["window_changed", "element_appears", "element_enabled", "value_changed"])
      let r: String? = dict["ref"] == nil ? nil : try ref("ref")
      // ref is required for the last three and meaningless for window_changed.
      if p == "window_changed" ? r != nil : r == nil { throw LiveProposalError(r == nil ? "missing_key" : "bad_value") }
      v = .wait(predicate: p, ref: r, seconds: try bounded("seconds", 1...10))
    case "ask":
      v = .ask(reason: try oneOf("reason", ["ambiguous_target", "target_missing", "needs_value", "other"]),
        candidates: try refs("candidates", max: 5))
    case "finish": v = .finish(refs: try refs("refs", max: 10))
    default: v = .stop(reason: try oneOf("reason", ["goal_impossible", "unsafe", "user_requested", "other"]))
    }

    var note: String?
    if let n = dict["note"] {
      guard case .string(let s) = n, (1...120).contains(s.count),
        !s.unicodeScalars.contains(where: { $0.value < 32 || (127...159).contains($0.value) })
      else { throw LiveProposalError("bad_value") }
      note = hasCodeyText(s) ? nil : s
    }
    return LiveProposal(view: view, verb: v, note: note)
  }

  private static func uint(_ v: StrictJSON.Value) throws -> UInt64 {
    guard case .number(let raw) = v, !raw.isEmpty, raw.utf8.allSatisfy({ (0x30...0x39).contains($0) }),
      let n = UInt64(raw) else { throw LiveProposalError("bad_value") }   // floats, negatives, exponents, overflow
    return n
  }

  /// Same rules as the app's `ShelfMessage.hasCodeyText` (apex-driver): plain sentences only.
  public static func hasCodeyText(_ text: String) -> Bool {
    let range = NSRange(text.startIndex..., in: text)
    return codeyPatterns.contains { $0.firstMatch(in: text, range: range) != nil }
  }
  private static let codeyPatterns: [NSRegularExpression] = [
    #"\d\s?(?:px|pt)\b"#, #"\d+\s?[×x]\s?\d+"#, #"\b\d{1,3}\s*,\s*\d{1,3}\b"#,
    #"\b[XY]\s?\d"#, #"\b[xy]\s*="#, #"#[0-9A-Fa-f]{3,8}\b"#,
    #"\b\d+(?:\.\d+)?\s?(?:%|deg\b)"#, #"\b\d+\.\d+\b"#, #"\b[0-9a-f]{8,}\b"#,
  ].map { try! NSRegularExpression(pattern: $0) }
}

/// The fixed key vocabulary of `press_key` (Rust twin: `apex_core::computer_live::is_key_combo`).
/// Lowercase, `+`-joined, modifiers first, no repeats; quit and force-quit are never allowed.
public enum LiveKeys {
  public static let modifiers = ["cmd", "shift", "option", "ctrl", "fn"]
  /// Wire name -> the name `Policy.key` (the UCU `press_key` vocabulary) understands.
  static let names: [String: String] = [
    "return": "Return", "tab": "Tab", "escape": "Escape", "space": "Space", "delete": "Backspace",
    "forwarddelete": "Delete", "up": "Up", "down": "Down", "left": "Left", "right": "Right", "home": "Home",
    "end": "End", "pageup": "PageUp", "pagedown": "PageDown", "minus": "Minus", "equal": "Equal",
    "leftbracket": "LeftBracket", "rightbracket": "RightBracket", "backslash": "Backslash",
    "semicolon": "Semicolon", "quote": "Quote", "comma": "Comma", "period": "Period", "slash": "Slash",
    "grave": "Grave", "f1": "F1", "f2": "F2", "f3": "F3", "f4": "F4", "f5": "F5", "f6": "F6", "f7": "F7",
    "f8": "F8", "f9": "F9", "f10": "F10", "f11": "F11", "f12": "F12",
  ]
  private static let modifierNames = ["cmd": "Cmd", "shift": "Shift", "option": "Alt", "ctrl": "Control", "fn": "Fn"]

  /// The UCU key name (`Cmd-Shift-N`) for a valid combo, nil for anything else.
  public static func ucuName(_ keys: String) -> String? {
    let parts = keys.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
    guard let key = parts.last, parts.count <= modifiers.count + 1, parts.dropLast().count == Set(parts.dropLast()).count else { return nil }
    var out = [String]()
    for m in parts.dropLast() {
      guard let name = modifierNames[m] else { return nil }
      out.append(name)
    }
    if let name = names[key] {
      out.append(name)
    } else if key.utf8.count == 1, let c = key.utf8.first, (0x61...0x7A).contains(c) || (0x30...0x39).contains(c) {
      out.append(key.uppercased())
    } else { return nil }
    let mods = Set(parts.dropLast())
    if key == "q" && mods.contains("cmd") { return nil }
    if key == "escape" && mods.contains("cmd") && mods.contains("option") { return nil }
    return out.joined(separator: "-")
  }
  public static func isCombo(_ keys: String) -> Bool { ucuName(keys) != nil }

  /// The character a key with no modifier types on a US layout, or nil (a modifier, a non-character key, or a
  /// combo). Only what a key types this way can be proven as its edit; another layout's character never matches,
  /// so it is unconfirmed, never mistaken.
  public static func typedCharacter(_ keys: String) -> String? {
    guard !keys.contains("+"), isCombo(keys) else { return nil }
    let named: [String: String] = [
      "space": " ", "minus": "-", "equal": "=", "leftbracket": "[", "rightbracket": "]", "backslash": "\\",
      "semicolon": ";", "quote": "'", "comma": ",", "period": ".", "slash": "/", "grave": "`",
    ]
    if let c = named[keys] { return c }
    guard keys.utf8.count == 1, let c = keys.utf8.first, (0x61...0x7A).contains(c) || (0x30...0x39).contains(c) else { return nil }
    return keys
  }
}

/// Minimal strict JSON reader: objects keep order and reject duplicate keys (after unescaping),
/// nesting is capped, numbers stay as raw text for the caller to classify.
struct StrictJSON {
  indirect enum Value {
    case object([(String, Value)])
    case array([Value])
    case string(String)
    case number(String)
    case bool(Bool)
    case null
  }

  private let b: [UInt8]
  private var i = 0
  init(_ bytes: [UInt8]) { b = bytes }

  private func fail(_ code: String = "malformed_json") -> LiveProposalError { LiveProposalError(code) }
  private var atEnd: Bool { i >= b.count }

  private mutating func skipWS() {
    while i < b.count, b[i] == 0x20 || b[i] == 0x09 || b[i] == 0x0A || b[i] == 0x0D { i += 1 }
  }

  mutating func parseDocument() throws -> Value {
    skipWS()
    if atEnd { throw fail("incomplete") }
    let v = try parseValue(depth: 1)
    skipWS()
    if atEnd { return v }
    // A second JSON value: the model emitted more than one proposal.
    throw fail(b[i] == UInt8(ascii: "{") ? "multiple_proposals" : "malformed_json")
  }

  private mutating func parseValue(depth: Int) throws -> Value {
    skipWS()
    guard !atEnd else { throw fail("incomplete") }
    switch b[i] {
    case UInt8(ascii: "{"):
      guard depth <= LiveProposal.maxDepth else { throw fail("bad_value") }
      return try parseObject(depth: depth)
    case UInt8(ascii: "["):
      guard depth <= LiveProposal.maxDepth else { throw fail("bad_value") }
      return try parseArray(depth: depth)
    case UInt8(ascii: "\""): return .string(try parseString())
    case UInt8(ascii: "t"): try literal("true"); return .bool(true)
    case UInt8(ascii: "f"): try literal("false"); return .bool(false)
    case UInt8(ascii: "n"): try literal("null"); return .null
    case UInt8(ascii: "-"), UInt8(ascii: "0")...UInt8(ascii: "9"): return .number(try parseNumber())
    default: throw fail()
    }
  }

  private mutating func literal(_ word: String) throws {
    let w = Array(word.utf8)
    for (n, c) in w.enumerated() {
      guard i + n < b.count else { throw fail("incomplete") }
      guard b[i + n] == c else { throw fail() }
    }
    i += w.count
  }

  private mutating func parseNumber() throws -> String {
    let start = i
    func digits(_ s: inout StrictJSON) -> Int {
      let from = s.i
      while s.i < s.b.count, (0x30...0x39).contains(s.b[s.i]) { s.i += 1 }
      return s.i - from
    }
    if b[i] == UInt8(ascii: "-") { i += 1 }
    guard !atEnd else { throw fail("incomplete") }
    if b[i] == UInt8(ascii: "0") {
      i += 1
      if !atEnd, (0x30...0x39).contains(b[i]) { throw fail() }   // leading zero
    } else if digits(&self) == 0 { throw fail() }
    if !atEnd, b[i] == UInt8(ascii: ".") {
      i += 1
      guard digits(&self) > 0 else { throw fail(atEnd ? "incomplete" : "malformed_json") }
    }
    if !atEnd, b[i] == UInt8(ascii: "e") || b[i] == UInt8(ascii: "E") {
      i += 1
      if !atEnd, b[i] == UInt8(ascii: "+") || b[i] == UInt8(ascii: "-") { i += 1 }
      guard digits(&self) > 0 else { throw fail(atEnd ? "incomplete" : "malformed_json") }
    }
    return String(decoding: b[start..<i], as: UTF8.self)
  }

  private mutating func hex4() throws -> UInt32 {
    guard i + 4 <= b.count else { throw fail("incomplete") }
    var n: UInt32 = 0
    for _ in 0..<4 {
      let c = b[i]
      let d: UInt32
      switch c {
      case 0x30...0x39: d = UInt32(c - 0x30)
      case 0x41...0x46: d = UInt32(c - 0x41 + 10)
      case 0x61...0x66: d = UInt32(c - 0x61 + 10)
      default: throw fail()
      }
      n = n << 4 | d
      i += 1
    }
    return n
  }

  private mutating func parseString() throws -> String {
    i += 1   // opening quote
    var out = [UInt8]()
    while true {
      guard !atEnd else { throw fail("incomplete") }
      let c = b[i]
      if c == UInt8(ascii: "\"") { i += 1; break }
      if c < 0x20 { throw fail() }
      if c != UInt8(ascii: "\\") { out.append(c); i += 1; continue }
      i += 1
      guard !atEnd else { throw fail("incomplete") }
      let e = b[i]; i += 1
      switch e {
      case UInt8(ascii: "\""): out.append(0x22)
      case UInt8(ascii: "\\"): out.append(0x5C)
      case UInt8(ascii: "/"): out.append(0x2F)
      case UInt8(ascii: "b"): out.append(0x08)
      case UInt8(ascii: "f"): out.append(0x0C)
      case UInt8(ascii: "n"): out.append(0x0A)
      case UInt8(ascii: "r"): out.append(0x0D)
      case UInt8(ascii: "t"): out.append(0x09)
      case UInt8(ascii: "u"):
        var scalar = try hex4()
        if (0xD800...0xDBFF).contains(scalar) {
          guard i + 1 < b.count, b[i] == UInt8(ascii: "\\"), b[i + 1] == UInt8(ascii: "u") else { throw fail() }
          i += 2
          let low = try hex4()
          guard (0xDC00...0xDFFF).contains(low) else { throw fail() }
          scalar = 0x10000 + ((scalar - 0xD800) << 10) + (low - 0xDC00)
        } else if (0xDC00...0xDFFF).contains(scalar) { throw fail() }
        guard let u = Unicode.Scalar(scalar) else { throw fail() }
        out.append(contentsOf: Array(String(Character(u)).utf8))
      default: throw fail()
      }
    }
    return String(decoding: out, as: UTF8.self)
  }

  private mutating func parseArray(depth: Int) throws -> Value {
    i += 1
    var items = [Value]()
    skipWS()
    guard !atEnd else { throw fail("incomplete") }
    if b[i] == UInt8(ascii: "]") { i += 1; return .array(items) }
    while true {
      items.append(try parseValue(depth: depth + 1))
      skipWS()
      guard !atEnd else { throw fail("incomplete") }
      if b[i] == UInt8(ascii: ",") { i += 1; continue }
      if b[i] == UInt8(ascii: "]") { i += 1; return .array(items) }
      throw fail()
    }
  }

  private mutating func parseObject(depth: Int) throws -> Value {
    i += 1
    var pairs = [(String, Value)]()
    var seen = Set<String>()
    skipWS()
    guard !atEnd else { throw fail("incomplete") }
    if b[i] == UInt8(ascii: "}") { i += 1; return .object(pairs) }
    while true {
      skipWS()
      guard !atEnd else { throw fail("incomplete") }
      guard b[i] == UInt8(ascii: "\"") else { throw fail() }
      let key = try parseString()
      guard seen.insert(key).inserted else { throw fail("duplicate_key") }
      skipWS()
      guard !atEnd else { throw fail("incomplete") }
      guard b[i] == UInt8(ascii: ":") else { throw fail() }
      i += 1
      pairs.append((key, try parseValue(depth: depth + 1)))
      skipWS()
      guard !atEnd else { throw fail("incomplete") }
      if b[i] == UInt8(ascii: ",") { i += 1; continue }
      if b[i] == UInt8(ascii: "}") { i += 1; return .object(pairs) }
      throw fail()
    }
  }
}

// MARK: - Binding and receipt (§3.1)

public struct LiveBinding: Equatable {
  public enum Owner: Equatable {
    case driverSession(session: String)
    case threadTurn(turnToken: String)
  }
  public let owner: Owner
  public let planningGeneration: UInt64
  public let intentRevision: UInt64
  public let view: UInt64
  public let actionID: String

  public init(owner: Owner, planningGeneration: UInt64, intentRevision: UInt64, view: UInt64, actionID: String) {
    self.owner = owner; self.planningGeneration = planningGeneration
    self.intentRevision = intentRevision; self.view = view; self.actionID = actionID
  }

  public static func isLowerHex(_ s: String, count: Int) -> Bool {
    s.utf8.count == count && s.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x66).contains($0) }
  }

  /// Host-owned JSON. Same strictness as proposals: exact keys, no duplicates, unsigned integers.
  public static func decode(_ data: Data) throws -> LiveBinding {
    guard data.count <= LiveProposal.maxBytes, let text = String(data: data, encoding: .utf8) else {
      throw LiveProposalError("bad_value")
    }
    var parser = StrictJSON(Array(text.utf8))
    guard case .object(let pairs) = try parser.parseDocument() else { throw LiveProposalError("bad_value") }
    var d: [String: StrictJSON.Value] = [:]
    for (k, v) in pairs { d[k] = v }
    guard Set(d.keys) == ["owner", "planning_generation", "intent_revision", "view", "action_id"] else {
      throw LiveProposalError(d.keys.allSatisfy({ ["owner", "planning_generation", "intent_revision", "view", "action_id"].contains($0) }) ? "missing_key" : "unknown_key")
    }
    func num(_ k: String) throws -> UInt64 {
      guard case .number(let raw) = d[k]!, raw.utf8.allSatisfy({ (0x30...0x39).contains($0) }), let n = UInt64(raw) else {
        throw LiveProposalError("bad_value")
      }
      return n
    }
    guard case .string(let id) = d["action_id"]!, isLowerHex(id, count: 32),
      case .object(let o) = d["owner"]!, o.count == 2,
      let kind = o.first(where: { $0.0 == "kind" }), case .string(let kindName) = kind.1 else {
      throw LiveProposalError("bad_value")
    }
    let owner: Owner
    switch kindName {
    case "driver_session":
      guard let s = o.first(where: { $0.0 == "session" }), case .string(let session) = s.1,
        isLowerHex(session, count: 64) else { throw LiveProposalError("bad_value") }
      owner = .driverSession(session: session)
    case "thread_turn":
      guard let t = o.first(where: { $0.0 == "turn_token" }), case .string(let token) = t.1, !token.isEmpty else {
        throw LiveProposalError("bad_value")
      }
      owner = .threadTurn(turnToken: token)
    default: throw LiveProposalError("bad_value")
    }
    return LiveBinding(owner: owner, planningGeneration: try num("planning_generation"),
      intentRevision: try num("intent_revision"), view: try num("view"), actionID: id)
  }
}

public struct LiveReceipt: Equatable {
  public enum Status: String { case verified, noVisibleChange = "no_visible_change", notChecked = "not_checked", uncertain, refused, stale }
  public let actionID: String
  public let view: UInt64
  public let status: Status
  public let effects: Int
  public let detail: String
  public let nextView: UInt64?

  public init(actionID: String, view: UInt64, status: Status, effects: Int, detail: String, nextView: UInt64? = nil) {
    precondition(effects == 0 || effects == 1)
    self.actionID = actionID; self.view = view; self.status = status
    self.effects = effects; self.detail = detail; self.nextView = nextView
  }

  /// Refusal and stale never carry an effect.
  public static func refused(_ binding: LiveBinding, detail: String, stale: Bool = false) -> LiveReceipt {
    LiveReceipt(actionID: binding.actionID, view: binding.view, status: stale ? .stale : .refused, effects: 0, detail: detail)
  }

  public var json: [String: Any] {
    ["action_id": actionID, "view": view, "status": status.rawValue, "effects": effects,
     "detail": detail, "next_view": nextView.map { $0 as Any } ?? NSNull()]
  }
}
