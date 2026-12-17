import CoreGraphics

/// Where the Island draws, in screen coordinates (origin bottom-left, as AppKit
/// uses). Every value comes from the screen, never from the panel.
struct IslandLayout: Equatable, Sendable {
    static let wingWidth: CGFloat = 125
    static let barHeight: CGFloat = 32
    static let shelfHeight: CGFloat = 38
    static let pillWidth: CGFloat = 316
    static let pillInset: CGFloat = 8
    enum Placement: Equatable, Sendable {
        /// Two wings flanking the camera housing.
        case notch(left: CGRect, right: CGRect)
        /// Detached pill below the menu bar, with its wings merged into one rect.
        case pill(CGRect)

        var wings: [CGRect] {
            switch self {
            case .notch(let left, let right): return [left, right]
            case .pill(let rect): return [rect]
            }
        }
    }

    let placement: Placement
    let screen: CGRect

    /// `left` and `right` are the real menu-bar areas either side of the camera
    /// (`auxiliaryTopLeftArea` / `auxiliaryTopRightArea`). The gap between them
    /// is the camera housing. Nil means a display without a notch.
    init?(screen: CGRect, left: CGRect?, right: CGRect?, visibleTop: CGFloat? = nil) {
        guard screen.width >= 320, screen.height >= 200 else { return nil }
        self.screen = screen
        // A gap too wide to leave room for both wings falls back to the pill
        // rather than crowding the app menus.
        if let left, let right, right.minX > left.maxX,
           left.maxY >= screen.maxY - 1, right.maxY >= screen.maxY - 1 {
            let gapStart = left.maxX, gapEnd = right.minX
            let width = min(IslandLayout.wingWidth, gapStart - screen.minX, screen.maxX - gapEnd)
            if width >= Self.wingWidth {
                let top = screen.maxY - IslandLayout.barHeight
                placement = .notch(left: CGRect(x: gapStart - width, y: top, width: width, height: IslandLayout.barHeight),
                                   right: CGRect(x: gapEnd, y: top, width: width, height: IslandLayout.barHeight))
                return
            }
        }
        placement = .pill(Self.pill(screen: screen, visibleTop: visibleTop ?? screen.maxY))
    }

    /// Sits below the menu bar when there is one, otherwise below the top edge.
    private static func pill(screen: CGRect, visibleTop: CGFloat) -> CGRect {
        let width = min(pillWidth, screen.width - 2 * pillInset)
        let top = min(screen.maxY, visibleTop) - pillInset
        return CGRect(x: screen.midX - width / 2, y: top - IslandLayout.barHeight,
                      width: width, height: IslandLayout.barHeight)
    }

    /// A pill is drawn detached, so it gets its own border and corner radius.
    var isPill: Bool {
        if case .pill = placement { return true }
        return false
    }

    /// One shelf directly under the wings, never wider than the screen.
    var shelf: CGRect {
        guard let first = placement.wings.first, let last = placement.wings.last else { return .zero }
        let low = min(first.minX, last.minX)
        let high = max(first.maxX, last.maxX)
        return CGRect(x: low, y: first.minY - IslandLayout.shelfHeight,
                      width: high - low, height: IslandLayout.shelfHeight)
    }

    /// The whole Island is off-limits to synthetic clicks, shelf or not.
    var exclusion: CGRect {
        guard let first = placement.wings.first, let last = placement.wings.last else { return .zero }
        return CGRect(x: first.minX, y: shelf.minY,
                      width: last.maxX - first.minX, height: first.maxY - shelf.minY)
    }
}

/// Fail closed: with no usable screen we draw nothing rather than guess.
enum IslandPlacement {
    /// The screen holding the pointer wins; otherwise the main screen.
    static func current(screens: [IslandScreen], pointer: CGPoint) -> IslandLayout? {
        let chosen = screens.first { $0.frame.contains(pointer) }
        guard let screen = chosen ?? screens.first else { return nil }
        return IslandLayout(screen: screen.frame, left: screen.leftArea, right: screen.rightArea, visibleTop: screen.visibleTop)
    }
}

/// The parts of a screen we read, so layout can be tested without hardware.
struct IslandScreen: Equatable, Sendable {
    let frame: CGRect
    let leftArea: CGRect?
    let rightArea: CGRect?
    var visibleTop: CGFloat? = nil
}
