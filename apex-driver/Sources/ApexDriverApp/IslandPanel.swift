import AppKit
import SwiftUI

/// The Island is one nonactivating panel at status-bar level. It never takes
/// key except in text mode, never appears in screen captures, and never accepts
/// synthetic clicks meant for the app underneath.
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
        // Empty mouse areas fall through to the app underneath; the SwiftUI
        // content opts back in only where it is drawn.
        ignoresMouseEvents = false
    }

    override var canBecomeKey: Bool { canTakeKey }
    override var canBecomeMain: Bool { false }
}

/// A hit-testing host: only the rounded Island shapes are clickable, the rest
/// of the panel lets clicks through.
final class IslandHostingView<Content: View>: NSHostingView<Content> {
    var shape: () -> [CGRect]

    init(rootView: Content, shape: @escaping () -> [CGRect]) {
        self.shape = shape
        super.init(rootView: rootView)
        configure()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    required init(rootView: Content) {
        shape = { [] }
        super.init(rootView: rootView)
        configure()
    }

    /// The frame comes from layout alone: SwiftUI must neither reserve the
    /// menu-bar safe area inside a status-bar panel nor resize the panel to
    /// its content.
    private func configure() {
        safeAreaRegions = []
        sizingOptions = []
    }

    /// The Island sits inside the menu bar, so SwiftUI must not inset the
    /// content by the menu-bar safe area on top of the panel's own frame.
    override var safeAreaInsets: NSEdgeInsets { NSEdgeInsetsZero }

    override func hitTest(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        guard shape().contains(where: { $0.contains(local) }) else { return nil }
        return super.hitTest(point)
    }

    /// The Island is not part of the desktop the user is working on.
    override func accessibilityRole() -> NSAccessibility.Role? { .toolbar }
}
