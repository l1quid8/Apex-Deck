import AppKit
import Carbon.HIToolbox

/// One global shortcut. Option+Space by default; the user can pick another.
/// Nothing here changes a system shortcut, it only reports what is taken.
struct IslandShortcut: Equatable, Sendable {
    static let standard = IslandShortcut(keyCode: UInt32(kVK_Space),
                                         modifiers: UInt32(optionKey))

    let keyCode: UInt32
    let modifiers: UInt32

    /// Only Option, Command, Control and Shift count, and at least one is
    /// required so a bare key can never be taken from normal typing.
    static let allowed: UInt32 = UInt32(cmdKey | optionKey | controlKey | shiftKey)
    /// Pure modifier keys and Caps Lock are not keys of their own.
    static let modifierKeys: Set<UInt32> = [
        UInt32(kVK_Command), UInt32(kVK_Shift), UInt32(kVK_CapsLock),
        UInt32(kVK_Option), UInt32(kVK_Control),
        UInt32(kVK_RightCommand), UInt32(kVK_RightShift),
        UInt32(kVK_RightOption), UInt32(kVK_RightControl), UInt32(kVK_Function)
    ]

    var isUsable: Bool {
        guard modifiers & Self.allowed != 0, modifiers & ~Self.allowed == 0 else { return false }
        guard keyCode < 128 else { return false }
        return !Self.modifierKeys.contains(keyCode)
    }

    var label: String {
        var text = ""
        if modifiers & UInt32(controlKey) != 0 { text += "⌃" }
        if modifiers & UInt32(optionKey) != 0 { text += "⌥" }
        if modifiers & UInt32(shiftKey) != 0 { text += "⇧" }
        if modifiers & UInt32(cmdKey) != 0 { text += "⌘" }
        return text + Self.name(keyCode)
    }

    /// Recognised from a key event. Returns nil for modifier-only or unknown keys.
    static func from(_ event: NSEvent) -> IslandShortcut? {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var modifiers: UInt32 = 0
        if flags.contains(.control) { modifiers |= UInt32(controlKey) }
        if flags.contains(.option) { modifiers |= UInt32(optionKey) }
        if flags.contains(.shift) { modifiers |= UInt32(shiftKey) }
        if flags.contains(.command) { modifiers |= UInt32(cmdKey) }
        let shortcut = IslandShortcut(keyCode: UInt32(event.keyCode), modifiers: modifiers)
        return shortcut.isUsable ? shortcut : nil
    }

    private static func name(_ code: UInt32) -> String {
        switch Int(code) {
        case kVK_Space: return "Space"
        case kVK_Return: return "Return"
        case kVK_Tab: return "Tab"
        case kVK_Escape: return "Esc"
        case kVK_Delete: return "Delete"
        case kVK_LeftArrow: return "←"
        case kVK_RightArrow: return "→"
        case kVK_UpArrow: return "↑"
        case kVK_DownArrow: return "↓"
        case kVK_F1: return "F1"
        case kVK_F2: return "F2"
        case kVK_F3: return "F3"
        case kVK_F4: return "F4"
        case kVK_F5: return "F5"
        case kVK_F6: return "F6"
        case kVK_F7: return "F7"
        case kVK_F8: return "F8"
        case kVK_F9: return "F9"
        case kVK_F10: return "F10"
        case kVK_F11: return "F11"
        case kVK_F12: return "F12"
        default:
            let source = TISCopyCurrentKeyboardLayoutInputSource().takeRetainedValue()
            guard let raw = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else {
                return "Key"
            }
            let layout = Unmanaged<CFData>.fromOpaque(raw).takeUnretainedValue() as Data
            var dead: UInt32 = 0
            var length = 0
            var units = [UniChar](repeating: 0, count: 4)
            let status = layout.withUnsafeBytes { buffer -> OSStatus in
                guard let table = buffer.bindMemory(to: UCKeyboardLayout.self).baseAddress else {
                    return OSStatus(-1)
                }
                return UCKeyTranslate(table, UInt16(code), UInt16(kUCKeyActionDisplay), 0,
                                      UInt32(LMGetKbdType()), OptionBits(kUCKeyTranslateNoDeadKeysBit),
                                      &dead, 4, &length, &units)
            }
            guard status == noErr, length > 0 else { return "Key" }
            return String(utf16CodeUnits: units, count: length).uppercased()
        }
    }
}

/// Keeps exactly one global hot key registered, and says so when it fails.
@MainActor
final class ShortcutRegistrar {
    enum Result: Equatable { case registered, taken, invalid }

    private(set) var current: IslandShortcut?
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private let action: () -> Void

    init(action: @escaping () -> Void) {
        self.action = action
    }

    /// Another app, or macOS itself, holding the shortcut shows up here as `.taken`.
    /// We never try to change the other app's setting.
    func register(_ shortcut: IslandShortcut) -> Result {
        unregister()
        guard shortcut.isUsable else { return .invalid }
        var reference: EventHotKeyRef?
        let identifier = EventHotKeyID(signature: OSType(0x4150_4452), id: 1) // "APDR"
        let status = RegisterEventHotKey(shortcut.keyCode, shortcut.modifiers, identifier,
                                         GetApplicationEventTarget(), 0, &reference)
        guard status == noErr, let reference else { return .taken }
        if handler == nil {
            var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard),
                                     eventKind: UInt32(kEventHotKeyPressed))
            let box = Unmanaged.passUnretained(self).toOpaque()
            InstallEventHandler(GetApplicationEventTarget(), { _, _, user in
                guard let user else { return OSStatus(eventNotHandledErr) }
                let registrar = Unmanaged<ShortcutRegistrar>.fromOpaque(user).takeUnretainedValue()
                MainActor.assumeIsolated { registrar.action() }
                return noErr
            }, 1, &spec, box, &handler)
        }
        hotKey = reference
        current = shortcut
        return .registered
    }

    func unregister() {
        if let hotKey { UnregisterEventHotKey(hotKey) }
        hotKey = nil
        current = nil
    }
}

/// Local key view used while the user is choosing a new shortcut. It draws the
/// shortcut it currently holds so the choice is visible before the window
/// closes. Cross-app conflicts come from `ShortcutRegistrar.register` returning
/// `.taken`.
@MainActor
final class ShortcutField: NSView {
    var shortcut: IslandShortcut = .standard {
        didSet { needsDisplay = true }
    }
    private(set) var recording = false
    var onChange: ((IslandShortcut) -> Void)?

    override var acceptsFirstResponder: Bool { true }
    override var intrinsicContentSize: NSSize { NSSize(width: 180, height: 36) }

    func startRecording() {
        recording = true
        window?.makeFirstResponder(self)
    }

    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 1, dy: 1), xRadius: 8, yRadius: 8)
        NSColor.controlBackgroundColor.setFill()
        path.fill()
        NSColor.separatorColor.setStroke()
        path.lineWidth = recording ? 2 : 1
        path.stroke()
        let text = shortcut.label as NSString
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 13, weight: .medium),
            .foregroundColor: NSColor.labelColor
        ]
        let size = text.size(withAttributes: attributes)
        text.draw(at: NSPoint(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2),
                  withAttributes: attributes)
    }

    override func keyDown(with event: NSEvent) {
        guard recording else { return super.keyDown(with: event) }
        if event.keyCode == UInt16(kVK_Escape), event.modifierFlags.intersection(.deviceIndependentFlagsMask).isEmpty {
            recording = false
            onChange?(shortcut)
            return
        }
        guard let next = IslandShortcut.from(event) else { return }
        shortcut = next
        recording = false
        onChange?(next)
    }
}
