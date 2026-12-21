#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import SpikeCore

/// One user-authored leaf. Neither file URLs, paths nor row indexes
/// cross the bridge. Do not allow Swift to normalize two different names.
struct LiveItemRequest: Equatable {
  enum Action: String {
    case select, openFolder = "open_folder", openDocument = "open_document", createFolder = "create_folder"
  }
  enum Source: String { case folder, similarFiles = "similar_files" }
  private(set) var source: Source?
  private(set) var parent: [UInt16]?
  let action: Action
  let name: [UInt16]
  let application: String?

  init?(_ raw: Any?) {
    guard let obj = raw as? [String:Any],
      let operation = obj["action"] as? String, let action = Action(rawValue:operation),
      let text = obj["name"] as? String, Self.leaf(text),
      text.utf16.count <= 100, LivePolicy.fieldValueOK(text), LivePolicy.typeTextOK(text),
      text.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.contains($0) || " ._-()".unicodeScalars.contains($0) })
    else { return nil }
    if action == .openDocument {
      guard obj.count == 3, let app = obj["application"] as? String,
        app.utf8.count <= 64, app.utf8.first.map({ (65...90).contains($0) || (97...122).contains($0) }) == true,
        app.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }),
        ["txt","text"].contains((text as NSString).pathExtension.lowercased()) else { return nil }
      application = app
    } else {
      if let raw = obj["source"] {
        guard let condition = raw as? String, let source = Source(rawValue:condition) else { return nil }
        switch source {
        case .folder:
          guard obj.count == 4, let parent = obj["parent"] as? String, Self.leaf(parent),
            parent.utf16.count <= 100, LivePolicy.fieldValueOK(parent), LivePolicy.typeTextOK(parent),
            parent.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }) else { return nil }
          self.parent = Array(parent.utf16)
        case .similarFiles:
          guard obj.count == 3, action == .select, Self.filename(Array(text.utf16)) != nil else { return nil }
        }
        self.source = source
      } else if obj.count != 2 { return nil }
      application = nil
    }
    if action == .createFolder {
      guard source == .folder, Self.newFolderName(text) else { return nil }
    }
    self.action = action
    self.name = Array(text.utf16)
  }

  private static func filename(_ units: [UInt16]) -> (stem: String, suffix: [UInt16])? {
    let value = String(decoding:units,as:UTF16.self)
    guard value.utf16.elementsEqual(units), leaf(value), let dot = value.lastIndex(of:".") else { return nil }
    let stem = String(value[..<dot]), ext = value[value.index(after:dot)...]
    guard !stem.isEmpty, !ext.isEmpty, !stem.hasSuffix(" "),
      ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else { return nil }
    return (stem, Array(ext.utf16))
  }

  /// A witness for visible context, never an alternative action target.
  /// Compare raw units on a character boundary, preserving case and form.
  func similar(to other: [UInt16]) -> Bool {
    guard source == .similarFiles, let a = Self.filename(name), let b = Self.filename(other),
      a.suffix == b.suffix, a.stem.utf16.count != b.stem.utf16.count else { return false }
    let (short,long) = a.stem.utf16.count < b.stem.utf16.count ? (a.stem,b.stem) : (b.stem,a.stem)
    return long.prefix(short.count).utf16.elementsEqual(short.utf16)
  }

  static func newFolderName(_ name: String) -> Bool {
    guard leaf(name), name.utf16.count <= 100, !name.contains("  "),
      name.first?.isASCII == true, name.first?.isLetter == true || name.first?.isNumber == true
    else { return false }
    return name.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || " -_".contains($0)) }
  }

  static func leaf(_ text: String) -> Bool {
    !text.isEmpty && text.utf8.count <= 255 && !text.hasPrefix(".") && !text.hasSuffix(".")
      && text == text.trimmingCharacters(in:.whitespacesAndNewlines)
      && !text.contains("..") && !text.contains("…")
      && text.unicodeScalars.allSatisfy {
        !CharacterSet.controlCharacters.contains($0) && !CharacterSet.newlines.contains($0)
          && $0.properties.generalCategory != .format && !"/:\\".unicodeScalars.contains($0)
      }
  }
}
#endif
