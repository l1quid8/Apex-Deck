#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import SpikeCore

/// Observe the process transition and the Launch Services completion
/// independently. Neither publishes an app or a document to the Host.
final class LiveItemTransition: @unchecked Sendable {
  enum State { case waiting, arrived, conflict }
  private let lock = NSLock()
  private let source, target: pid_t
  private var submitted = false, transferred = false, failed = false
  private var response: Bool?

  init(source: pid_t, target: pid_t) {
    self.source = source
    self.target = target
  }

  func begin() -> Bool {
    lock.lock(); defer { lock.unlock() }
    guard !submitted, !failed, source > 0, target > 0, source != target else { return false }
    submitted = true
    return true
  }

  func observe(_ pid: pid_t?) -> State {
    lock.lock(); defer { lock.unlock() }
    if submitted && pid == target { transferred = true }
    else if pid != source || transferred { failed = true }
    if failed { return .conflict }
    return transferred && response == true ? .arrived : .waiting
  }

  func complete(matched: Bool) {
    lock.lock(); defer { lock.unlock() }
    if !submitted || !matched || response != nil { failed = true }
    response = matched
  }
}

enum LiveItemOpening {
  typealias Transfer = LiveItemTransfer<LiveItemEditor.Destination>

  static func stillReady(_ file: LiveItemFile, reference: URL,
    editor: () -> Bool, source: () -> Bool, focus: () -> Bool) -> Bool {
    // A live row still names the same inode after an in-place edit.
    // Recheck the grant after both the routing and source queries.
    editor() && source() && file.resolves(reference) && LiveItemFile(file.location) == file
      && editor() && focus()
  }

  /// The only document URL is a system-issued reference created from
  /// the helper's verified row. No default handler or second invocation.
  static func perform(_ transfer: Transfer, editor: LiveItemEditor, request: LiveItemRequest,
    source t: WindowTarget, list: LiveItemReader.List, exempt: [CGRect], ax: Accessibility,
    latch: Latch, id: String, epoch: UInt64, check: () throws -> Void) throws -> Bool {
    #if APEX_DRIVER_PRACTICE
    throw Refusal("target_changed")
    #else
    let owner = t.app.processIdentifier
    let transition = LiveItemTransition(source:owner,target:editor.pid)
    let workspace = NSWorkspace.shared
    let center = workspace.notificationCenter
    let watcher = center.addObserver(forName:NSWorkspace.didActivateApplicationNotification,
      object:nil,queue:nil) { note in
      let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
      _ = transition.observe(app?.processIdentifier)
    }
    defer { center.removeObserver(watcher) }
    func sourceInFront() -> Bool {
      t.app.isActive && !t.app.isTerminated && t.app.launchDate == t.launch
        && workspace.frontmostApplication?.processIdentifier == owner
        && transition.observe(owner) == .waiting
    }
    func state() -> LiveItemTransition.State {
      transition.observe(workspace.frontmostApplication?.processIdentifier)
    }
    func live() throws {
      try check()
      guard state() != .conflict else { throw Refusal("target_changed") }
      try check()
    }
    try live()
    guard !transfer.sent, request.action == .openDocument, let index = list.target(request),
      editor == LiveItemEditor.resolve(request,selection:list.rows[index].location),
      let reference = editor.file.reference(), sourceInFront() else { throw Refusal("target_changed") }
    let configuration = NSWorkspace.OpenConfiguration()
    configuration.activates = true
    configuration.promptsUserIfNeeded = false
    configuration.createsNewApplicationInstance = false
    configuration.allowsRunningApplicationSubstitution = false
    configuration.addsToRecentItems = false
    let field = list.rows[index].field
    let point = CGPoint(x:field.midX,y:field.midY)
    try live()
    guard ax.withDeadline(0.50,{ LiveItemReader.read(t) }) == list,
      editor.valid, editor.empty, sourceInFront() else { throw Refusal("target_changed") }
    try live()
    func fence() throws {
      if transfer.sent { try live(); return }
      guard editor.valid, editor.empty, editor.file.resolves(reference),
        LiveItemFile(editor.file.location) == editor.file else { throw Refusal("target_changed") }
      try live()
      guard let permit = LiveNativePointer.permit(point,in:t) else { throw Refusal("target_changed") }
      try LiveHelperBackend.finalRecipient(permit,id:id,latch:latch,epoch:epoch,open:check,
        front:sourceInFront,source:{
          ax.withDeadline(0.10) {
            stillReady(editor.file,reference:reference,editor:{ editor.live && editor.empty },
              source:{ LiveItemReader.ready(list,request:request,in:t,exempt:exempt) },
              focus:{ LiveItemReader.focusedAndEmpty(list,in:t) })
          }
        },idle:{ Input.idlePointer() })
    }
    let done = try transfer.apply(check:fence,invoke:{
      guard transition.begin() else { return }
      workspace.open([reference],withApplicationAt:editor.installed,configuration:configuration) { app,error in
        transition.complete(matched:error == nil && app?.processIdentifier == editor.pid
          && app?.launchDate == editor.launch && app?.bundleURL == editor.installed
          && app?.bundleIdentifier == editor.bundle)
      }
    },read:{
      switch state() {
      case .conflict: return .conflict
      case .waiting: return .pending
      case .arrived: break
      }
      return ax.withDeadline(0.60) {
        guard let end = Thread.current.threadDictionary["axDeadline"] as? Double, editor.valid,
          editor.file.resolves(reference), LiveItemReader.unchangedAfterOpen(t,original:list) else { return .conflict }
        let proof = editor.destination()
        guard ProcessInfo.processInfo.systemUptime < end, state() == .arrived else { return .conflict }
        return proof
      }
    })
    try live()
    guard done, state() == .arrived else { throw Refusal("target_changed") }
    return true
    #endif
  }
}
#endif
