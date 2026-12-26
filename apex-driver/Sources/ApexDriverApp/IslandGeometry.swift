import CoreGraphics

/// A Dock tile appearing or disappearing changes only the work-area inset the Dock takes, as when a task opens an app.
/// The Island is anchored to the top. No screen coordinates change, and the
/// helper independently revalidates the window before input.
struct DisplayPlace: Equatable {
    let id: UInt32
    let frame: CGRect
    let visible: CGRect
    let scale: CGFloat

    static func sameButForTheDock(_ old: [Self], _ new: [Self]) -> Bool {
        guard old.count == new.count, !old.isEmpty else { return false }
        return zip(old, new).allSatisfy { a, b in
            a.id != 0 && a.id == b.id && a.frame == b.frame && a.scale == b.scale &&
            a.visible.maxY == b.visible.maxY && !a.visible.isEmpty && !b.visible.isEmpty &&
            a.frame.contains(a.visible) && b.frame.contains(b.visible)
        }
    }
}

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
    let fitsMenu: Bool
    /// Added to the shelf for a step to approve that takes more than two lines.
    private(set) var extra: CGFloat = 0
    var openHeight: CGFloat { Self.shelfHeight + extra }

    /// The same Island with room for that. nil when the screen has none.
    func growing(by extra: CGFloat) -> IslandLayout? {
        var layout = self
        layout.extra = max(0, extra)
        return layout.shelf.minY >= screen.minY + Self.shelfHeight || layout.extra == 0 ? layout : nil
    }

    var stripHeight: CGFloat { placement.wings.first?.height ?? Self.barHeight }

    func panelFrame(shelfOpen: Bool) -> CGRect {
        let area = exclusion
        let height = stripHeight + (shelfOpen ? openHeight : 0)
        return CGRect(x: area.minX, y: area.maxY - height, width: area.width, height: height)
    }

    /// `left` and `right` are the real menu-bar areas either side of the camera
    /// (`auxiliaryTopLeftArea` / `auxiliaryTopRightArea`). The gap between them
    /// is the camera housing. Nil means a display without a notch.
    init?(screen: CGRect, visibleFrame: CGRect? = nil, left: CGRect?, right: CGRect?) {
        guard screen.width >= 320, screen.height >= 200 else { return nil }
        self.screen = screen
        // A gap too wide to leave room for both wings falls back to the pill
        // rather than crowding the app menus.
        if let left, let right, right.minX > left.maxX,
           left.maxY >= screen.maxY - 1, right.maxY >= screen.maxY - 1 {
            let gapStart = left.maxX, gapEnd = right.minX
            let width = min(IslandLayout.wingWidth, gapStart - screen.minX, screen.maxX - gapEnd)
            if width >= Self.wingWidth {
                // Both wings, including the Stop hit target, must fit above
                // the visible workspace. Do not round into the first tab row.
                let margin = screen.maxY - (visibleFrame?.maxY ?? screen.maxY)
                let safe = min(Self.barHeight, margin, left.height, right.height).rounded(.down)
                fitsMenu = safe >= 28 && left.maxY >= screen.maxY && right.maxY >= screen.maxY
                    && left.width >= width && right.width >= width
                    && visibleFrame.map { !$0.isEmpty && screen.contains($0) } == true
                let height = fitsMenu ? safe : Self.barHeight
                let top = screen.maxY - height
                placement = .notch(left: CGRect(x: gapStart - width, y: top, width: width, height: height),
                                   right: CGRect(x: gapEnd, y: top, width: width, height: height))
                return
            }
        }
        placement = .pill(Self.pill(screen: screen, visibleFrame: visibleFrame))
        fitsMenu = false
    }

    /// Sits about 8 pt below the menu bar when one is showing, otherwise about
    /// 8 pt below the top edge (hud-by-feel.md).
    private static func pill(screen: CGRect, visibleFrame: CGRect?) -> CGRect {
        let width = min(pillWidth, screen.width - 2 * pillInset)
        let menuBarBottom: CGFloat
        if let visibleFrame, visibleFrame.maxY < screen.maxY {
            menuBarBottom = visibleFrame.maxY
        } else {
            menuBarBottom = screen.maxY
        }
        let top = menuBarBottom - pillInset
        return CGRect(x: screen.midX - width / 2, y: top - barHeight,
                      width: width, height: barHeight)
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
        return CGRect(x: low, y: first.minY - openHeight,
                      width: high - low, height: openHeight)
    }

    /// The whole Island is off-limits to synthetic clicks, shelf or not.
    var exclusion: CGRect {
        guard let first = placement.wings.first, let last = placement.wings.last else { return .zero }
        return CGRect(x: first.minX, y: shelf.minY,
                      width: last.maxX - first.minX, height: first.maxY - shelf.minY)
    }

    /// Clickable regions in the panel's own flipped coordinates (origin at the
    /// top-left): each wing, plus the shelf directly below them when open.
    /// The panel frame is `exclusion` with the shelf open, the wings' union
    /// otherwise, so every area starts at the panel's left edge.
    func hitAreas(shelfOpen: Bool) -> [CGRect] {
        guard let first = placement.wings.first else { return [] }
        var areas = placement.wings.map {
            CGRect(x: $0.minX - first.minX, y: 0, width: $0.width, height: $0.height)
        }
        if shelfOpen {
            areas.append(CGRect(x: 0, y: stripHeight,
                                width: shelf.width, height: shelf.height))
        }
        return areas
    }
}

/// Fail closed: with no usable screen we draw nothing rather than guess.
enum IslandPlacement {
    /// The screen holding the pointer wins; otherwise the main screen.
    static func current(screens: [IslandScreen], pointer: CGPoint) -> IslandLayout? {
        let chosen = screens.first { $0.frame.contains(pointer) }
        guard let screen = chosen ?? screens.first else { return nil }
        return IslandLayout(screen: screen.frame, visibleFrame: screen.visibleFrame,
                            left: screen.leftArea, right: screen.rightArea)
    }
}

/// The parts of a screen we read, so layout can be tested without hardware.
struct IslandScreen: Equatable, Sendable {
    let frame: CGRect
    /// The area left after the menu bar and Dock. Its top edge is the bottom
    /// of the menu bar when one is showing.
    let visibleFrame: CGRect
    let leftArea: CGRect?
    let rightArea: CGRect?
}
