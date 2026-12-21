#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// A root page and the results of a single submission. Only this process
/// sees the full addresses and the native tab inventory.
struct LiveHomeSubmission {
  typealias Page = LiveWebProof.Page
  let view: UInt64
  let results: Page
  let units: [UInt16]
  let issued: TimeInterval

  static func root(_ page: Page) -> Bool {
    page.address.utf8.elementsEqual(("https://" + page.host + "/").utf8)
  }

  init?(view: UInt64, proof: LiveWebProof, value: String, results: Page, now: TimeInterval) {
    guard view > 0, now.isFinite, now > 0, Self.root(proof.origin),
      proof.target == nil, let query = proof.query, !query.isEmpty, query.utf16.count <= 120,
      LiveText.clean(query).utf16.elementsEqual(query.utf16),
      proof.result(results,heading:nil,query:value) == .results else { return nil }
    self.view = view
    self.results = results
    self.units = Array(query.utf16)
    self.issued = now
  }

  func matches(view: UInt64, page: Page, value: [UInt16]?, now: TimeInterval) -> Bool {
    self.view == view && page.revision == results.revision && now >= issued && now - issued < 30
      && results.address.utf8.elementsEqual(page.address.utf8) && value == units
  }
}

/// Keep pre-existing results and a blank home form disjoint. Neither
/// source may be inferred from the absence of evidence for the other.
enum LiveQuerySource {
  typealias Form = LiveSearchForm<AXUIElement>
  typealias Results = LiveSearchResults<AXUIElement>
  case results(Results)
  case home(Form,LiveTabChrome)

  var form: Form {
    switch self {
    case .home(let form,_): return form
    case .results(let rows): return rows.form
    }
  }
  var tab: LiveTabChrome? {
    if case .home(_,let chrome) = self { return chrome }
    return nil
  }

  func matches(_ other: Self) -> Bool {
    switch (self,other) {
    case (.home(let form,let chrome),.home(let current,let next)):
      return form == current && chrome.sameInventory(next)
    case (.results(let rows),.results(let next)): return rows == next
    default: return false
    }
  }

  func holds(_ doc: LiveWebView.Document, in t: WindowTarget, focusedFrame: CGRect?) -> Bool {
    let owner = t.app.processIdentifier
    switch self {
    case .results(let rows):
      return rows.holds(in:doc,owner:owner,focusedFrame:focusedFrame) && rows.queryCurrent(owner:owner)
    case .home(let form,let chrome):
      return form.field.exact.value == [] && Self.homeHolds(form,chrome:chrome,document:doc,in:t,focusedFrame:focusedFrame)
    }
  }

  static func homeHolds(_ form: Form, chrome: LiveTabChrome, document doc: LiveWebView.Document,
    in t: WindowTarget, focusedFrame: CGRect? = nil) -> Bool {
    let owner = t.app.processIdentifier
    guard LiveHomeSubmission.root(doc.page),
      chrome.selectedReady(owner:owner,window:t.window),
      form.stillOwned(in:doc.area), pid(doc.area) == owner else { return false }
    for control in [form.field,form.button] {
      let element = control.handle
      let frame = element == form.field.handle ? focusedFrame ?? control.frame : control.frame
      guard pid(element) == owner, LiveWebView.topDocument(element,is:doc.area),
        rect(element) == frame, actions(element) == control.actions else { return false }
      let live = LiveHelperBackend.liveRead(element)
      guard live.readable, !live.secure, live.exact == control.exact else { return false }
    }
    return LiveWebView.address(doc.area)?.absoluteString.utf8.elementsEqual(doc.page.address.utf8) == true
      && attr(doc.area,"AXLoaded") as? Bool == true
  }
}

struct LiveQueryEdit {
  typealias Form = LiveQuerySource.Form
  let source: LiveQuerySource
  let form: Form
  let selection: NSRange
  let original: LiveEditedResults<AXUIElement>?

  init?(source: LiveQuerySource, form: Form, frame: CGRect, query: String, selection: NSRange) {
    switch source {
    case .results(let before):
      guard let prior = LiveEditedResults(before:before,form:form,frame:frame,query:query,selection:selection)
      else { return nil }
      original = prior
    case .home(let before,_):
      guard before.field.exact.value == [], form.follows(before,query:query), form.field.frame == frame,
        selection == NSRange(location:query.utf16.count,length:0) else { return nil }
      original = nil
    }
    self.source = source
    self.form = form
    self.selection = selection
  }

  func matches(form fresh: Form, query: String, selection caret: NSRange,
    rows: (Form) -> LiveQuerySource.Results?) -> Bool {
    if let original {
      return original.matches(rows(original.before.form),form:fresh,query:query,selection:caret)
    }
    return source.tab != nil && form == fresh && form.field.exact.value == Array(query.utf16) && caret == selection
  }

  func holds(_ doc: LiveWebView.Document, in t: WindowTarget) -> Bool {
    if let original {
      return original.before.holds(in:doc,owner:t.app.processIdentifier,edited:original)
        && original.before.queryCurrent(owner:t.app.processIdentifier)
    }
    guard let chrome = source.tab else { return false }
    return LiveQuerySource.homeHolds(form,chrome:chrome,document:doc,in:t)
  }

  func current(in t: WindowTarget) -> Bool {
    switch source {
    case .results(let before): return original != nil && before.queryCurrent(owner:t.app.processIdentifier)
    case .home(_,let chrome): return chrome.selectedReady(owner:t.app.processIdentifier,window:t.window)
    }
  }
}
#endif
