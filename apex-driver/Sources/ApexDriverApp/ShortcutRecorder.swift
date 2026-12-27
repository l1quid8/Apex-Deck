import AppKit
import Carbon.HIToolbox

/// One global shortcut. Option+Space by default (Control+Option+Space in a dev build, so one
/// press never opens both apps); the user can pick another.
/// Nothing here changes a system shortcut, it only reports what is taken.
struct IslandShortcut: Equatable, Sendable {
    static let standard = IslandShortcut(keyCode: UInt32(kVK_Space),
                                         modifiers: UInt32(DriverBuild.dev ? controlKey | optionKey : optionKey))

    let keyCode: UInt32
    let modifiers: UInt32

    /// Only Option, Command, Control and Shift count.
    static let allowed: UInt32 = UInt32(cmdKey | optionKey | controlKey | shiftKey)

    /// Pure modifier keys and Caps Lock are not keys of their own.
    static let modifierKeys: Set<UInt32> = [
        UInt32(kVK_Command), UInt32(kVK_Shift), UInt32(kVK_CapsLock),
        UInt32(kVK_Option), UInt32(kVK_Control),
        UInt32(kVK_RightCommand), UInt32(kVK_RightShift),
        UInt32(kVK_RightOption), UInt32(kVK_RightControl), UInt32(kVK_Function)
    ]

    var isUsable: Bool {
        keyCode < 128 && !Self.modifierKeys.contains(keyCode) && keyCode != UInt32(kVK_Escape)
            && modifiers & ~Self.allowed == 0 && modifiers & UInt32(cmdKey | optionKey | controlKey) != 0
            && !(keyCode == UInt32(kVK_Return) && modifiers == UInt32(cmdKey))
    }

    // macOS can include Fn on these keys even when Globe wasn't pressed.
    // On ordinary keys Globe is a distinct shortcut, so preserve every flag.
    private static let implicitFnKeys: Set<Int> = [
        kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow,
        kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown, kVK_ForwardDelete, kVK_Help,
        kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10,
        kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20
    ]

    func conflicts(with symbolicKeys: [[String: Any]]) -> Bool {
        let implicit = Self.implicitFnKeys.contains(Int(keyCode)) ? UInt32(kEventKeyModifierFnMask) : 0
        return symbolicKeys.contains { entry in
            guard entry[kHISymbolicHotKeyEnabled as String] as? Bool == true,
                  entry[kHISymbolicHotKeyCode as String] as? UInt32 == keyCode,
                  let flags = entry[kHISymbolicHotKeyModifiers as String] as? UInt32 else { return false }
            return flags & ~implicit == modifiers
        }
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
                                      UInt32(LMGetKbdType()), OptionBits(kUCKeyTranslateNoDeadKeysMask),
                                      &dead, 4, &length, &units)
            }
            guard status == noErr, length > 0 else { return "Key" }
            return String(utf16CodeUnits: units, count: length).uppercased()
        }
    }
}

/// A failed replacement keeps the old binding alive. Queued events for
/// retired registrations must never invoke the new shortcut.
struct ShortcutIDs {
    private var last: UInt32 = 0
    var current: UInt32?

    mutating func allocate() -> UInt32 {
        last &+= 1
        return last
    }
}

/// Keeps exactly one global hot key registered, and says so when it fails.
@MainActor
final class ShortcutRegistrar {
    enum Result: Equatable { case registered, taken, invalid }

    private(set) var current: IslandShortcut?
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private var ids = ShortcutIDs()
    private let action: () -> Void

    init(action: @escaping () -> Void) {
        self.action = action
    }

    /// Check macOS preferences separately. Carbon can accept a shared registration
    /// even when an exclusive owner will receive every press. Other apps' shared
    /// registrations and event taps are not reliably discoverable.
    func register(_ shortcut: IslandShortcut) -> Result {
        if current == shortcut { return .registered }
        guard shortcut.isUsable else { return .invalid }
        var keys: Unmanaged<CFArray>?
        guard CopySymbolicHotKeys(&keys) == noErr,
              let entries = keys?.takeRetainedValue() as? [[String: Any]] else { return .invalid }
        guard !shortcut.conflicts(with: entries) else { return .taken }
        var reference: EventHotKeyRef?
        let identifier = EventHotKeyID(signature: OSType(0x4150_4452), id: ids.allocate()) // "APDR"
        let status = RegisterEventHotKey(shortcut.keyCode, shortcut.modifiers, identifier,
                                         GetApplicationEventTarget(), UInt32(kEventHotKeyExclusive), &reference)
        if status == eventHotKeyExistsErr { return .taken }
        guard status == noErr, let reference else { return .invalid }
        if handler == nil {
            var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard),
                                     eventKind: UInt32(kEventHotKeyPressed))
            let box = Unmanaged.passUnretained(self).toOpaque()
            let installed = InstallEventHandler(GetApplicationEventTarget(), { _, event, user in
                var key = EventHotKeyID()
                guard let user, let event,
                      GetEventParameter(event, EventParamName(kEventParamDirectObject),
                                        EventParamType(typeEventHotKeyID), nil,
                                        MemoryLayout<EventHotKeyID>.size, nil, &key) == noErr,
                      key.signature == 0x4150_4452 else { return OSStatus(eventNotHandledErr) }
                let registrar = Unmanaged<ShortcutRegistrar>.fromOpaque(user).takeUnretainedValue()
                let id = key.id
                return MainActor.assumeIsolated {
                    guard registrar.ids.current == id else { return OSStatus(eventNotHandledErr) }
                    registrar.action()
                    return noErr
                }
            }, 1, &spec, box, &handler)
            guard installed == noErr else {
                UnregisterEventHotKey(reference)
                return .invalid
            }
        }
        ids.current = identifier.id
        if let hotKey { UnregisterEventHotKey(hotKey) }
        hotKey = reference
        current = shortcut
        return .registered
    }

    func unregister() {
        ids.current = nil
        if let hotKey { UnregisterEventHotKey(hotKey) }
        if let handler { RemoveEventHandler(handler) }
        handler = nil
        hotKey = nil
        current = nil
    }
}

@MainActor
final class ShortcutField: NSView {
    var onChange: ((IslandShortcut?) -> Void)?
    override var acceptsFirstResponder: Bool { true }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == UInt16(kVK_Escape) {
            onChange?(nil)
        } else if let next = IslandShortcut.from(event) {
            onChange?(next)
        } else {
            NSSound.beep()
        }
    }
}
