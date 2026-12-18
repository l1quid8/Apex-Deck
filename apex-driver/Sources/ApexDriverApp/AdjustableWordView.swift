import AppKit
import SwiftUI

/// Pure drag math and message sequencing for one By Feel word. No AppKit, so
/// the rules are testable: begin on drag start, `set` coalesced to ≤ 12 Hz,
/// `end` on release inside the Island, `revert` on cancel or release outside.
struct DialGesture {
    enum Output: Equatable { case begin, set(Double), end, revert }

    static let minInterval: TimeInterval = 1.0 / 12
    /// Full range per word-width of horizontal travel, times this factor.
    static let defaultSensitivity = 1.0

    let state: DialState
    let wordWidth: Double
    let sensitivity: Double
    private(set) var current: Double
    private var started = false
    private var lastSent: Double?
    private var lastSetAt: TimeInterval?

    init(state: DialState, wordWidth: Double, sensitivity: Double = defaultSensitivity) {
        self.state = state
        self.wordWidth = max(wordWidth, 1)
        self.sensitivity = sensitivity
        current = state.value
    }

    var isActive: Bool { started }

    func value(forTranslation dx: Double) -> Double {
        let span = state.max - state.min
        let raw = state.value + dx / wordWidth * span * sensitivity
        return Swift.min(state.max, Swift.max(state.min, raw))
    }

    /// Where the word sits in its range, 0…1 (for the peek marker and meter).
    static func fraction(_ value: Double, in state: DialState) -> Double {
        let span = state.max - state.min
        guard span > 0 else { return 0 }
        return Swift.min(1, Swift.max(0, (value - state.min) / span))
    }

    mutating func start() -> [Output] {
        guard !started else { return [] }
        started = true
        return [.begin]
    }

    mutating func move(translation dx: Double, at now: TimeInterval) -> [Output] {
        guard started else { return [] }
        current = value(forTranslation: dx)
        guard current != lastSent else { return [] }
        if let lastSetAt, now - lastSetAt < Self.minInterval { return [] }
        lastSetAt = now
        lastSent = current
        return [.set(current)]
    }

    /// Follow the finger without sending (used to flush the final position).
    mutating func track(translation dx: Double) {
        if started { current = value(forTranslation: dx) }
    }

    /// Release. Inside the panel commits (flushing a coalesced value first);
    /// outside it reverts to the value the drag started from.
    mutating func finish(insidePanel: Bool) -> [Output] {
        guard started else { return [] }
        started = false
        guard insidePanel else { return [.revert] }
        var out: [Output] = []
        if current != lastSent, current != state.value { out.append(.set(current)) }
        out.append(.end)
        return out
    }

    /// Esc, loss of the phase, or any other cancel.
    mutating func cancel() -> [Output] {
        guard started else { return [] }
        started = false
        return [.revert]
    }
}

/// One draggable word. Drags start only inside the Island panel (this view is
/// part of it). The panel is non-key, so Esc is a best effort via a local
/// monitor; release outside the panel always reverts.
struct AdjustableWordView: View {
    let text: String
    let dial: DialState
    @Bindable var controller: IslandController
    let panelSize: CGSize

    @State private var gesture: DialGesture?
    @State private var width: CGFloat = 1
    @State private var displayed: Double?
    /// Where the last kept drag left the control, so a second drag starts there instead of
    /// snapping back to the reading the word arrived with.
    @State private var committed: Double?
    @State private var keys: Any?
    @State private var peeking = false

    private var shown: Double { displayed ?? base.value }
    private var base: DialState {
        guard let committed else { return dial }
        return DialState(ref: dial.ref, view: dial.view, value: committed, min: dial.min, max: dial.max)
    }

    var body: some View {
        Text(text)
            .font(.system(size: 13.5, weight: .medium))
            .foregroundStyle(IslandView.local)
            .underline(true, color: IslandView.local.opacity(0.55))
            .background(GeometryReader { proxy in
                Color.clear.onAppear { width = proxy.size.width }
                    .onChange(of: proxy.size.width) { _, next in width = next }
            })
            .overlay(alignment: .bottomLeading) { peekMarker }
            .contentShape(.rect)
            .gesture(drag)
            .onContinuousHover { _ in peeking = Self.optionHeld && controller.model.canPeek }
            .onChange(of: controller.model.canAdjust) { _, allowed in if !allowed { cancel() } }
            .onDisappear { cancel() }
            .accessibilityLabel(text)
            .accessibilityAdjustableAction { direction in
                let step = (dial.max - dial.min) / 10
                let target = direction == .increment ? base.value + step : base.value - step
                let next = Swift.min(dial.max, Swift.max(dial.min, target))
                guard controller.model.canAdjust else { return }
                controller.nudge(dial, to: next)
                committed = next
            }
    }

    static var optionHeld: Bool { NSEvent.modifierFlags.contains(.option) }

    /// A small tick where the word was before the drag. No numbers.
    @ViewBuilder private var peekMarker: some View {
        if peeking, controller.model.canPeek {
            let f = DialGesture.fraction(dial.value, in: dial)
            Capsule().fill(.white.opacity(0.7)).frame(width: 2, height: 6)
                .offset(x: max(0, (width - 2) * f), y: 3)
                .accessibilityHidden(true)
        }
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 2, coordinateSpace: .named("island"))
            .onChanged { value in
                guard controller.model.canAdjust else { return }
                if gesture == nil {
                    var g = DialGesture(state: base, wordWidth: Double(width))
                    send(g.start())
                    gesture = g
                    installKeys()
                }
                peeking = Self.optionHeld && controller.model.canPeek
                if var g = gesture {
                    send(g.move(translation: Double(value.translation.width),
                                at: ProcessInfo.processInfo.systemUptime))
                    displayed = g.current
                    gesture = g
                }
            }
            .onEnded { value in
                guard var g = gesture else { return }
                let inside = CGRect(origin: .zero, size: panelSize).contains(value.location)
                g.track(translation: Double(value.translation.width))
                let outputs = g.finish(insidePanel: inside)
                send(outputs)
                if outputs.last == .end { committed = g.current }
                gesture = nil
                displayed = nil
                removeKeys()
            }
    }

    private func cancel() {
        guard var g = gesture else { removeKeys(); return }
        send(g.cancel())
        gesture = nil
        displayed = nil
        removeKeys()
    }

    private func send(_ outputs: [DialGesture.Output]) {
        for output in outputs { controller.dial(output, for: dial) }
    }

    private func installKeys() {
        guard keys == nil else { return }
        keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == 53 { cancel(); return nil }
            return event
        }
    }

    private func removeKeys() {
        if let keys { NSEvent.removeMonitor(keys) }
        keys = nil
    }
}
