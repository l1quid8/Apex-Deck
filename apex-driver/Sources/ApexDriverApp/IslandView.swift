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
        if controller.model.phase == .typing {
            TextRow(controller: controller)
        } else if shelfOpen, let message = controller.shelf {
            ShelfRow(message: message, controller: controller, finish: controller.finish)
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
                    .accessibilityLabel(controller.muted ? "Unmute preview" : "Mute preview")
                    .accessibilityValue(controller.audioLabel)
                    .disabled(controller.busy)
                    if controller.model.cloudAudio {
                        Text("Cloud").font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(controller.finish.cloudWaveColor).fixedSize()
                    }
                    Button(action: controller.showDetails) {
                        Text(controller.paused ? "Paused" : controller.target)
                            .font(.system(size: 12, weight: .medium))
                            .minimumScaleFactor(0.9)
                            .lineLimit(1)
                    }
                    .accessibilityLabel("Preview details")
                }
                .frame(width: layout.isPill ? nil : IslandLayout.wingWidth - 8, alignment: .leading)
            } else {
                Text("ApexDriver").font(.system(size: 12, weight: .medium)).padding(.leading, 6)
            }
            Spacer(minLength: 0)
            if controller.model.showsWings {
                Button(action: controller.openText) {
                    Image(systemName: "keyboard").font(.system(size: 12))
                }
                .disabled(controller.busy || controller.model.phase != .ready)
                .accessibilityLabel("Type a correction")
                Button(action: controller.togglePause) {
                    Image(systemName: controller.paused ? "play.fill" : "pause.fill")
                        .font(.system(size: 11, weight: .semibold))
                }
                .disabled(controller.busy || controller.canBecomeKey)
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
        .frame(height: IslandLayout.barHeight)
        .padding(.horizontal, 8)
    }
}

/// A sentence. Nothing else.
struct ShelfRow: View {
    let message: ShelfMessage
    var controller: IslandController?
    var finish: IslandFinish = .black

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
                                               panelSize: CGSize(width: proxy.size.width + 36, height: IslandLayout.barHeight + IslandLayout.shelfHeight))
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
                .lineLimit(1)
                .truncationMode(.tail)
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
        .frame(height: IslandLayout.shelfHeight)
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
