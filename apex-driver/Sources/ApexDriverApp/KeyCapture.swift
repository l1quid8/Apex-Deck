import AppKit
import Carbon.HIToolbox
import CoreGraphics

/// The modifier keys the rules care about, in a form both AppKit and
/// CoreGraphics events can be mapped into. Pure, so rules can be tested
/// without a tap or a window.
struct KeyFlags: OptionSet, Equatable, Sendable {
    let rawValue: UInt8

    static let command = KeyFlags(rawValue: 1 << 0)
    static let option = KeyFlags(rawValue: 1 << 1)
    static let control = KeyFlags(rawValue: 1 << 2)
    static let shift = KeyFlags(rawValue: 1 << 3)

    init(rawValue: UInt8) { self.rawValue = rawValue }

    init(_ flags: NSEvent.ModifierFlags) {
        var value: UInt8 = 0
        let wanted = flags.intersection(.deviceIndependentFlagsMask)
        if wanted.contains(.command) { value |= Self.command.rawValue }
        if wanted.contains(.option) { value |= Self.option.rawValue }
        if wanted.contains(.control) { value |= Self.control.rawValue }
        if wanted.contains(.shift) { value |= Self.shift.rawValue }
        self.init(rawValue: value)
    }

    init(_ flags: CGEventFlags) {
        var value: UInt8 = 0
        if flags.contains(.maskCommand) { value |= Self.command.rawValue }
        if flags.contains(.maskAlternate) { value |= Self.option.rawValue }
        if flags.contains(.maskControl) { value |= Self.control.rawValue }
        if flags.contains(.maskShift) { value |= Self.shift.rawValue }
        self.init(rawValue: value)
    }
}

/// What a key press means to the session.
enum KeyDecision: Equatable, Sendable {
    case pass
    case escape
    case confirm
}

/// Only these keys may ever be consumed (spec §06, §09, hud-by-feel.md).
/// Bare Escape while a session is starting, live or reviewing: first one
/// inhibits, two in a row stop. Command-Return only while a confirm cue is
/// pending. Everything else passes through untouched.
enum KeyRules {
    static let capturedPhases: [IslandPhase] = [.reserving, .ready, .paused, .typing, .reviewing]

    /// Capture is installed only while one of the captured phases is showing.
    static func captures(phase: IslandPhase) -> Bool { capturedPhases.contains(phase) }

    static func decision(keyCode: UInt32, flags: KeyFlags, phase: IslandPhase) -> KeyDecision {
        if keyCode == UInt32(kVK_Escape), flags.isEmpty, capturedPhases.contains(phase) {
            return .escape
        }
        if keyCode == UInt32(kVK_Return), flags == .command, phase == .reviewing {
            return .confirm
        }
        return .pass
    }
}

/// Session-scoped key capture. When the app is already trusted for
/// Accessibility it installs a key-down tap on the login session and consumes
/// exactly the keys `KeyRules` allows. Otherwise it falls back to a local
/// monitor, which only sees keys while ApexDriver itself is active. It never
/// asks for a permission, and every other key passes through untouched.
@MainActor
final class KeyCapture {
    /// True when the global tap is installed, false when only the local monitor is.
    private(set) var isGlobal = false

    private let phase: @MainActor () -> IslandPhase
    private let onEscape: @MainActor () -> Void
    private let onConfirm: @MainActor () -> Void

    // Only touched on the main actor, except for the final cleanup in deinit,
    // which runs when no reference can still call back.
    private nonisolated(unsafe) var tap: CFMachPort?
    private nonisolated(unsafe) var source: CFRunLoopSource?
    private nonisolated(unsafe) var local: Any?
    private var active = false

    init(phase: @escaping @MainActor () -> IslandPhase,
         onEscape: @escaping @MainActor () -> Void,
         onConfirm: @escaping @MainActor () -> Void) {
        self.phase = phase
        self.onEscape = onEscape
        self.onConfirm = onConfirm
    }

    /// A tap that outlives its owner would call back into freed memory, so the
    /// capture always takes its tap and monitor with it.
    deinit {
        if let tap {
            CGEvent.tapEnable(tap: tap, enable: false)
            CFMachPortInvalidate(tap)
        }
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let local { NSEvent.removeMonitor(local) }
    }

    /// Installs or removes capture. Safe to call after every state change.
    func setActive(_ wanted: Bool) {
        guard wanted != active else { return }
        active = wanted
        if wanted { install() } else { uninstall() }
    }

    private func install() {
        if let tap = makeTap() {
            self.tap = tap
            isGlobal = true
            return
        }
        isGlobal = false
        local = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self else { return event }
            return self.handleLocal(event) ? nil : event
        }
    }

    private func uninstall() {
        if let tap {
            CGEvent.tapEnable(tap: tap, enable: false)
            CFMachPortInvalidate(tap)
            self.tap = nil
        }
        if let source {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes)
            self.source = nil
        }
        if let local {
            NSEvent.removeMonitor(local)
            self.local = nil
        }
        isGlobal = false
    }

    private func makeTap() -> CFMachPort? {
        let mask = CGEventMask(1 << CGEventType.keyDown.rawValue)
        guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap,
                                          place: .headInsertEventTap,
                                          options: .defaultTap,
                                          eventsOfInterest: mask,
                                          callback: keyTapCallback,
                                          userInfo: Unmanaged.passUnretained(self).toOpaque()) else {
            return nil
        }
        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        self.source = source
        return tap
    }

    /// The tap callback runs on the main run loop, so it can act on the model
    /// synchronously and tell the system whether to swallow the event.
    fileprivate func handleTap(type: CGEventType, keyCode: UInt32, flags: KeyFlags) -> Bool {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            return false
        }
        guard type == .keyDown else { return false }
        return act(KeyRules.decision(keyCode: keyCode, flags: flags, phase: phase()))
    }

    private func handleLocal(_ event: NSEvent) -> Bool {
        let decision = KeyRules.decision(keyCode: UInt32(event.keyCode),
                                         flags: KeyFlags(event.modifierFlags),
                                         phase: phase())
        return act(decision)
    }

    private func act(_ decision: KeyDecision) -> Bool {
        switch decision {
        case .pass:
            return false
        case .escape:
            onEscape()
            return true
        case .confirm:
            onConfirm()
            return true
        }
    }
}

/// C callback for the event tap. Extracts plain values first, then hops to the
/// main actor for the decision, and swallows the event only when told to.
private func keyTapCallback(proxy: CGEventTapProxy,
                            type: CGEventType,
                            event: CGEvent,
                            refcon: UnsafeMutableRawPointer?) -> Unmanaged<CGEvent>? {
    guard let refcon else { return Unmanaged.passUnretained(event) }
    let keyCode = UInt32(event.getIntegerValueField(.keyboardEventKeycode) & 0xFFFF)
    let flags = KeyFlags(event.flags)
    let capture = Unmanaged<KeyCapture>.fromOpaque(refcon).takeUnretainedValue()
    let consume = MainActor.assumeIsolated {
        capture.handleTap(type: type, keyCode: keyCode, flags: flags)
    }
    return consume ? nil : Unmanaged.passUnretained(event)
}
