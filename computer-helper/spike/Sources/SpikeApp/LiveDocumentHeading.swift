#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// What a person calls a document in words, either the name of its file without
/// the extension or its first line. A "headed" document only goes by its first line.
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

  /// Only the focused document can be pinned. LiveDocumentWindow asks the same
  /// of every other open one, since words that fit two documents choose neither.
  func focusedName(_ address: [UInt8]?, text: String?) -> LiveDocumentName? {
    guard let text, let name = LiveDocumentName(focusedDocument:address,heading:self),
      fits(String(decoding:name.units,as:UTF16.self),text:text) else { return nil }
    return name
  }

  // One character past the name is enough to tell a longer line apart,
  // and another document can be far bigger than one that gets edited.
  func fits(_ file: String, text: String) -> Bool {
    (named && matches((file as NSString).deletingPathExtension[...]))
      || matches(text.prefix(ascii.count+1).prefix { !$0.isNewline })
  }

  private func matches(_ line: Substring) -> Bool {
    line.utf8.count == ascii.count && zip(line.utf8,ascii).allSatisfy { byte,expected in
      ((65...90).contains(byte) ? byte+32 : byte) == expected
    }
  }
}
#endif
