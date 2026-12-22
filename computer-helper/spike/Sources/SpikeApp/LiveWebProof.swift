#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// These addresses live only in the helper, for one observed view. No
/// address, page text, query or digest is part of the action receipt.
struct LiveWebProof {
  enum Outcome { case title, address, results }
  struct Sample {
    let document: LiveWebView.Document
    let window: CGWindowID
    let stamp: LiveCapture.ReadStamp
    let outcome: Outcome

    func followed(by next: Self?) -> Bool {
      guard let next else { return false }
      return window == next.window && outcome == next.outcome && document.matches(next.document)
        && stamp.sameStream(as:next.stamp)
    }
  }
  struct Page: Equatable {
    let address: String
    let host: String
    let path: String
    let revision: UInt32

    init?(_ url: URL?, revision: UInt32?) {
      guard let revision, revision > 0, revision < UInt32.max,
        let url, url.baseURL == nil, url.absoluteString.utf8.count <= 8192,
        let parts = URLComponents(url:url,resolvingAgainstBaseURL:false),
        parts.scheme == "https", parts.user == nil, parts.password == nil,
        parts.port == nil, parts.fragment == nil, let host = parts.host,
        LiveSession.hostName(host) != nil, parts.string == url.absoluteString,
        url.absoluteString.hasPrefix("https://" + host + "/") else { return nil }
      self.address = url.absoluteString
      self.host = host
      self.path = parts.percentEncodedPath
      self.revision = revision
    }

    /// A form-encoded query must name the value exactly once. A duplicated
    /// name or conflicting value could designate different results.
    func contains(_ query: String) -> Bool {
      guard let raw = URLComponents(string:address)?.percentEncodedQuery else { return false }
      func decode(_ token: Substring) -> String? {
        token.replacingOccurrences(of:"+",with:" ").removingPercentEncoding
      }
      var seen = Set<String>(), matches = 0
      for pair in raw.split(separator:"&",omittingEmptySubsequences:false) {
        let fields = pair.split(separator:"=",maxSplits:1,omittingEmptySubsequences:false)
        guard fields.count == 2, let name = decode(fields[0]), !name.isEmpty,
          seen.insert(name).inserted, let value = decode(fields[1]) else { return false }
        if value.utf8.elementsEqual(query.utf8) { matches += 1 }
      }
      return matches == 1
    }
  }

  let origin: Page
  let target: Page?
  let title: String?
  let query: String?

  init?(origin: Page, link: URL?, title: String?) {
    guard let target = Page(link,revision:origin.revision), target.host == origin.host,
      target.address != origin.address else { return nil }
    self.origin = origin
    self.target = target
    self.title = title
    self.query = nil
  }

  init?(origin: Page, query: String) {
    guard !query.isEmpty, !origin.contains(query) else { return nil }
    self.origin = origin
    self.query = query
    self.target = nil
    self.title = nil
  }

  func result(_ page: Page, heading: String?, query: String?) -> Outcome? {
    guard page.host == origin.host, page.revision > origin.revision, page.address != origin.address else { return nil }
    if let target {
      if target.address.utf8.elementsEqual(page.address.utf8) { return .address }
      // Matching content can explain what is visible. It must never be
      // promoted to a verified link, unlock another action or arm Return.
      if target.path == page.path, let title, !title.isEmpty,
        let heading, heading.utf16.elementsEqual(title.utf16) { return .title }
    } else if let expected = self.query, let query,
      expected.utf8.elementsEqual(query.utf8), page.contains(query) { return .results }
    return nil
  }

  func stillAtOrigin(_ page: Page?) -> Bool {
    guard let page else { return false }
    return page == origin && page.address.utf8.elementsEqual(origin.address.utf8)
  }

  func sample(_ document: LiveWebView.Document, window: CGWindowID, stamp: LiveCapture.ReadStamp,
    heading: String?, query: String?) -> Sample? {
    guard window != 0, !document.bounds.isEmpty, !document.bounds.isInfinite,
      let outcome = result(document.page,heading:heading,query:query) else { return nil }
    return Sample(document:document,window:window,stamp:stamp,outcome:outcome)
  }

  /// A generic click can change a label without navigating. Once a
  /// destination has been bound, only its own readback verifies the act.
  func verdict(_ generic: Bool?, outcome: Outcome?) -> Bool? {
    switch outcome {
    case .address: return target != nil ? true : nil
    case .results: return query != nil ? true : nil
    case .title: return nil
    case nil: return generic == false ? false : nil
    }
  }

  /// Read only after one completed press. No polling path can post input.
  static func confirm(open: () -> Bool, read: () -> Sample?,
    now: () -> Double = { ProcessInfo.processInfo.systemUptime },
    wait: (Double) -> Void = { Thread.sleep(forTimeInterval:$0) }) -> Outcome? {
    let limit = now() + 2
    var prior: Sample?
    for _ in 0..<24 {
      guard open(), now() < limit else { return nil }
      let sample = read()
      guard open(), now() < limit else { return nil }
      if let prior { return prior.followed(by:sample) ? prior.outcome : nil }
      prior = sample
      wait(0.09)
    }
    return nil
  }
}

/// The original, visible top-level document and a specific native control.
/// The table is discarded when a new view replaces it or delivery begins.
struct LiveWebView {
  typealias Page = LiveWebProof.Page
  struct Document {
    let area: AXUIElement
    let page: Page
    let bounds: CGRect

    func matches(_ other: Document) -> Bool {
      CFEqual(area,other.area) && bounds == other.bounds && page == other.page
        && page.address.utf8.elementsEqual(other.page.address.utf8)
    }
  }
  let view: UInt64
  let document: Document
  let links: [AXUIElement:LiveWebProof]
  let fields: [AXUIElement:LiveWebField]
  let form: LiveSearchForm<AXUIElement>?

  static func address(_ element: AXUIElement) -> URL? {
    guard let url = attr(element,kAXURLAttribute), CFGetTypeID(url) == CFURLGetTypeID() else { return nil }
    return url as? URL
  }

  static func topDocument(_ e: AXUIElement, is area: AXUIElement) -> Bool {
    var node = e
    for _ in 0..<64 {
      guard let parent = element(node,kAXParentAttribute), let role = string(parent,kAXRoleAttribute) else { return false }
      if role == "AXWebArea" { return CFEqual(parent,area) }
      node = parent
    }
    return false
  }

  /// Titles may sit in a passive layout group inside the link. Apply
  /// the same bounded ancestry test as the final hit check.
  static func belongs(_ text: AXUIElement, to link: AXUIElement) -> Bool {
    LiveHelperBackend.linkHit(link,hit:text,passiveRole:{ node in
      var raw: CFArray?
      guard let role = string(node,kAXRoleAttribute),
        !Policy.protectedRole(role,string(node,kAXSubroleAttribute) ?? ""),
        AXUIElementCopyActionNames(node,&raw) == .success else { return nil }
      return LiveHelperBackend.passiveLinkPart(role:role,actions:raw as? [String])
    },parent:{ element($0,kAXParentAttribute) },same:{CFEqual($0,$1)}) == .exact
  }

  init(view: UInt64, document: Document, nodes: [LiveNode<AXUIElement>], responder: AXUIElement?) {
    self.view = view
    self.document = document
    self.form = LiveSearchForm(nodes,in:document)
    var fields = [AXUIElement:LiveWebField]()
    for input in LiveWebField.candidates(nodes,in:document.bounds) {
      fields[input.handle] = LiveWebField(document:document,target:input,responder:responder,nodes:nodes)
    }
    self.fields = fields
    var bound = [AXUIElement:LiveWebProof]()
    let text = nodes.filter { $0.role == "AXStaticText" && $0.recognized == nil }
    for link in nodes where link.role == "AXLink" && link.enabled && link.recognized == nil {
      guard let frame = link.frame, document.bounds.contains(frame),
        let url = Self.address(link.handle) else { continue }
      let titles: [String] = text.compactMap { item in
        guard let box = item.frame, !box.isEmpty, frame.insetBy(dx:-1,dy:-1).contains(box),
          Self.belongs(item.handle,to:link.handle) else { return nil }
        let title = item.label.isEmpty ? item.value ?? "" : item.label
        guard !title.isEmpty, title.utf16.count <= 256,
          link.label == title || link.label.hasPrefix(title+" ") else { return nil }
        return title
      }
      bound[link.handle] = LiveWebProof(origin:document.page,link:url,title:titles.count == 1 ? titles.first : nil)
    }
    self.links = bound
  }

  /// Re-read the destination, including the query. A changed href is
  /// significant even when the name, bounds and hit target all match.
  func holds(_ control: AXUIElement, proof: LiveWebProof) -> Bool {
    guard let current = Self.address(document.area),
      current.absoluteString.utf8.elementsEqual(document.page.address.utf8),
      attr(document.area,"AXLoaded") as? Bool == true,
      Self.topDocument(control,is:document.area) else { return false }
    guard let target = proof.target else { return proof.query != nil }
    return Self.address(control)?.absoluteString.utf8.elementsEqual(target.address.utf8) == true
  }

  static func visibleHeading(_ title: String, in document: Document, window: AXUIElement,
    nodes: [LiveNode<AXUIElement>]) -> String? {
    func titled(_ element: AXUIElement) -> Bool {
      guard let value = string(element,kAXTitleAttribute) else { return false }
      return value.utf16.elementsEqual(title.utf16)
        || [" - "," — "," | "].contains { value.utf16.starts(with:(title + $0).utf16) }
    }
    let matches = nodes.filter { $0.role == "AXHeading" && $0.recognized == nil && $0.label.utf16.elementsEqual(title.utf16) }
    guard matches.count == 1, let match = matches.first, let box = match.frame,
      !box.isEmpty, document.bounds.contains(box),
      topDocument(match.handle,is:document.area), titled(document.area), titled(window) else { return nil }
    return match.label
  }

  static func visibleQuery(in document: Document, nodes: [LiveNode<AXUIElement>]) -> String? {
    let fields = nodes.filter { $0.role == "AXSearchField"
      || ActionCheck.textRoles.contains($0.role) && $0.label.lowercased() == "search" }
    guard fields.count == 1, let field = fields.first, field.recognized == nil, field.enabled,
      !Policy.protectedRole(field.role,field.subrole), let box = field.frame, !box.isEmpty,
      document.bounds.contains(box), topDocument(field.handle,is:document.area) else { return nil }
    return field.value
  }
}
#endif
