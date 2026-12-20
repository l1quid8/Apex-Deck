#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import SpikeCore

/// A Search click depends on the value beside it, even when the button itself
/// hasn't changed during approval. Keep this only for the current native view.
struct LiveSearchBinding {
  let view: UInt64
  let field: String
  let button: String
  let query: String

  init?(_ observation: LiveObservation) {
    let fields = observation.elements.filter {
      $0.role == "AXSearchField" ||
        (["AXTextField", "AXTextArea", "AXComboBox"].contains($0.role) && $0.label.lowercased() == "search")
    }
    let buttons = observation.elements.filter { $0.role == "AXButton" && $0.label.lowercased() == "search" }
    guard observation.withheld == nil, fields.count == 1, buttons.count == 1,
          let input = fields.first, let submit = buttons.first,
          input.enabled, submit.enabled, input.ref != submit.ref,
          let text = input.value, !text.isEmpty else { return nil }
    view = observation.view
    field = input.ref
    button = submit.ref
    query = text
  }

  func check(_ act: LiveAct, view: UInt64, read: (String) throws -> String?) throws {
    guard case .click(let target) = act, target == button else { return }
    guard view == self.view, let value = try read(field), value.utf8.elementsEqual(query.utf8)
    else { throw LiveNotDelivered(code: "search_changed") }
  }
}
#endif
