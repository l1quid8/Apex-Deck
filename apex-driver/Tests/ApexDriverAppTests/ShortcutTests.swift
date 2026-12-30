import AppKit
import Carbon.HIToolbox
import Testing
@testable import ApexDriverApp

/// Shortcut rules: a global shortcut always needs a modifier, never a bare key
/// or a lone modifier. Control-Space is a candidate only; the default stays
/// Option-Space (spec §09) with Control added in Dev to avoid collisions.
struct ShortcutTests {
    @Test func defaultShortcutMatchesBuild() {
        #expect(IslandShortcut.standard.keyCode == UInt32(kVK_Space))
        #if APEX_DRIVER_DEV
        #expect(IslandShortcut.standard.modifiers == UInt32(controlKey | optionKey))
        #else
        #expect(IslandShortcut.standard.modifiers == UInt32(optionKey))
        #endif
        #expect(IslandShortcut.standard.isUsable)
        #if APEX_DRIVER_DEV
        #expect(IslandShortcut.standard.label == "⌃⌥Space")
        #else
        #expect(IslandShortcut.standard.label == "⌥Space")
        #endif
    }

    @Test func bareKeysAndLoneModifiersAreNotUsable() {
        #expect(!IslandShortcut(keyCode: UInt32(kVK_ANSI_A), modifiers: 0).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Space), modifiers: 0).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Option), modifiers: UInt32(optionKey)).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Command), modifiers: UInt32(cmdKey)).isUsable)
        #expect(!IslandShortcut(keyCode: UInt32(kVK_RightOption), modifiers: UInt32(optionKey)).isUsable)
    }

    @Test func functionAndArrowKeysCanBeChosen() {
        #expect(IslandShortcut(keyCode: UInt32(kVK_F12), modifiers: UInt32(optionKey)).isUsable)
        #expect(IslandShortcut(keyCode: UInt32(kVK_LeftArrow), modifiers: UInt32(optionKey)).isUsable)
        #expect(IslandShortcut(keyCode: UInt32(kVK_F12), modifiers: UInt32(optionKey)).label == "⌥F12")
        #expect(IslandShortcut(keyCode: UInt32(kVK_LeftArrow), modifiers: UInt32(cmdKey)).label == "⌘←")
    }

    @Test func controlSpaceIsACandidateButNotTheDefault() {
        let controlSpace = IslandShortcut(keyCode: UInt32(kVK_Space), modifiers: UInt32(controlKey))
        #expect(controlSpace.isUsable)
        #expect(controlSpace != .standard)
        #expect(controlSpace.label == "⌃Space")
    }

    @Test func replacingAShortcutRetiresOnlyTheSuccessfulPredecessor() {
        var ids = ShortcutIDs()
        let original = ids.allocate()
        ids.current = original
        let failed = ids.allocate()
        #expect(ids.current == original)
        let replacement = ids.allocate()
        ids.current = replacement
        #expect(ids.current != original && ids.current != failed)
        ids.current = nil
        #expect(ids.allocate() != replacement)
    }

    @Test func unknownModifiersAreRejected() {
        #expect(!IslandShortcut(keyCode: UInt32(kVK_Space), modifiers: 0x4000).isUsable)
        #expect(!IslandShortcut(keyCode: 200, modifiers: UInt32(optionKey)).isUsable)
    }

    @Test func onlyEnabledMatchingSystemShortcutsConflict() {
        let shortcut = IslandShortcut.standard
        var entry: [String: Any] = [
            kHISymbolicHotKeyCode as String: NSNumber(value: shortcut.keyCode),
            kHISymbolicHotKeyModifiers as String: NSNumber(value: shortcut.modifiers),
            kHISymbolicHotKeyEnabled as String: true
        ]
        #expect(shortcut.conflicts(with: [entry]))
        entry[kHISymbolicHotKeyEnabled as String] = false
        #expect(!shortcut.conflicts(with: [entry]))
        entry[kHISymbolicHotKeyEnabled as String] = true
        entry[kHISymbolicHotKeyModifiers as String] = UInt32(cmdKey)
        #expect(!shortcut.conflicts(with: [entry]))
        entry[kHISymbolicHotKeyModifiers as String] = shortcut.modifiers
        entry[kHISymbolicHotKeyCode as String] = UInt32(kVK_Tab)
        #expect(!shortcut.conflicts(with: [entry]))
    }

    @Test func symbolicShortcutsIgnoreOnlyImplicitFn() {
        let control = UInt32(controlKey)
        let fn = UInt32(kEventKeyModifierFnMask)
        func conflicts(_ code: Int, _ flags: UInt32) -> Bool {
            let shortcut = IslandShortcut(keyCode: UInt32(code), modifiers: control)
            return shortcut.conflicts(with: [[
                kHISymbolicHotKeyCode as String: shortcut.keyCode,
                kHISymbolicHotKeyModifiers as String: flags,
                kHISymbolicHotKeyEnabled as String: true
            ]])
        }

        for code in [kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow,
                     kVK_F1, kVK_F8, kVK_F12, kVK_F13, kVK_F20,
                     kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown, kVK_ForwardDelete, kVK_Help] {
            #expect(conflicts(code, control | fn))
            #expect(conflicts(code, control))
            #expect(!conflicts(code, control | fn | UInt32(shiftKey)))
        }
        for code in [kVK_ANSI_F, kVK_ANSI_1, kVK_Space, kVK_Delete] {
            #expect(!conflicts(code, control | fn))
            #expect(conflicts(code, control))
        }
    }

    /// Opt in on a logged-in Mac. Never claim global shortcuts in unattended CI.
    @Test(.enabled(if: ProcessInfo.processInfo.environment["APEX_TEST_GLOBAL_SHORTCUTS"] == "1"))
    @MainActor func competingProcessCannotDisplaceExistingShortcut() throws {
        _ = NSApplication.shared
        let holder = Process()
        holder.executableURL = URL(fileURLWithPath: "/usr/bin/swift")
        holder.arguments = ["-e", """
            import AppKit
            import Carbon.HIToolbox
            _ = NSApplication.shared
            var key: EventHotKeyRef?
            let status = RegisterEventHotKey(UInt32(kVK_F11), UInt32(controlKey | shiftKey | optionKey | cmdKey),
                EventHotKeyID(signature: 0x54535431, id: 42), GetApplicationEventTarget(),
                UInt32(kEventHotKeyExclusive), &key)
            guard status == noErr, let key else { exit(1) }
            print("ready")
            fflush(stdout)
            var input = pollfd(fd: STDIN_FILENO, events: Int16(POLLIN), revents: 0)
            _ = poll(&input, 1, 5000)
            UnregisterEventHotKey(key)
            """]
        let release = Pipe(), ready = Pipe()
        holder.standardInput = release
        holder.standardOutput = ready
        try holder.run()
        defer { if holder.isRunning { holder.terminate() } }
        var output = pollfd(fd: ready.fileHandleForReading.fileDescriptor, events: Int16(POLLIN), revents: 0)
        try #require(poll(&output, 1, 15000) == 1)
        try #require(ready.fileHandleForReading.availableData == Data("ready\n".utf8))

        let registrar = ShortcutRegistrar {}
        defer { registrar.unregister() }
        let modifiers = UInt32(controlKey | shiftKey | optionKey | cmdKey)
        let original = IslandShortcut(keyCode: UInt32(kVK_F12), modifiers: modifiers)
        let occupied = IslandShortcut(keyCode: UInt32(kVK_F11), modifiers: modifiers)
        try #require(registrar.register(original) == .registered)
        #expect(registrar.register(occupied) == .taken)
        #expect(registrar.current == original)
        try release.fileHandleForWriting.close()
        holder.waitUntilExit()
        try #require(holder.terminationStatus == 0)
        #expect(registrar.register(occupied) == .registered)
        #expect(registrar.current == occupied)
    }
}
