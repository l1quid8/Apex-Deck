#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security
import SpikeCore

/// Window routing evidence for controls already identified by the caller.
/// The strict coordinate path never grants an exception for a covering surface.
enum LiveNativePointer {
  typealias Row = LiveClickAt.WindowRow

  /// An Apple screen-sized surface can be present in CG even when it takes
  /// no mouse events at this point. Require both the actual mouse recipient
  /// and system-wide accessibility hit, bracketing a fresh stacking read.
  static func prove(point: CGPoint, display: CGRect, target: Row, rows: [Row],
    authenticated: (Row) -> Bool, first: ([Row]) -> Row?, recipient: (CGPoint) -> Int?,
    ax: () -> Bool, resample: () -> [Row], onTime: () -> Bool) -> Bool {
    guard display.origin == .zero, !display.isInfinite, display.contains(point),
      target.pid > 0, target.number > 0, target.layer == 0, target.alpha == 1,
      !target.passesThrough, !target.isOverlay, target.frame.contains(point),
      display.contains(target.frame) else { return false }
    let local = CGPoint(x:point.x,y:display.height-point.y)
    func stack(_ list: [Row]) -> [Row]? {
      // 'first' retains the existing full cursor authentication. Only the
      // helper's own registered cursor overlay can otherwise be ignored.
      guard let top = first(list), top.layer == 23, top.number > 0, top.pid > 0,
        top.frame == display, top.alpha == 1, !top.isOverlay, !top.passesThrough,
        top.pid != target.pid, top.number != target.number else { return nil }
      var result = [Row]()
      for row in list where !row.isOverlay && row.frame.contains(point) && row.layer >= 0 && row.alpha != 0 {
        if result.isEmpty && row.layer == Int(CGWindowLevelForKey(.cursorWindow)) { continue }
        if result.isEmpty {
          guard row == top, authenticated(row) else { return nil }
        } else if row == target {
          result.append(row)
          return result
        } else {
          guard result.count == 1, row.passesThrough, row.layer == 20, row.alpha == 1,
            row.frame == display, row.number > 0, row.pid > 0, row.pid != top.pid,
            row.pid != target.pid, row.number != top.number, row.number != target.number,
            authenticated(row) else { return nil }
        }
        result.append(row)
      }
      return nil
    }
    guard onTime(), let before = stack(rows), ax(), onTime(), recipient(local) == target.number,
      let current = stack(resample()), current == before, ax(), onTime(),
      recipient(local) == target.number, onTime() else { return false }
    return true
  }

  private static func systemSurface(_ row: Row) -> Bool {
    let identifier: String, name: String
    switch row.layer {
    case 23: identifier = "com.apple.notificationcenterui"; name = "NotificationCenter"
    case 20: identifier = "com.apple.dock"; name = "Dock"
    default: return false
    }
    var path = [CChar](repeating:0,count:4096)
    let expected = "/System/Library/CoreServices/\(name).app/Contents/MacOS/\(name)"
    var process: SecCode?
    var requirement: SecRequirement?
    let rule = "anchor apple and identifier \"\(identifier)\""
    guard proc_pidpath(row.pid,&path,UInt32(path.count)) > 0, String(cString:path) == expected,
      SecRequirementCreateWithString(rule as CFString,[],&requirement) == errSecSuccess,
      let requirement, SecCodeCopyGuestWithAttributes(nil,[kSecGuestAttributePid:NSNumber(value:row.pid)] as CFDictionary,
        [],&process) == errSecSuccess, let process else { return false }
    return SecCodeCheckValidity(process,[],requirement) == errSecSuccess
  }

  /// A one-shot response slot. A late main-queue read cannot authorize
  /// this or any subsequent action, and the main queue never waits here.
  private final class Reply: @unchecked Sendable {
    let ready = DispatchSemaphore(value:0)
    var number: Int?
    // The background task may compare this retained handle but never mutates it.
    let expected: AXUIElement?
    init(expected: AXUIElement? = nil) { self.expected = expected }
  }

  private static func recipient(at point: CGPoint, until deadline: DispatchTime) -> Int? {
    guard DispatchTime.now() < deadline else { return nil }
    if Thread.isMainThread {
      return NSWindow.windowNumber(at:point,belowWindowWithWindowNumber:0)
    }
    let reply = Reply()
    DispatchQueue.main.async {
      if DispatchTime.now() < deadline {
        reply.number = NSWindow.windowNumber(at:point,belowWindowWithWindowNumber:0)
      }
      reply.ready.signal()
    }
    guard reply.ready.wait(timeout:deadline) == .success, DispatchTime.now() < deadline else { return nil }
    return reply.number
  }

  // Setting a timeout on the system-wide AX object changes it for the
  // entire process. Bound the read without changing that shared setting.
  // A stuck read occupies the only slot and all further calls fail closed.
  private static let axAvailable = DispatchSemaphore(value:1)
  private static func hitWindow(_ point: CGPoint, owner: pid_t, frame: CGRect, until deadline: DispatchTime,
    expected: AXUIElement? = nil) -> Int? {
    guard DispatchTime.now() < deadline, axAvailable.wait(timeout:.now()) == .success else { return nil }
    let reply = Reply(expected:expected)
    DispatchQueue.global(qos:.userInitiated).async {
      defer { axAvailable.signal(); reply.ready.signal() }
      var found: AXUIElement?
      guard DispatchTime.now() < deadline,
        AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(),Float(point.x),Float(point.y),&found) == .success,
        DispatchTime.now() < deadline, let hit = found, pid(hit) == owner,
        reply.expected.map({ CFEqual(hit,$0) }) ?? true,
        let window = element(hit,kAXWindowAttribute), pid(window) == owner,
        let number = windowNumber(window), DispatchTime.now() < deadline, rect(window) == frame,
        DispatchTime.now() < deadline,
        same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),window) else { return }
      reply.number = Int(number)
    }
    guard reply.ready.wait(timeout:deadline) == .success, DispatchTime.now() < deadline else { return nil }
    return reply.number
  }

  struct Permit {
    let number: Int
    let onTime: () -> Bool
    let recipient: () -> Int?

    func holds() -> Bool {
      onTime() && recipient() == number && onTime()
    }
  }

  static func expiry(start: DispatchTime, uptime: Double, outer: Double?) -> DispatchTime {
    guard let outer else { return start + .milliseconds(120) }
    guard outer.isFinite, outer > uptime else { return start }
    return min(start + .milliseconds(120),start + min(outer-uptime,0.120))
  }

  static func owns(_ point: CGPoint, in t: WindowTarget) -> Bool {
    permit(point,in:t) != nil
  }

  /// Both stacking reads must agree around the system-wide AX lookup.
  /// The foreground process alone cannot detect a nonactivating overlay.
  static func strictRecipient(_ proof: Permit, systemHit: () -> Bool) -> Bool {
    proof.holds() && systemHit() && proof.holds()
  }

  static func strictPermit(_ point: CGPoint, in t: WindowTarget, matching element: AXUIElement) -> Permit? {
    let deadline = expiry(start:.now(),uptime:ProcessInfo.processInfo.systemUptime,
      outer:Thread.current.threadDictionary["axDeadline"] as? Double)
    let owner = t.app.processIdentifier
    let proof = Permit(number:Int(t.windowID),onTime:{ DispatchTime.now() < deadline },recipient:{
      guard let top = LiveForeground.owner(at:point), top.pid == owner else { return nil }
      return top.number
    })
    guard strictRecipient(proof, systemHit:{
      hitWindow(point,owner:owner,frame:t.frame,until:deadline,expected:element) == Int(t.windowID)
    }) else { return nil }
    return proof
  }

  static func permit(_ point: CGPoint, in t: WindowTarget) -> Permit? {
    let deadline = expiry(start:.now(),uptime:ProcessInfo.processInfo.systemUptime,
      outer:Thread.current.threadDictionary["axDeadline"] as? Double)
    let rows = Input.windowRows()
    let owner = t.app.processIdentifier
    guard let top = LiveForeground.owner(at:point,rows:rows), DispatchTime.now() < deadline else { return nil }
    if top.pid == owner && top.number == Int(t.windowID) {
      return Permit(number:top.number,onTime:{ DispatchTime.now() < deadline },recipient:{
        guard let current = LiveForeground.owner(at:point), current.pid == owner else { return nil }
        return current.number
      })
    }
    guard top.layer == 23, let launch = t.launch else { return nil }
    let main = CGMainDisplayID()
    let display = CGDisplayBounds(main)
    let target = Row(number:Int(t.windowID),pid:owner,layer:0,alpha:1,frame:t.frame)
    func active() -> Bool {
      var count: UInt32 = 0
      var ids = [CGDirectDisplayID](repeating:0,count:2)
      return DispatchTime.now() < deadline && !t.app.isTerminated && t.app.isActive
        && t.app.launchDate == launch && main == CGMainDisplayID() && display == CGDisplayBounds(main)
        && CGGetDisplaysWithPoint(point,2,&ids,&count) == .success && count == 1 && ids[0] == main
        && DispatchTime.now() < deadline
    }
    guard prove(point:point,display:display,target:target,rows:rows,authenticated:systemSurface,
      first:{ LiveForeground.owner(at:point,rows:$0) },recipient:{ recipient(at:$0,until:deadline) },
      ax:{ active() && hitWindow(point,owner:owner,frame:t.frame,until:deadline) == Int(t.windowID) },
      resample:Input.windowRows,onTime:active) else { return nil }
    let local = CGPoint(x:point.x,y:display.height-point.y)
    return Permit(number:target.number,onTime:active,recipient:{ recipient(at:local,until:deadline) })
  }
}
#endif
