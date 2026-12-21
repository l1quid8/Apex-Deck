#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// One literal last path component, kept in the spelling the person supplied.
/// No path, resolver, or implicit extension crosses the wire.
struct LiveDocumentName: Equatable {
  let units: [UInt16]
  init?(_ raw: Any?) {
    guard let name = raw as? String, (1...100).contains(name.utf16.count),
      !name.hasPrefix("."), !name.hasSuffix("."), !name.contains(".."),
      !name.hasPrefix(" "), !name.hasSuffix(" "),
      name.unicodeScalars.contains(where: { $0.properties.isAlphabetic || $0.properties.numericType != nil }),
      name.unicodeScalars.allSatisfy({ $0.properties.isAlphabetic || $0.properties.numericType != nil
        || " ._-()".unicodeScalars.contains($0) }) else { return nil }
    units = Array(name.utf16)
  }
}

/// Host-owned, whole-request operations. No range, shortcut, filename or
/// field reference is supplied by a model. Compare literals as UTF-16,
/// since Swift String equality also accepts different encodings of a glyph.
struct LiveDocumentOperation: Equatable {
  enum Kind: String {
    case newLine = "new_line", focus, append, replace, select, undo, save
    case lineAfter = "line_after", insertAfter = "insert_after", fillBlank = "fill_blank"
  }
  var menu: LiveDocumentMenu.Command? {
    switch kind {
    case .undo: return .undo
    case .save: return .save
    default: return nil
    }
  }
  let kind: Kind
  private(set) var name: LiveDocumentName?
  /// Part of the operation's synthesized equality for both reads and dispatch.
  /// Never a search string, selection candidate, or fallback insertion.
  private(set) var expected: [UInt16]?
  let find: [UInt16]
  let text: [UInt16]
  let ordinal: Int

  init?(_ raw: Any?) {
    guard let fields = raw as? [String:Any], let name = fields["kind"] as? String,
      let kind = Kind(rawValue:name) else { return nil }
    func literal(_ key: String) -> [UInt16]? {
      guard let s = fields[key] as? String, LivePolicy.fieldValueOK(s), LivePolicy.typeTextOK(s),
        !s.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty else { return nil }
      return Array(s.utf16)
    }
    self.kind = kind
    switch kind {
    case .lineAfter, .insertAfter:
      guard fields.count == 3, let expected = literal("expected"), expected.count <= 100,
        let text = literal("text"), text.count <= 100 else { return nil }
      self.expected = expected
      self.find = []
      self.text = text
      self.ordinal = 0
    case .fillBlank:
      guard fields.count == 2, let text = literal("text"), text.count <= 100 else { return nil }
      self.expected = []
      self.find = []
      self.text = text
      self.ordinal = 0
    case .focus:
      guard fields.count == 2, let name = LiveDocumentName(fields["name"]) else { return nil }
      self.name = name
      self.find = []
      self.text = []
      self.ordinal = 0
    case .append:
      guard fields.count == 3, let name = LiveDocumentName(fields["name"]),
        let text = literal("text") else { return nil }
      self.name = name
      self.find = []
      self.text = text
      self.ordinal = 0
    case .undo, .save:
      guard fields.count == 1 else { return nil }
      self.find = []
      self.text = []
      self.ordinal = 0
    case .newLine:
      guard fields.count == 2, let text = literal("text") else { return nil }
      self.find = []
      self.text = text
      self.ordinal = 0
    case .replace:
      guard fields.count == 3, let find = literal("find"), let text = literal("text"), find != text else { return nil }
      self.find = find
      self.text = text
      self.ordinal = 1
    case .select:
      guard fields.count == 3, let find = literal("find"), let n = fields["ordinal"] as? NSNumber,
        CFGetTypeID(n) == CFNumberGetTypeID(), !CFNumberIsFloatType(n),
        let index = Int(n.stringValue), (1...100).contains(index) else { return nil }
      self.find = find
      self.text = []
      self.ordinal = index
    }
  }

  /// Deliberately bounded. Never normalize the file or split a grapheme.
  /// An overlapping match gives two plausible ways of counting occurrences.
  func resolve(value: String, selection: NSRange) -> LiveDocumentPlan? {
    guard menu == nil, kind != .focus, selection.length == 0, value.utf16.count <= 8192,
      LiveFocusedEdit.validSelection(selection,in:value) else { return nil }
    let units = Array(value.utf16)
    let range: NSRange, insert: [UInt16]
    if let expected {
      // Exact whole buffer and collapsed end caret. Never derive a writable
      // range from a substring or choose a first match in a longer file.
      guard units == expected, selection.location == units.count else { return nil }
      range = selection
      insert = kind == .lineAfter ? [0x0A] + text : text
    } else if kind == .append {
      range = NSRange(location:units.count,length:0)
      insert = text
    } else if kind == .newLine {
      guard !units.isEmpty, selection.location == units.count,
        value.last?.isNewline == false else { return nil }
      let separators = Set(value.filter(\.isNewline))
      guard separators.count <= 1, separators.isSubset(of:["\n","\r\n"]) else { return nil }
      let separator = String(separators.first ?? "\n")
      insert = Array(separator.utf16) + text
      range = selection
    } else {
      guard units.count >= find.count else { return nil }
      var ranges = [NSRange]()
      for start in 0...(units.count - find.count) where units[start] == find[0] {
        let candidate = NSRange(location:start,length:find.count)
        guard units[start..<NSMaxRange(candidate)].elementsEqual(find) else { continue }
        guard ranges.last.map({ NSMaxRange($0) <= start }) ?? true else { return nil }
        if ranges.count < ordinal, !LiveFocusedEdit.validSelection(candidate,in:value) { return nil }
        ranges.append(candidate)
        if kind == .replace && ranges.count > 1 { return nil }
      }
      guard ranges.count >= ordinal else { return nil }
      range = ranges[ordinal-1]
      insert = text
    }
    if kind == .select {
      return LiveDocumentPlan(range:range,replacement:nil,result:value,caret:range)
    }
    var changed = units
    changed.replaceSubrange(range.location..<NSMaxRange(range),with:insert)
    let result = String(decoding:changed,as:UTF16.self)
    let caret = NSRange(location:range.location+insert.count,length:0)
    guard result.utf16.elementsEqual(changed), LiveFocusedEdit.validSelection(caret,in:result),
      LiveFocusedEdit.validSelection(NSRange(location:range.location,length:0),in:result) else { return nil }
    return LiveDocumentPlan(range:range,replacement:String(decoding:insert,as:UTF16.self),result:result,
      caret:caret,moveToEnd:kind == .append && range != selection)
  }
}

/// AX may have applied an edit even when the client times out. Mark the
/// attempt before crossing the process boundary, including when selecting.
final class LiveDocumentAttempt {
  private(set) var sent = false

  func set(gate: () throws -> Void, invoke: () -> AXError) throws {
    try gate()
    sent = true
    guard invoke() == .success else { throw Refusal("write_failed") }
    try gate()
  }
}

struct LiveDocumentPlan {
  let range: NSRange
  let replacement: String?
  let result: String
  let caret: NSRange
  var moveToEnd = false

  /// A single attempt. Selection itself is an effect. In particular, a
  /// cancellation after selecting must leave the range alone and stop.
  func apply(check: (NSRange) throws -> Void, select: (NSRange) throws -> Void,
    write: (String) throws -> Void, verify: (String,NSRange) throws -> Bool) throws -> Bool {
    if range.length > 0 || moveToEnd { try select(range) }
    // Selection-only requests must prove that nothing else changed too.
    try check(range)
    if let replacement { try write(replacement) }
    return try verify(result,caret)
  }
}
#endif
