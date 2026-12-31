import AppKit
import SwiftUI

/// Deterministic 10×10 mirrored pixel identicon matching `src/identicon.ts` bit-for-bit.
enum AgentIdenticon {
    static let colors: [String] = [
        "#2dd4bf", "#f59e0b", "#a78bfa", "#f472b6", "#60a5fa", "#a3e635", "#fb7185", "#22d3ee"
    ]

    /// Squares along each side, and the columns drawn from the seed; the rest mirror them.
    static let grid: Int = 10
    private static let half: Int = grid / 2

    static let minLit: Int = 28
    static let maxLit: Int = 72

    struct RGBA: Equatable, Sendable {
        let r: Double
        let g: Double
        let b: Double
        let a: Double
    }

    /// 32-bit FNV-1a over UTF-16 code units, matching JavaScript `charCodeAt` + `Math.imul`.
    static func fnv1a32(_ text: String) -> UInt32 {
        var h: UInt32 = 0x811c_9dc5
        for codeUnit in text.utf16 {
            h ^= UInt32(codeUnit)
            h &*= 0x0100_0193
        }
        return h
    }

    /// 100 booleans (10 rows × 10 cols), mirrored left-to-right, matching `src/identicon.ts` exactly.
    static func cells(seed: String) -> [Bool] {
        var left = halfFrom(fnv1a32(seed))
        for attempt in 1..<16 {
            let lit = left.filter { $0 }.count * 2
            if lit >= minLit && lit <= maxLit {
                break
            }
            left = halfFrom(fnv1a32("\(seed)#\(attempt)"))
        }

        return (0..<grid * grid).map { index in
            let col = index % grid
            return left[index / grid * half + (col < half ? col : grid - 1 - col)]
        }
    }

    static func legacyColor(for id: String) -> String {
        let index = Int(fnv1a32(id) % UInt32(colors.count))
        return colors[index]
    }

    static func nsColor(hex: String) -> NSColor {
        let rgba = parseRGBA(hex: hex)
        return NSColor(
            srgbRed: CGFloat(rgba.r),
            green: CGFloat(rgba.g),
            blue: CGFloat(rgba.b),
            alpha: CGFloat(rgba.a)
        )
    }

    static func swiftColor(hex: String) -> Color {
        let rgba = parseRGBA(hex: hex)
        return Color(.sRGB, red: rgba.r, green: rgba.g, blue: rgba.b, opacity: rgba.a)
    }

    static func parseRGBA(hex: String) -> RGBA {
        // Default fallback matches AgentIdenticon.colors[0] ("#2dd4bf") when malformed.
        let fallback = RGBA(r: 0x2d / 255.0, g: 0xd4 / 255.0, b: 0xbf / 255.0, a: 1.0)
        var cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("#") {
            cleaned.removeFirst()
        }
        guard !cleaned.isEmpty, cleaned.allSatisfy(\.isHexDigit),
              let raw = UInt64(cleaned, radix: 16) else {
            return fallback
        }

        switch cleaned.count {
        case 6:
            let r = Double((raw >> 16) & 0xFF) / 255.0
            let g = Double((raw >> 8) & 0xFF) / 255.0
            let b = Double(raw & 0xFF) / 255.0
            return RGBA(r: r, g: g, b: b, a: 1.0)
        case 3:
            let rNib = (raw >> 8) & 0xF
            let gNib = (raw >> 4) & 0xF
            let bNib = raw & 0xF
            return RGBA(
                r: Double((rNib << 4) | rNib) / 255.0,
                g: Double((gNib << 4) | gNib) / 255.0,
                b: Double((bNib << 4) | bNib) / 255.0,
                a: 1.0
            )
        case 8:
            let r = Double((raw >> 24) & 0xFF) / 255.0
            let g = Double((raw >> 16) & 0xFF) / 255.0
            let b = Double((raw >> 8) & 0xFF) / 255.0
            let a = Double(raw & 0xFF) / 255.0
            return RGBA(r: r, g: g, b: b, a: a)
        case 4:
            let rNib = (raw >> 12) & 0xF
            let gNib = (raw >> 8) & 0xF
            let bNib = (raw >> 4) & 0xF
            let aNib = raw & 0xF
            return RGBA(
                r: Double((rNib << 4) | rNib) / 255.0,
                g: Double((gNib << 4) | gNib) / 255.0,
                b: Double((bNib << 4) | bNib) / 255.0,
                a: Double((aNib << 4) | aNib) / 255.0
            )
        default:
            return fallback
        }
    }

    /// murmur3's 32-bit finalizer, matching `mix` in `src/identicon.ts`.
    private static func mix(_ n: UInt32) -> UInt32 {
        var h = n
        h = (h ^ (h >> 16)) &* 0x85eb_ca6b
        h = (h ^ (h >> 13)) &* 0xc2b2_ae35
        return h ^ (h >> 16)
    }

    /// The left five columns, row by row: 25 bits for the top five rows, 25 for the bottom.
    private static func halfFrom(_ hash: UInt32) -> [Bool] {
        let draws = [mix(hash), mix(hash &+ 0x9e37_79b9)]
        return (0..<grid * half).map { i in ((draws[i / 25] >> UInt32(i % 25)) & 1) == 1 }
    }
}

/// Pixel-aligned layout metrics shared between AppKit bitmap rendering and SwiftUI rendering.
private struct AvatarGridMetrics: Sendable {
    let pointSize: CGFloat
    let scale: CGFloat
    let pixelSide: Int
    let borderPx: CGFloat
    let outerRadiusPx: CGFloat
    let innerRadiusPx: CGFloat
    let cellPx: Int
    let gapPx: Int
    let originPx: CGFloat
    let cellRadiusPx: CGFloat

    var cornerRadius: CGFloat { outerRadiusPx / scale }
    var innerCornerRadius: CGFloat { innerRadiusPx / scale }
    var borderWidth: CGFloat { borderPx / scale }
    var cellSize: CGFloat { CGFloat(cellPx) / scale }
    var gapSize: CGFloat { CGFloat(gapPx) / scale }
    var cellCornerRadius: CGFloat { cellRadiusPx / scale }

    init(pointSize rawSize: CGFloat, scale: CGFloat = 2, fallbackSize: CGFloat = 20) {
        let validSize = (rawSize.isFinite && rawSize > 0) ? rawSize : fallbackSize
        self.pointSize = validSize
        self.scale = scale

        let px = max(10, Int((validSize * scale).rounded()))
        self.pixelSide = px

        let side = CGFloat(px)
        let border = min(scale, max(1, (1.0 * scale).rounded()))
        self.borderPx = border

        let outerR = min(side * 0.5, max(0, side * 0.28))
        self.outerRadiusPx = outerR
        self.innerRadiusPx = max(0, min((side - 2 * border) * 0.5, outerR - border))

        // Half a point inside the border, so the 18pt menu bar icon still fits 3px squares.
        let count = AgentIdenticon.grid
        let padPx = max(1, Int((0.5 * scale).rounded()))
        let minMarginPx = max(Int(border.rounded()) + padPx, Int(ceil(side * 0.08)))
        let availablePx = max(count, px - 2 * minMarginPx)
        // Squares touch at icon sizes. Larger avatars get a 2px gap: even, so the grid centers on whole pixels.
        let gap = availablePx >= 3 * count + 2 * (count - 1) ? 2 : 0
        let cell = max(1, (availablePx - (count - 1) * gap) / count)
        let gridPx = count * cell + (count - 1) * gap

        self.cellPx = cell
        self.gapPx = gap
        self.originPx = CGFloat(px - gridPx) * 0.5
        self.cellRadiusPx = cell >= 6 ? CGFloat(cell) * 0.18 : 0
    }
}

enum AgentAvatarRenderer {
    /// Crisp retina NSImage for the macOS menu bar status item (default 18pt).
    static func menuBarImage(seed: String, color: String, size: CGFloat = 18) -> NSImage {
        renderImage(seed: seed, color: color, size: size, fallbackSize: 18)
    }

    /// Crisp retina NSImage for NSMenu items (default 20pt).
    static func menuItemImage(seed: String, color: String, size: CGFloat = 20) -> NSImage {
        renderImage(seed: seed, color: color, size: size, fallbackSize: 20)
    }

    private static func renderImage(
        seed: String,
        color: String,
        size: CGFloat,
        fallbackSize: CGFloat
    ) -> NSImage {
        let metrics = AvatarGridMetrics(pointSize: size, scale: 2, fallbackSize: fallbackSize)
        let targetSize = NSSize(width: metrics.pointSize, height: metrics.pointSize)
        let image = NSImage(size: targetSize)
        image.isTemplate = false

        let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
        guard let ctx = CGContext(
            data: nil,
            width: metrics.pixelSide,
            height: metrics.pixelSide,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return image
        }

        let side = CGFloat(metrics.pixelSide)
        // Flip Y so row 0 is at the top and col 0 is at the left, matching CSS/SVG/SwiftUI.
        ctx.translateBy(x: 0, y: side)
        ctx.scaleBy(x: 1, y: -1)

        let rgba = AgentIdenticon.parseRGBA(hex: color)
        let r = CGFloat(rgba.r)
        let g = CGFloat(rgba.g)
        let b = CGFloat(rgba.b)
        let baseAlpha = CGFloat(rgba.a)

        let backingColor = CGColor(
            srgbRed: 16.0 / 255.0,
            green: 16.0 / 255.0,
            blue: 16.0 / 255.0,
            alpha: 1.0
        )
        let borderColor = CGColor(srgbRed: r, green: g, blue: b, alpha: 0.35)
        let litColor = CGColor(srgbRed: r, green: g, blue: b, alpha: baseAlpha)
        let unlitColor = CGColor(srgbRed: r, green: g, blue: b, alpha: 0.10)

        let outerRect = CGRect(x: 0, y: 0, width: side, height: side)
        let outerPath = CGPath(
            roundedRect: outerRect,
            cornerWidth: metrics.outerRadiusPx,
            cornerHeight: metrics.outerRadiusPx,
            transform: nil
        )
        ctx.addPath(outerPath)
        ctx.setFillColor(backingColor)
        ctx.fillPath()

        let innerRect = outerRect.insetBy(dx: metrics.borderPx, dy: metrics.borderPx)
        if innerRect.width > 0, innerRect.height > 0 {
            ctx.saveGState()
            let innerPath = CGPath(
                roundedRect: innerRect,
                cornerWidth: metrics.innerRadiusPx,
                cornerHeight: metrics.innerRadiusPx,
                transform: nil
            )
            ctx.addPath(innerPath)
            ctx.clip()

            let grid = AgentIdenticon.cells(seed: seed)
            let step = metrics.cellPx + metrics.gapPx
            let cellSide = CGFloat(metrics.cellPx)
            for row in 0..<AgentIdenticon.grid {
                for col in 0..<AgentIdenticon.grid {
                    let isLit = grid[row * AgentIdenticon.grid + col]
                    let cellRect = CGRect(
                        x: metrics.originPx + CGFloat(col * step),
                        y: metrics.originPx + CGFloat(row * step),
                        width: cellSide,
                        height: cellSide
                    )
                    ctx.setFillColor(isLit ? litColor : unlitColor)
                    if metrics.cellRadiusPx > 0 {
                        let cellPath = CGPath(
                            roundedRect: cellRect,
                            cornerWidth: metrics.cellRadiusPx,
                            cornerHeight: metrics.cellRadiusPx,
                            transform: nil
                        )
                        ctx.addPath(cellPath)
                        ctx.fillPath()
                    } else {
                        ctx.fill(cellRect)
                    }
                }
            }
            ctx.restoreGState()
        }

        let strokeInset = metrics.borderPx * 0.5
        let strokeRect = outerRect.insetBy(dx: strokeInset, dy: strokeInset)
        if strokeRect.width > 0, strokeRect.height > 0 {
            let strokeRadius = max(
                0,
                min(strokeRect.width * 0.5, metrics.outerRadiusPx - strokeInset)
            )
            let strokePath = CGPath(
                roundedRect: strokeRect,
                cornerWidth: strokeRadius,
                cornerHeight: strokeRadius,
                transform: nil
            )
            ctx.addPath(strokePath)
            ctx.setStrokeColor(borderColor)
            ctx.setLineWidth(metrics.borderPx)
            ctx.strokePath()
        }

        if let cgImage = ctx.makeImage() {
            let rep = NSBitmapImageRep(cgImage: cgImage)
            rep.size = targetSize
            image.addRepresentation(rep)
        }
        return image
    }
}

struct AgentAvatarView: View, Sendable {
    let seed: String
    let color: String
    var size: CGFloat = 20

    init(seed: String, color: String, size: CGFloat = 20) {
        self.seed = seed
        self.color = color
        self.size = size
    }

    var body: some View {
        let metrics = AvatarGridMetrics(pointSize: size, scale: 2, fallbackSize: 20)
        let grid = AgentIdenticon.cells(seed: seed)
        let rgba = AgentIdenticon.parseRGBA(hex: color)
        let litColor = Color(.sRGB, red: rgba.r, green: rgba.g, blue: rgba.b, opacity: rgba.a)
        let unlitColor = Color(.sRGB, red: rgba.r, green: rgba.g, blue: rgba.b, opacity: 0.10)
        let borderColor = Color(.sRGB, red: rgba.r, green: rgba.g, blue: rgba.b, opacity: 0.35)
        let backingColor = Color(
            .sRGB,
            red: 16.0 / 255.0,
            green: 16.0 / 255.0,
            blue: 16.0 / 255.0,
            opacity: 1.0
        )

        ZStack {
            RoundedRectangle(cornerRadius: metrics.cornerRadius)
                .fill(backingColor)

            VStack(spacing: metrics.gapSize) {
                ForEach(0..<AgentIdenticon.grid, id: \.self) { row in
                    HStack(spacing: metrics.gapSize) {
                        ForEach(0..<AgentIdenticon.grid, id: \.self) { col in
                            RoundedRectangle(cornerRadius: metrics.cellCornerRadius)
                                .fill(grid[row * AgentIdenticon.grid + col] ? litColor : unlitColor)
                                .frame(width: metrics.cellSize, height: metrics.cellSize)
                        }
                    }
                }
            }
            .frame(width: metrics.pointSize - 2 * metrics.borderWidth, height: metrics.pointSize - 2 * metrics.borderWidth)
            .clipShape(RoundedRectangle(cornerRadius: metrics.innerCornerRadius))

            RoundedRectangle(cornerRadius: metrics.cornerRadius)
                .strokeBorder(borderColor, lineWidth: metrics.borderWidth)
        }
        .frame(width: metrics.pointSize, height: metrics.pointSize)
        .accessibilityHidden(true)
    }
}
