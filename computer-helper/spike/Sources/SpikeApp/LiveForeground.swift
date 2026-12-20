#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import Security
import SpikeCore

/// On some displays Core Graphics lists the server's cursor itself as the
/// frontmost window. Do not change general occlusion, background or capture
/// behavior. Only the foreground Driver may look past one authenticated
/// sprite, with the same cursor, owner and underlying window on both reads.
enum LiveForeground {
  typealias Row = LiveClickAt.WindowRow
  private static let level = Int(CGWindowLevelForKey(.cursorWindow))

  static func isCandidate(_ row: Row, at point: CGPoint) -> Bool {
    let f = row.frame
    return row.layer == level && row.number > 0 && row.pid > 0 && row.alpha == 1
      && !row.isOverlay && !row.passesThrough && (8...64).contains(f.size.width)
      && (8...64).contains(f.size.height) && f.contains(point)
  }

  private static func windowServer(_ pid: pid_t) -> Bool {
    var process: SecCode?
    var requirement: SecRequirement?
    let rule = "anchor apple and identifier \"com.apple.WindowServer\""
    guard SecRequirementCreateWithString(rule as CFString,[],&requirement) == errSecSuccess,
      let requirement, SecCodeCopyGuestWithAttributes(nil,[kSecGuestAttributePid:NSNumber(value:pid)] as CFDictionary,
        [],&process) == errSecSuccess, let process,
      SecCodeCheckValidity(process,[],requirement) == errSecSuccess else { return false }
    var path = [CChar](repeating:0,count:4096)
    guard proc_pidpath(pid,&path,UInt32(path.count)) > 0 else { return false }
    return String(cString:path) == "/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/Resources/WindowServer"
  }

  static func owner(at point: CGPoint, rows: [Row], location: () -> CGPoint?, system: (pid_t) -> Bool,
    resample: () -> [Row]) -> Row? {
    guard let first = LiveClickAt.frontWindow(at:point,rows:rows) else { return nil }
    guard first.layer == level else { return first }
    guard let mouse = location(), isCandidate(first,at:mouse) else { return nil }
    func underneath(_ list: [Row]) -> Row? {
      guard list.filter({ $0.layer == level }).count == 1,
        let top = LiveClickAt.frontWindow(at:point,rows:list), isCandidate(top,at:mouse),
        top.pid == first.pid, top.number == first.number, top.frame == first.frame else { return nil }
      return LiveClickAt.frontWindow(at:point,rows:list.filter({ $0.layer != level }))
    }
    guard let before = underneath(rows), system(first.pid), let current = underneath(resample()),
      before.number == current.number, before.pid == current.pid, before.frame == current.frame,
      before.layer == current.layer, location() == mouse else { return nil }
    return current
  }

  static func owner(at point: CGPoint) -> Row? {
    owner(at:point,rows:Input.windowRows(),location:{ CGEvent(source:nil)?.location },
      system:windowServer,resample:Input.windowRows)
  }
}
#endif
