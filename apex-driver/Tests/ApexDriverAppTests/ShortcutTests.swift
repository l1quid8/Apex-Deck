import Carbon.HIToolbox
import Testing
@testable import ApexDriverApp

/// Shortcut rules: a global shortcut always needs a modifier, never a bare key
/// or a lone modifier. Control-Space is a candidate only; the default stays
/// Option-Space (spec §09).
struct ShortcutTests {
    @Test func defaultShortcutIsOptionSpace() {
        #expect(IslandShortcut.standard.keyCode == UInt32(kVK_Space))
        #expect(IslandShortcut.standard.modifiers == UInt32(optionKey))
        #expect(IslandShortcut.standard.isUsable)
        #expect(IslandShortcut.standard.label == "⌥Space")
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
}
