import AppKit
import SwiftUI

/// Visual finish for the Dynamic Island surface.
enum IslandFinish: String, CaseIterable, Sendable {
    case glass
    case black

    var label: String {
        switch self {
        case .glass: return "Glass"
        case .black: return "Black"
        }
    }

    var localWaveColor: Color {
        switch self {
        case .glass: return Color(red: 0xB9 / 255.0, green: 0xFF / 255.0, blue: 0xD9 / 255.0) // ice #B9FFD9
        case .black: return Color(red: 0x52 / 255.0, green: 0xF3 / 255.0, blue: 0xA3 / 255.0) // mint #52F3A3
        }
    }

    var cloudWaveColor: Color {
        switch self {
        case .glass: return Color(red: 1.0, green: 0.88, blue: 0.58)
        case .black: return Color(red: 0.98, green: 0.75, blue: 0.30)
        }
    }

    var stopBadgeBackground: Color {
        switch self {
        case .glass: return Color(red: 0.29, green: 0.02, blue: 0.03).opacity(0.38)
        case .black: return Color(red: 1.0, green: 0.44, blue: 0.40).opacity(0.18)
        }
    }

    var shelfDividerOpacity: Double {
        switch self {
        case .glass: return 0.20
        case .black: return 0.08
        }
    }
}

/// Native frosted macOS backdrop behind the Island when `IslandFinish.glass` is active.
struct IslandGlassBackdrop: NSViewRepresentable {
    var pill: Bool = true
    var shelfOpen: Bool = false

    private struct MaskKey: Equatable {
        let width: CGFloat
        let height: CGFloat
        let pill: Bool
        let scale: CGFloat
    }

    private final class EffectView: NSVisualEffectView {
        var pill: Bool = true {
            didSet {
                if oldValue != pill { updateMask() }
            }
        }
        private var appliedMask: MaskKey?

        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func layout() {
            super.layout()
            updateMask()
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            updateMask()
        }

        override func viewDidChangeBackingProperties() {
            super.viewDidChangeBackingProperties()
            updateMask()
        }

        private func updateMask() {
            let size = bounds.size
            guard size.width >= 1, size.height >= 1 else {
                maskImage = nil
                appliedMask = nil
                return
            }
            let scale = max(1, window?.backingScaleFactor ?? 2)
            let key = MaskKey(width: size.width, height: size.height, pill: pill, scale: scale)
            guard appliedMask != key else { return }
            maskImage = Self.makeMaskImage(size: size, pill: pill, scale: scale)
            appliedMask = key
        }

        private static func makeMaskImage(size: CGSize, pill: Bool, scale: CGFloat) -> NSImage? {
            let pixelWidth = Int((size.width * scale).rounded(.up))
            let pixelHeight = Int((size.height * scale).rounded(.up))
            guard pixelWidth >= 1, pixelHeight >= 1 else { return nil }
            guard let context = CGContext(
                data: nil,
                width: pixelWidth,
                height: pixelHeight,
                bitsPerComponent: 8,
                bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else {
                return nil
            }
            context.scaleBy(x: CGFloat(pixelWidth) / size.width, y: CGFloat(pixelHeight) / size.height)

            let w = size.width
            let h = size.height
            let maxRadius = min(w / 2, pill ? h / 2 : h)
            let topRadius = pill ? min(16, maxRadius) : 0
            let bottomRadius = min(16, maxRadius)

            let path = CGMutablePath()
            path.move(to: CGPoint(x: topRadius, y: h))
            path.addLine(to: CGPoint(x: w - topRadius, y: h))
            if topRadius > 0 {
                path.addArc(
                    tangent1End: CGPoint(x: w, y: h),
                    tangent2End: CGPoint(x: w, y: h - topRadius),
                    radius: topRadius
                )
            }
            path.addLine(to: CGPoint(x: w, y: bottomRadius))
            if bottomRadius > 0 {
                path.addArc(
                    tangent1End: CGPoint(x: w, y: 0),
                    tangent2End: CGPoint(x: w - bottomRadius, y: 0),
                    radius: bottomRadius
                )
            }
            path.addLine(to: CGPoint(x: bottomRadius, y: 0))
            if bottomRadius > 0 {
                path.addArc(
                    tangent1End: CGPoint(x: 0, y: 0),
                    tangent2End: CGPoint(x: 0, y: bottomRadius),
                    radius: bottomRadius
                )
            }
            path.addLine(to: CGPoint(x: 0, y: h - topRadius))
            if topRadius > 0 {
                path.addArc(
                    tangent1End: CGPoint(x: 0, y: h),
                    tangent2End: CGPoint(x: topRadius, y: h),
                    radius: topRadius
                )
            }
            path.closeSubpath()

            context.setFillColor(red: 0, green: 0, blue: 0, alpha: 1)
            context.addPath(path)
            context.fillPath()

            guard let cgImage = context.makeImage() else { return nil }
            return NSImage(cgImage: cgImage, size: size)
        }
    }

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = EffectView()
        configure(view)
        return view
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {
        configure(nsView)
    }

    private func configure(_ view: NSVisualEffectView) {
        view.material = .hudWindow
        view.blendingMode = .behindWindow
        view.state = .active
        view.appearance = NSAppearance(named: .darkAqua)
        if let effectView = view as? EffectView {
            effectView.pill = pill
            effectView.needsLayout = true
        }
    }
}

/// Surface fill behind the Island wings and optional shelf.
struct IslandSurfaceBackground: View {
    let finish: IslandFinish
    let layout: IslandLayout
    let shelfOpen: Bool

    init(finish: IslandFinish, layout: IslandLayout, shelfOpen: Bool = false) {
        self.finish = finish
        self.layout = layout
        self.shelfOpen = shelfOpen
    }

    var body: some View {
        Group {
            switch finish {
            case .black:
                Color.black
            case .glass:
                ZStack(alignment: .top) {
                    IslandGlassBackdrop(pill: layout.isPill, shelfOpen: shelfOpen)
                    Color(red: 0.07, green: 0.09, blue: 0.13)
                        .opacity(0.36)
                    LinearGradient(
                        colors: [
                            Color.white.opacity(0.15),
                            Color.white.opacity(0.03),
                            Color.white.opacity(0.09)
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                    if case .notch(let left, let right) = layout.placement, right.minX > left.maxX {
                        UnevenRoundedRectangle(
                            topLeadingRadius: 0,
                            bottomLeadingRadius: 14,
                            bottomTrailingRadius: 14,
                            topTrailingRadius: 0
                        )
                        .fill(Color.black)
                        .frame(width: right.minX - left.maxX, height: IslandLayout.barHeight)
                    }
                }
            }
        }
        .allowsHitTesting(false)
    }
}

/// Rim border drawn over the clipped Island surface.
struct IslandSurfaceOverlay: View {
    let finish: IslandFinish
    let layout: IslandLayout

    var body: some View {
        Group {
            switch finish {
            case .black:
                if layout.isPill {
                    RoundedRectangle(cornerRadius: 16)
                        .strokeBorder(.white.opacity(0.20), lineWidth: 0.5)
                }
            case .glass:
                if layout.isPill {
                    UnevenRoundedRectangle(
                        topLeadingRadius: 16,
                        bottomLeadingRadius: 16,
                        bottomTrailingRadius: 16,
                        topTrailingRadius: 16
                    )
                    .strokeBorder(.white.opacity(0.34), lineWidth: 1)
                } else {
                    IslandNotchRimShape(cornerRadius: 16, inset: 0.5)
                        .stroke(.white.opacity(0.34), lineWidth: 1)
                }
            }
        }
        .allowsHitTesting(false)
    }
}

/// Open bottom-and-sides specular rim for notched placements so no white stroke crosses the top bezel.
private struct IslandNotchRimShape: Shape {
    var cornerRadius: CGFloat = 16
    var inset: CGFloat = 0.5

    func path(in rect: CGRect) -> Path {
        let minX = rect.minX + inset
        let maxX = rect.maxX - inset
        let minY = rect.minY
        let maxY = rect.maxY - inset
        guard maxX > minX, maxY > minY else { return Path() }
        let radius = max(0, min(cornerRadius - inset, (maxX - minX) / 2, maxY - minY))

        var path = Path()
        path.move(to: CGPoint(x: minX, y: minY))
        path.addLine(to: CGPoint(x: minX, y: maxY - radius))
        if radius > 0 {
            path.addArc(
                tangent1End: CGPoint(x: minX, y: maxY),
                tangent2End: CGPoint(x: minX + radius, y: maxY),
                radius: radius
            )
        }
        path.addLine(to: CGPoint(x: maxX - radius, y: maxY))
        if radius > 0 {
            path.addArc(
                tangent1End: CGPoint(x: maxX, y: maxY),
                tangent2End: CGPoint(x: maxX, y: maxY - radius),
                radius: radius
            )
        }
        path.addLine(to: CGPoint(x: maxX, y: minY))
        return path
    }
}
