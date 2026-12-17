import AppKit
import SwiftUI

/// The Island is one nonactivating panel at status-bar level. It never takes
/// key except in text mode. Capture exclusion must also be enforced by the helper.
final class IslandPanel: NSPanel {
    var canTakeKey = false

    init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 250, height: 32),
                   styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        level = .statusBar
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        isMovable = false
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        sharingType = .none
        animationBehavior = .none
    }

    override var canBecomeKey: Bool { canTakeKey }
    override var canBecomeMain: Bool { false }
}

/// Avoid an extra menu bar inset inside a status-level panel.
final class IslandHostingView: NSHostingView<IslandView> {
    var hitAreas: [CGRect] = []
    override func hitTest(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        guard hitAreas.contains(where: { $0.contains(local) }) else { return nil }
        return super.hitTest(point)
    }

    override var safeAreaInsets: NSEdgeInsets { NSEdgeInsetsZero }
    override func accessibilityRole() -> NSAccessibility.Role? { .toolbar }
}
