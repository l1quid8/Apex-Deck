#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security
import SpikeCore

/// Only for native controls whose identity and hit are rechecked by
/// the caller. No pixel, keyboard, wheel, background or capture authority.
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
  private static func hitWindow(_ point: CGPoint, owner: pid_t, until deadline: DispatchTime) -> Int? {
    guard DispatchTime.now() < deadline, axAvailable.wait(timeout:.now()) == .success else { return nil }
    let reply = Reply()
    DispatchQueue.global(qos:.userInitiated).async {
      defer { axAvailable.signal(); reply.ready.signal() }
      var found: AXUIElement?
      guard DispatchTime.now() < deadline,
        AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(),Float(point.x),Float(point.y),&found) == .success,
        DispatchTime.now() < deadline, let hit = found, pid(hit) == owner,
        let window = element(hit,kAXWindowAttribute), pid(window) == owner,
        let number = windowNumber(window) else { return }
      reply.number = Int(number)
    }
    guard reply.ready.wait(timeout:deadline) == .success, DispatchTime.now() < deadline else { return nil }
    return reply.number
  }

  static func owns(_ point: CGPoint, in t: WindowTarget) -> Bool {
    let rows = Input.windowRows()
    let owner = t.app.processIdentifier
    guard let top = LiveForeground.owner(at:point,rows:rows) else { return false }
    if top.pid == owner && top.number == Int(t.windowID) { return true }
    guard top.layer == 23, let launch = t.launch else { return false }
    let deadline = DispatchTime.now() + .milliseconds(120)
    let main = CGMainDisplayID()
    let display = CGDisplayBounds(main)
    let target = Row(number:Int(t.windowID),pid:owner,layer:0,alpha:1,frame:t.frame)
    func active() -> Bool {
      var count: UInt32 = 0
      var ids = [CGDirectDisplayID](repeating:0,count:2)
      return DispatchTime.now() < deadline && !t.app.isTerminated && t.app.isActive
        && t.app.launchDate == launch && main == CGMainDisplayID() && display == CGDisplayBounds(main)
        && CGGetDisplaysWithPoint(point,2,&ids,&count) == .success && count == 1 && ids[0] == main
    }
    return prove(point:point,display:display,target:target,rows:rows,authenticated:systemSurface,
      first:{ LiveForeground.owner(at:point,rows:$0) },recipient:{ recipient(at:$0,until:deadline) },
      ax:{
        guard active(), hitWindow(point,owner:owner,until:deadline) == Int(t.windowID),
          windowNumber(t.window) == t.windowID, rect(t.window) == t.frame,
          same(element(AXUIElementCreateApplication(owner),kAXFocusedWindowAttribute),t.window) else { return false }
        return true
      },resample:Input.windowRows,onTime:active)
  }
}
#endif
