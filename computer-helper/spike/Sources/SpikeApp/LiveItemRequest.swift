#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import SpikeCore

/// One user-authored leaf. Neither file URLs, paths nor row indexes
/// cross the bridge. Do not allow Swift to normalize two different names.
struct LiveItemRequest: Equatable {
  enum Action: String { case select, openFolder = "open_folder", openDocument = "open_document" }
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
      guard obj.count == 2 else { return nil }
      application = nil
    }
    self.action = action
    self.name = Array(text.utf16)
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
