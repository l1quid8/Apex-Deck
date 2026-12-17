import AppKit

/// A flipped container so the hosting view lines up with the panel's top edge,
/// and a hard zero safe area so SwiftUI stops reserving the menu bar inside a
/// status-bar panel.
final class IslandContainer: NSView {
    override var isFlipped: Bool { true }
    override var safeAreaInsets: NSEdgeInsets { NSEdgeInsetsZero }

    func attach(_ host: NSView) {
        host.autoresizingMask = [.width, .height]
        host.frame = bounds
        addSubview(host)
    }
}
