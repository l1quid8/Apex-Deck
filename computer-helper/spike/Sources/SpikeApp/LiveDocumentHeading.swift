#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// An exact first-line constraint for one complete body-line replacement.
/// No filename, path, search result, selection or partial title can supply it.
struct LiveDocumentHeading: Equatable {
  private let ascii: [UInt8]
  private let named: Bool

  init?(_ raw: Any?, scope: Any?) {
    guard let scope = scope as? String, scope == "heading" || scope == "named",
      let heading = raw as? String, (1...64).contains(heading.utf8.count),
      heading.utf8.allSatisfy({ $0 == 32 || (97...122).contains($0) }),
      !heading.hasPrefix(" "), !heading.hasSuffix(" "), !heading.contains("  ") else { return nil }
    ascii = Array(heading.utf8)
    named = scope == "named"
  }

  // A document described by name needs both a matching file stem and
  // a matching heading. A title alone cannot redirect a named request.
  func focusedName(_ address: [UInt8]?) -> LiveDocumentName? {
    guard let name = LiveDocumentName(focusedDocument:address) else { return nil }
    if named {
      let leaf = String(decoding:name.units,as:UTF16.self)
      let stem = (leaf as NSString).deletingPathExtension
      guard matches(stem[...]) else { return nil }
    }
    return name
  }

  private func matches(_ line: Substring) -> Bool {
    line.utf8.count == ascii.count && zip(line.utf8,ascii).allSatisfy { byte,expected in
      ((65...90).contains(byte) ? byte+32 : byte) == expected
    }
  }

  func permits(_ range: NSRange, in value: String) -> Bool {
    let endings = Set(value.filter(\.isNewline))
    guard endings.count == 1, endings.isSubset(of:["\n","\r\n"]) else { return false }
    let lines = value.split(omittingEmptySubsequences:false,whereSeparator:\.isNewline)
    guard let first = lines.first, matches(first) else { return false }
    var found = false
    for line in lines.dropFirst() {
      let trimmed = line.trimmingCharacters(in:.whitespacesAndNewlines)
      if matches(trimmed[...]) { return false }
      if NSRange(line.startIndex..<line.endIndex,in:value) == range { found = true }
    }
    return found
  }
}
#endif
