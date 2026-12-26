#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import NaturalLanguage
import SpikeCore

/// One literal last path component, kept in the spelling the person supplied.
/// No path, resolver, or implicit extension crosses the wire.
struct LiveDocumentName: Equatable {
  let units: [UInt16]
  let windowCount: Int?
  private(set) var heading: LiveDocumentHeading?

  /// Pin the already focused URL, whatever its file is called. The words that
  /// chose it cannot be supplied to a named focus or append from the wire.
  init?(focusedDocument: [UInt8]?, heading: LiveDocumentHeading) {
    guard let bytes = focusedDocument, let raw = String(bytes:bytes,encoding:.utf8),
      let url = URL(string:raw), LiveDocumentWindow.plausible(url),
      url.absoluteString.utf8.elementsEqual(bytes) else { return nil }
    units = Array(url.lastPathComponent.utf16)
    windowCount = nil
    self.heading = heading
  }

  init?(_ raw: Any?, windowCount: Any? = nil) {
    if let windowCount {
      guard let n = LiveInventoryCount.read(windowCount,maximum:12) else { return nil }
      self.windowCount = n
    } else { self.windowCount = nil }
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
    case replaceSelection = "replace_selection"
    /// Named for what it does now. A Host that still sends "replace_line" means a whole line in a document whose file and
    /// first line both have the name, and asked the person about that, so it is refused.
    case replaceLine = "replace_words"
  }
  var menu: LiveDocumentMenu.Command? {
    switch kind {
    case .undo: return .undo
    case .save: return .save
    default: return nil
    }
  }
  let kind: Kind
  private enum SelectedUnit: String { case text, word, sentence }
  private var selectedUnit: SelectedUnit?
  private(set) var name: LiveDocumentName?
  /// Part of the operation's synthesized equality for both reads and dispatch.
  /// Never a search string, selection candidate, or fallback insertion.
  private(set) var expected: [UInt16]?
  // Only an explicitly scoped cursor operation can also target a
  // verified active draft. Older document requests remain file-only.
  private(set) var focusedEditor = false
  private(set) var heading: LiveDocumentHeading?
  var requiresSingleRange: Bool { expected != nil || heading != nil || kind == .replaceSelection || kind == .append }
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
    case .replaceSelection:
      guard fields.count == 3, let raw = fields["unit"] as? String, let unit = SelectedUnit(rawValue:raw),
        let text = literal("text"), text.count <= 100 else { return nil }
      self.selectedUnit = unit
      self.find = []
      self.text = text
      self.ordinal = 0
    case .lineAfter, .insertAfter:
      if fields["scope"] != nil {
        guard kind == .insertAfter, fields["scope"] as? String == "focused_editor" else { return nil }
        self.focusedEditor = true
      }
      guard fields.count == (focusedEditor ? 4 : 3), let expected = literal("expected"), expected.count <= 100,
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
      guard let name = LiveDocumentName(fields["name"],windowCount:fields["window_count"]),
        fields.count == (name.windowCount == nil ? 2:3) else { return nil }
      self.name = name
      self.find = []
      self.text = []
      self.ordinal = 0
    case .append:
      guard let name = LiveDocumentName(fields["name"],windowCount:fields["window_count"]),
        fields.count == (name.windowCount == nil ? 3:4),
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
    case .replace, .replaceLine:
      guard fields.count == (kind == .replaceLine ? 5:3),
        let find = literal("find"), let text = literal("text"), find != text else { return nil }
      if kind == .replaceLine {
        guard let heading = LiveDocumentHeading(fields["heading"],scope:fields["scope"]),
          [find,text].allSatisfy({ units in
            let line = String(decoding:units,as:UTF16.self)
            return units.count <= 100 && !line.contains(where:\.isNewline)
              && line.trimmingCharacters(in:.whitespacesAndNewlines).utf16.elementsEqual(units)
          }) else { return nil }
        self.heading = heading
      }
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

  /// Compare the existing range only. Never expand it or select a nearby
  /// unit. Sentence segmentation includes separator whitespace, so require
  /// the exact span of all its non-whitespace tokens, including punctuation.
  /// Whitespace selected after that span is not part of the sentence.
  private func replaceable(_ selection: NSRange, in value: String) -> NSRange? {
    guard let selectedUnit, selection.length > 0, let range = Range(selection,in:value) else { return nil }
    if selectedUnit == .text { return selection }
    let tagger = NLTagger(tagSchemes:[.tokenType])
    tagger.string = value
    if selectedUnit == .word {
      let (type,word) = tagger.tag(at:range.lowerBound,unit:.word,scheme:.tokenType)
      return type == .word && NSRange(word,in:value) == selection ? selection : nil
    }
    let sentence = tagger.tokenRange(at:range.lowerBound,unit:.sentence)
    guard sentence.lowerBound <= range.lowerBound, range.upperBound <= sentence.upperBound else { return nil }
    var first: String.Index?, last: String.Index?, hasWord = false, valid = true
    tagger.enumerateTags(in:sentence,unit:.word,scheme:.tokenType,options:.omitWhitespace) { tag,token in
      guard let tag, !token.isEmpty, sentence.lowerBound <= token.lowerBound,
        token.upperBound <= sentence.upperBound, last.map({ $0 <= token.lowerBound }) ?? true
      else { valid = false; return false }
      first = first ?? token.lowerBound
      last = token.upperBound
      hasWord = hasWord || tag == .word
      return true
    }
    guard valid, hasWord, let first, let last, first == range.lowerBound, last <= range.upperBound,
      value[last..<range.upperBound].allSatisfy(\.isWhitespace) else { return nil }
    return NSRange(first..<last,in:value)
  }

  /// This extra scope never turns a local file operation into generic
  /// typing. A guarded insert is the only operation allowed on a draft.
  func draftPlan<H>(_ scene: LiveEditScene<H>) -> LiveDocumentPlan? {
    guard focusedEditor, kind == .insertAfter, scene.binding?.state == .draft,
      scene.document == nil, scene.field.focused, scene.field.role == "AXTextArea",
      let value = scene.field.value, let plan = resolve(value:value,selection:scene.selection),
      plan.range == scene.selection, plan.range.length == 0, !plan.moveToEnd, !plan.alreadySelected,
      plan.replacement != nil, LiveFieldBinding.message(plan.result) else { return nil }
    return plan
  }

  private static let wordEdge = try! NSRegularExpression(pattern:"\\b",options:.useUnicodeWordBoundaries)

  /// A mark has a word edge on both sides, so the edges alone would find "C++" in "C++11".
  private static func joined(_ found: NSRange, in value: String) -> Bool {
    guard let range = Range(found,in:value) else { return false }
    func wordy(_ c: Character?) -> Bool { c.map { $0.isLetter || $0.isNumber } ?? false }
    return wordy(value[..<range.lowerBound].last) && !wordy(value[range].first)
      || wordy(value[range.upperBound...].first) && !wordy(value[range].last)
  }

  /// Deliberately bounded. Never normalize the file or split a grapheme.
  /// An overlapping match gives two plausible ways of counting occurrences.
  func resolve(value: String, selection: NSRange) -> LiveDocumentPlan? {
    guard menu == nil, kind != .focus, (kind == .replaceSelection) == (selection.length > 0),
      value.utf16.count <= 8192,
      LiveFocusedEdit.validSelection(selection,in:value) else { return nil }
    let units = Array(value.utf16)
    let range: NSRange, insert: [UInt16]
    if kind == .replaceSelection {
      guard let unit = replaceable(selection,in:value),
        !units[unit.location..<NSMaxRange(unit)].elementsEqual(text) else { return nil }
      // Selecting less than the person did would be a second effect, so
      // the space after a sentence is written back unchanged.
      range = selection
      insert = text + units[NSMaxRange(unit)..<NSMaxRange(selection)]
    } else if let expected {
      // Exact whole buffer. Never derive a writable range from a substring
      // or choose a first match in a longer file. A line below the whole text
      // has one place to go, so the cursor may stand anywhere in it.
      let ended = kind == .lineAfter && (units == expected + [0x0A] || units == expected + [0x0D,0x0A])
      guard ended || units == expected, kind == .lineAfter || selection.location == units.count else { return nil }
      range = NSRange(location:units.count,length:0)
      insert = kind == .lineAfter && !ended ? [0x0A] + text : text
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
      // The same letters inside a longer word are not the words that were asked for.
      let edges = kind == .select ? nil
        : Set(Self.wordEdge.matches(in:value,range:NSRange(location:0,length:units.count)).map(\.range.location))
      var ranges = [NSRange]()
      for start in 0...(units.count - find.count) where units[start] == find[0] {
        let candidate = NSRange(location:start,length:find.count)
        guard units[start..<NSMaxRange(candidate)].elementsEqual(find),
          edges.map({ $0.contains(start) && $0.contains(NSMaxRange(candidate)) && !Self.joined(candidate,in:value) }) ?? true
        else { continue }
        guard ranges.last.map({ NSMaxRange($0) <= start }) ?? true else { return nil }
        if ranges.count < ordinal, !LiveFocusedEdit.validSelection(candidate,in:value) { return nil }
        ranges.append(candidate)
        if kind != .select && ranges.count > 1 { return nil }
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
      caret:caret,moveToEnd:range.length == 0 && range != selection,alreadySelected:kind == .replaceSelection)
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
  var alreadySelected = false

  /// A single attempt. Selection itself is an effect. In particular, a
  /// cancellation after selecting must leave the range alone and stop.
  func apply(check: (NSRange) throws -> Void, select: (NSRange) throws -> Void,
    write: (String) throws -> Void, verify: (String,NSRange) throws -> Bool) throws -> Bool {
    if (range.length > 0 && !alreadySelected) || moveToEnd { try select(range) }
    // Selection-only requests must prove that nothing else changed too.
    try check(range)
    if let replacement { try write(replacement) }
    return try verify(result,caret)
  }
}
#endif
