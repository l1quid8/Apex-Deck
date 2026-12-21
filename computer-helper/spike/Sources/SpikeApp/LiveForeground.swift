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
    validSprite(row) && row.frame.contains(point)
  }

  private static func validSprite(_ row: Row) -> Bool {
    let f = row.frame
    return row.layer == level && row.number > 0 && row.pid > 0 && row.alpha == 1
      && f.origin.x.isFinite && f.origin.y.isFinite && f.maxX.isFinite && f.maxY.isFinite
      && !row.isOverlay && !row.passesThrough && (8...64).contains(f.size.width)
      && (8...64).contains(f.size.height)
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
    // The WindowServer may maintain more sprites away from the pointer.
    // All must belong to the same authenticated process and remain stable.
    // Never look through a second sprite at the spot, or any other window.
    func underneath(_ list: [Row]) -> (Row,[Int:Row])? {
      guard LiveClickAt.frontWindow(at:point,rows:list) == first else { return nil }
      var sprites = [Int:Row]()
      for row in list where row.layer == level {
        guard row.pid == first.pid, sprites[row.number] == nil, validSprite(row),
          row == first || (!row.frame.intersects(first.frame) && !row.frame.contains(point) && !row.frame.contains(mouse))
        else { return nil }
        sprites[row.number] = row
      }
      guard sprites[first.number] == first,
        !list.contains(where:{ $0.layer != level && sprites[$0.number] != nil }),
        let owner = LiveClickAt.frontWindow(at:point,rows:list.filter({ $0.number != first.number })),
        owner.layer != level else { return nil }
      return (owner,sprites)
    }
    guard let (before,sprites) = underneath(rows), system(first.pid), let (current,fresh) = underneath(resample()),
      before == current, sprites == fresh, location() == mouse else { return nil }
    return current
  }

  static func owner(at point: CGPoint, rows: [Row] = Input.windowRows()) -> Row? {
    owner(at:point,rows:rows,location:{ CGEvent(source:nil)?.location },
      system:windowServer,resample:Input.windowRows)
  }
}
#endif
