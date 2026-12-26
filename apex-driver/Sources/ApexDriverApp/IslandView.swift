import AppKit
import SwiftUI

/// The Island itself. Two wings flanking the camera, one shelf under them.
/// Plain sentences, no numbers, no approve buttons.
struct IslandView: View {
    @Bindable var controller: IslandController
    let layout: IslandLayout
    let shelfOpen: Bool

    static let ink = Color.black
    static let local = Color(red: 0.42, green: 0.90, blue: 0.80)
    static let cloud = Color(red: 0.98, green: 0.75, blue: 0.30)
    static let stop = Color(red: 1.0, green: 0.44, blue: 0.40)

    /// Fixed wings for the selected display, plus the shelf when open.
    private var contentHeight: CGFloat {
        layout.stripHeight + (shelfOpen ? layout.openHeight : 0)
    }

    var body: some View {
        VStack(spacing: 0) {
            wings
            lowerRow
        }
        .frame(maxWidth: .infinity)
        .frame(height: contentHeight, alignment: .top)
        .background {
            IslandSurfaceBackground(finish: controller.finish, layout: layout, shelfOpen: shelfOpen)
        }
        .clipShape(IslandShape(pill: layout.isPill))
        .overlay {
            IslandSurfaceOverlay(finish: controller.finish, layout: layout)
        }
        .preferredColorScheme(.dark)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .coordinateSpace(name: "island")
        .accessibilityElement(children: .contain)
        .accessibilityLabel("ApexDriver")
    }

    @ViewBuilder private var lowerRow: some View {
        if controller.canBecomeKey {
            TextRow(controller: controller)
        } else if shelfOpen, let message = controller.shelf {
            ShelfRow(message: message, controller: controller, finish: controller.finish, stripHeight: layout.stripHeight,
                     height: layout.openHeight)
        }
    }

    private var wings: some View {
        HStack(spacing: 0) {
            if controller.model.showsWings {
                HStack(spacing: 0) {
                    Button(action: controller.toggleMute) {
                        Waveform(muted: controller.muted,
                                 cloud: controller.model.cloudAudio,
                                 localColor: controller.finish.localWaveColor,
                                 cloudColor: controller.finish.cloudWaveColor)
                    }
                    .accessibilityLabel(controller.liveMedia ? "End screen and microphone sharing" : controller.muted ? "Unmute preview" : "Mute preview")
                    .accessibilityValue(controller.audioLabel)
                    .disabled(controller.busy)
                    if controller.model.cloudAudio {
                        Text(controller.liveMedia ? "Live" : "Cloud").font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(controller.finish.cloudWaveColor).fixedSize()
                    }
                    Button(action: controller.showDetails) {
                        let progress = controller.model.compactProgress(in: layout)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(controller.paused ? "Paused" : controller.target)
                                .font(.system(size: progress == nil ? 12 : 11, weight: .medium))
                                .minimumScaleFactor(0.9)
                                .lineLimit(1)
                            if let progress {
                                Text(progress.rawValue).font(.system(size: 10, weight: .medium))
                                    .foregroundStyle(.white.opacity(0.78)).fixedSize()
                            }
                        }
                    }
                    .accessibilityLabel("Preview details")
                    .accessibilityValue(controller.model.compactProgress(in: layout) == nil ? "" : controller.shelf?.spoken ?? "")
                }
                .frame(width: layout.isPill ? nil : IslandLayout.wingWidth - 8, alignment: .leading)
            } else {
                Text("ApexDriver").font(.system(size: 12, weight: .medium)).padding(.leading, 6)
            }
            Spacer(minLength: 0)
            if controller.model.showsWings && !controller.liveMedia {
                Button(action: controller.openText) {
                    Image(systemName: "keyboard").font(.system(size: 12))
                }
                .disabled(controller.busy || !controller.model.canOpenText)
                .accessibilityLabel("Type a correction")
                Button(action: controller.togglePause) {
                    Image(systemName: controller.paused ? "play.fill" : "pause.fill")
                        .font(.system(size: 11, weight: .semibold))
                }
                .disabled((controller.busy && !controller.waitingForPanel) || controller.canBecomeKey)
                .accessibilityLabel(controller.paused ? "Resume" : "Pause")
            }
            Button(action: controller.stop) {
                RoundedRectangle(cornerRadius: 2.5)
                    .fill(Self.stop)
                    .frame(width: 9, height: 9)
                    .padding(4)
                    .background(controller.finish.stopBadgeBackground, in: .circle)
            }
            .accessibilityLabel(controller.model.phase == .ended ? "Dismiss" : "Stop")
        }
        .buttonStyle(IslandButton())
        .foregroundStyle(.white.opacity(0.92))
        .frame(height: layout.stripHeight)
        .padding(.horizontal, 8)
    }
}

/// A sentence. Nothing else.
struct ShelfRow: View {
    let message: ShelfMessage
    var controller: IslandController?
    var finish: IslandFinish = .black
    var stripHeight: CGFloat = IslandLayout.barHeight
    var height: CGFloat = IslandLayout.shelfHeight

    /// How much taller the shelf must be to show all of a step to approve, at full size. It is measured a little narrower
    /// than it is drawn, so that a line that breaks elsewhere still has room.
    static func extraHeight(for message: ShelfMessage, shelfWidth: CGFloat) -> CGFloat {
        guard message.kind == .confirm else { return 0 }
        let cue = (message.cue ?? "") as NSString
        let cueWidth = cue.size(withAttributes: [.font: NSFont.monospacedSystemFont(ofSize: 11, weight: .medium)]).width
        let width = (shelfWidth - 36 - 8 - cueWidth.rounded(.up)) * 0.96
        guard width > 0 else { return .infinity }
        let lines = (message.words as NSString).boundingRect(
            with: CGSize(width: width, height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: [.font: NSFont.systemFont(ofSize: 13.5)]).height.rounded(.up)
        return lines <= 34 ? 0 : lines + 14 - IslandLayout.shelfHeight
    }

    /// Words with a dial are draggable; every other span stays plain text.
    private var hasDials: Bool {
        controller != nil && message.spans.contains {
            if case .adjustable(let id, _) = $0 { return message.dials[id] != nil }
            return false
        }
    }

    @ViewBuilder private var sentence: some View {
        if hasDials, let controller {
            GeometryReader { proxy in
                HStack(spacing: 0) {
                    ForEach(Array(message.spans.enumerated()), id: \.offset) { _, span in
                        if case .adjustable(let id, let text) = span, let dial = message.dials[id] {
                            AdjustableWordView(text: text, dial: dial, controller: controller,
                                               panelSize: CGSize(width: proxy.size.width + 36, height: stripHeight + IslandLayout.shelfHeight))
                        } else {
                            Text(span.words).font(.system(size: 13.5)).foregroundStyle(.white.opacity(0.92))
                        }
                    }
                }
                .lineLimit(1)
            }
            .frame(height: IslandLayout.shelfHeight)
            .accessibilityElement(children: .contain)
        } else {
            Text(message.words)
                .font(.system(size: 13.5, weight: .regular))
                .foregroundStyle(.white.opacity(0.92))
                // A question names its choices: two lines, a little smaller when it needs them.
                // A step to approve is never shortened: the shelf is as tall as it needs.
                .lineLimit(message.kind == .confirm ? nil : 2)
                .minimumScaleFactor(message.kind == .confirm ? 1 : 0.8)
                .truncationMode(.tail)
                .fixedSize(horizontal: false, vertical: message.kind == .confirm)
                .accessibilityLabel(message.spoken)
        }
    }

    var body: some View {
        HStack(spacing: 8) {
            sentence
            if let cue = message.cue {
                Text(cue)
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(.white.opacity(0.55))
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        .frame(height: height)
        .background(finish == .glass ? Color.clear : IslandView.ink)
        .overlay(alignment: .top) { Rectangle().fill(.white.opacity(finish.shelfDividerOpacity)).frame(height: 1) }
    }
}

/// Mic level stand-in: a quiet standing wave. Real amplitude arrives with the
/// audio engine, so this only reflects mute and the audio route.
struct Waveform: View {
    let muted: Bool
    let cloud: Bool
    var localColor: Color = IslandView.local
    var cloudColor: Color = IslandView.cloud
    private let heights: [CGFloat] = [5, 11, 16, 8, 13]

    var body: some View {
        HStack(spacing: 2.5) {
            ForEach(Array(heights.enumerated()), id: \.offset) { _, height in
                Capsule()
                    .fill(muted ? .white.opacity(0.35) : (cloud ? cloudColor : localColor))
                    .frame(width: 2.5, height: muted ? 3 : height)
            }
        }
        .frame(width: cloud ? 26 : 34, height: 18)
    }
}

struct IslandShape: Shape {
    let pill: Bool

    func path(in rect: CGRect) -> Path {
        let top: CGFloat = pill ? 16 : 0
        return UnevenRoundedRectangle(topLeadingRadius: top, bottomLeadingRadius: 16,
                                      bottomTrailingRadius: 16, topTrailingRadius: top).path(in: rect)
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
