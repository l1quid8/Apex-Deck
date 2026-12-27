import AppKit
import Foundation
import os

/// The app the person was in when they pressed Option+Space, taken BEFORE the Island shows and sent
/// with every goal so the host can bind that app's window instead of whichever window was in front the
/// first time. Codes only: a pid, a bundle id and a window number. No titles, no names.
struct TargetMemory: Sendable {
    struct Snapshot: Equatable, Sendable {
        let pid: Int32
        let bundle: String
        /// The CGWindowID of that app's front ordinary window at the press, when it had one.
        let window: UInt32?
    }

    struct WindowRow: Equatable, Sendable {
        let pid: Int32
        let number: UInt32
        let layer: Int
    }

    /// Pure so it is testable. `rows` are front to back. The Driver's own process and bundle are never
    /// remembered (the person's app is behind the Island), and an app with no bundle id cannot be named.
    static func snapshot(frontPID: Int32?, bundle: String?, ownPID: Int32, rows: [WindowRow]) -> Snapshot? {
        guard let frontPID, frontPID != ownPID, let bundle, !bundle.isEmpty,
              bundle.lowercased() != "dev.apexdeck.driver", !bundle.lowercased().hasPrefix("dev.apexdeck.driver.")
        else { return nil }
        let window = rows.first { $0.pid == frontPID && $0.layer == 0 }?.number
        return Snapshot(pid: frontPID, bundle: bundle, window: window)
    }

    /// The live capture, from the workspace and the window list.
    static func capture() -> Snapshot? {
        let app = NSWorkspace.shared.frontmostApplication
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        let rows = list.compactMap { row -> WindowRow? in
            guard let pid = row[kCGWindowOwnerPID as String] as? Int32, let number = row[kCGWindowNumber as String] as? Int,
                  number >= 0 else { return nil }
            return WindowRow(pid: pid, number: UInt32(number), layer: row[kCGWindowLayer as String] as? Int ?? 0)
        }
        return snapshot(frontPID: app?.processIdentifier, bundle: app?.bundleIdentifier,
                        ownPID: ProcessInfo.processInfo.processIdentifier, rows: rows)
    }

    private static let slot = OSAllocatedUnfairLock<Snapshot?>(initialState: nil)

    /// Called at Option+Space. A press while the Driver itself is in front keeps the earlier answer.
    static func remember() {
        if let now = capture() { slot.withLock { $0 = now } }
    }

    static var current: Snapshot? { slot.withLock { $0 } }
    static func forget() { slot.withLock { $0 = nil } }
}
