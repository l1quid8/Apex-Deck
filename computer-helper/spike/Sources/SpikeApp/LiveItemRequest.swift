#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import SpikeCore

/// One user-authored leaf. Neither file URLs, paths nor row indexes
/// cross the bridge. Do not allow Swift to normalize two different names.
struct LiveItemRequest: Equatable {
  enum Action: String { case select, openFolder = "open_folder" }
  let action: Action
  let name: [UInt16]

  init?(_ raw: Any?) {
    guard let obj = raw as? [String:Any], obj.count == 2,
      let operation = obj["action"] as? String, let action = Action(rawValue:operation),
      let text = obj["name"] as? String, Self.leaf(text),
      text.utf16.count <= 100, LivePolicy.fieldValueOK(text), LivePolicy.typeTextOK(text),
      text.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.contains($0) || " ._-()".unicodeScalars.contains($0) })
    else { return nil }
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
