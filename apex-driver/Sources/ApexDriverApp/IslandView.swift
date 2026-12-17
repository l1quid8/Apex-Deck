import SwiftUI

/// The Island itself. Two wings flanking the camera, one shelf under them.
/// Plain sentences, no numbers, no approve buttons.
struct IslandView: View {
    @Bindable var controller: IslandController
    let layout: IslandLayout
    let shelfOpen: Bool
    var actions: IslandActions

    static let ink = Color.black
    static let local = Color(red: 0.42, green: 0.90, blue: 0.80)
    static let cloud = Color(red: 0.98, green: 0.75, blue: 0.30)
    static let stop = Color(red: 1.0, green: 0.44, blue: 0.40)

    /// 32 pt of wings, plus the shelf when one is open.
    private var contentHeight: CGFloat {
        IslandLayout.barHeight + (shelfOpen ? IslandLayout.shelfHeight : 0)
    }

    var body: some View {
        VStack(spacing: 0) {
            wings
            lowerRow
        }
        .frame(maxWidth: .infinity)
        .frame(height: contentHeight, alignment: .top)
        .background(Self.ink)
        .clipShape(IslandShape(pill: layout.isPill, shelf: shelfOpen))
        .overlay {
            // A detached pill needs its own hairline; the notch wings blend
            // into the menu bar.
            if layout.isPill {
                IslandShape(pill: true, shelf: shelfOpen)
                    .stroke(.white.opacity(0.16), lineWidth: 1)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("ApexDriver")
    }

    @ViewBuilder private var lowerRow: some View {
        if controller.model.phase == .typing {
            TextRow(controller: controller, actions: actions)
        } else if shelfOpen, let message = controller.shelf {
            ShelfRow(message: message, note: controller.copiedNote, actions: actions)
        }
    }

    private var wings: some View {
        HStack(spacing: 0) {
            if controller.showsWings {
                Button(action: actions.mute) {
                    Waveform(muted: controller.muted, cloud: controller.audioLabel == IslandModel.audioCloud)
                }
                .buttonStyle(IslandButton())
                .accessibilityLabel(controller.muted ? "Unmute microphone" : "Mute microphone")
                .accessibilityValue(controller.audioLabel)

                Button(action: actions.details) {
                    Text(controller.target)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .buttonStyle(IslandButton())
                .accessibilityLabel("Target app, \(controller.target)")

                Spacer(minLength: 0)

                if controller.audioLabel == IslandModel.audioCloud {
                    Text(IslandModel.audioCloud)
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(Self.cloud)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Self.cloud.opacity(0.16), in: .capsule)
                        .accessibilityLabel("Speech is leaving the Mac")
                }

                Button(action: actions.text) {
                    Image(systemName: "keyboard")
                        .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(IslandButton())
                .accessibilityLabel("Type a correction")

                Button(action: actions.pause) {
                    Image(systemName: controller.paused ? "play.fill" : "pause.fill")
                        .font(.system(size: 11, weight: .semibold))
                }
                .buttonStyle(IslandButton())
                .accessibilityLabel(controller.paused ? "Resume" : "Pause")
            } else {
                // Before consent, and after the session ends, only Stop is
                // offered; the rest of the wings stay empty.
                Spacer(minLength: 0)
            }

            // Stop stays available in every visible phase: it cancels a
            // reservation, ends a live session, or dismisses an ended note.
            Button(action: actions.stop) {
                RoundedRectangle(cornerRadius: 2.5)
                    .fill(Self.stop)
                    .frame(width: 9, height: 9)
                    .padding(3)
                    .background(Self.stop.opacity(0.18), in: .circle)
            }
            .buttonStyle(IslandButton())
            .accessibilityLabel(controller.model.phase == .ended ? "Dismiss" : "Stop")
        }
        .foregroundStyle(.white.opacity(0.92))
        .frame(height: IslandLayout.barHeight)
        .padding(.horizontal, 8)
    }
}

/// A sentence. Nothing else.
struct ShelfRow: View {
    let message: ShelfMessage
    let note: String?
    var actions: IslandActions

    var body: some View {
        HStack(spacing: 8) {
            Text(note ?? message.words)
                .font(.system(size: 13.5, weight: .regular))
                .foregroundStyle(.white.opacity(0.92))
                .lineLimit(1)
                .truncationMode(.tail)
                .accessibilityLabel(message.spoken)
            if let cue = message.cue, note == nil {
                Text(cue)
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.55))
                    .accessibilityHidden(true)
            }
            if message.kind == .status, note == nil {
                Button(action: actions.copy) {
                    Image(systemName: "doc.on.doc")
                        .font(.system(size: 10, weight: .medium))
                }
                .buttonStyle(IslandButton())
                .accessibilityLabel("Copy message")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        .frame(height: IslandLayout.shelfHeight)
        .background(IslandView.ink)
        .overlay(alignment: .top) { Rectangle().fill(.white.opacity(0.08)).frame(height: 1) }
    }
}

/// Mic level stand-in: a quiet standing wave. Real amplitude arrives with the
/// audio engine, so this only reflects mute and the audio route.
struct Waveform: View {
    let muted: Bool
    let cloud: Bool
    private let heights: [CGFloat] = [5, 11, 16, 8, 13]

    var body: some View {
        HStack(spacing: 2.5) {
            ForEach(Array(heights.enumerated()), id: \.offset) { _, height in
                Capsule()
                    .fill(muted ? .white.opacity(0.35) : (cloud ? IslandView.cloud : IslandView.local))
                    .frame(width: 2.5, height: muted ? 3 : height)
            }
        }
        .frame(width: 34, height: 18)
    }
}

/// Flush with the menu bar at the top, rounded at the bottom. A detached pill
/// is rounded on all four corners.
struct IslandShape: Shape {
    let pill: Bool
    let shelf: Bool

    func path(in rect: CGRect) -> Path {
        if pill { return Path(roundedRect: rect, cornerRadius: shelf ? 18 : 16) }
        let radius: CGFloat = shelf ? 18 : 12
        var path = Path()
        let top = rect.minY
        let bottom = rect.maxY
        path.move(to: CGPoint(x: rect.minX, y: top))
        path.addLine(to: CGPoint(x: rect.maxX, y: top))
        path.addLine(to: CGPoint(x: rect.maxX, y: bottom - radius))
        path.addQuadCurve(to: CGPoint(x: rect.maxX - radius, y: bottom),
                          control: CGPoint(x: rect.maxX, y: bottom))
        path.addLine(to: CGPoint(x: rect.minX + radius, y: bottom))
        path.addQuadCurve(to: CGPoint(x: rect.minX, y: bottom - radius),
                          control: CGPoint(x: rect.minX, y: bottom))
        path.closeSubpath()
        return path
    }
}

struct IslandButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .frame(minWidth: 26, minHeight: 24)
            .padding(.horizontal, 4)
            .contentShape(.rect)
            .background(configuration.isPressed ? .white.opacity(0.16) : .clear,
                        in: .rect(cornerRadius: 8))
    }
}

/// Where the controller and the window meet.
@MainActor
struct IslandActions {
    var mute: () -> Void = {}
    var pause: () -> Void = {}
    var stop: () -> Void = {}
    var text: () -> Void = {}
    var details: () -> Void = {}
    var copy: () -> Void = {}
}
