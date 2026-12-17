import Carbon.HIToolbox
import Testing
@testable import ApexDriverApp

/// The key-capture rules: only Escape and, during a confirm cue,
/// Command-Return are ever consumed, and only while the session needs them.
/// Everything else must pass through untouched (spec §06, §09, V04).
struct KeyCaptureTests {
    @Test func escapeIsCapturedOnlyWhileASessionNeedsIt() {
        for phase in [IslandPhase.reserving, .ready, .paused, .typing, .reviewing] {
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Escape), flags: [], phase: phase) == .escape)
            #expect(KeyRules.captures(phase: phase))
        }
        for phase in [IslandPhase.idle, .consent, .ended] {
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Escape), flags: [], phase: phase) == .pass)
            #expect(!KeyRules.captures(phase: phase))
        }
    }

    @Test func modifiedEscapePassesThrough() {
        for flags in [KeyFlags.command, .option, .control, .shift, [.command, .option]] {
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Escape), flags: flags, phase: .ready) == .pass)
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Escape), flags: flags, phase: .reviewing) == .pass)
        }
    }

    @Test func commandReturnIsOnlyForAConfirmCue() {
        #expect(KeyRules.decision(keyCode: UInt32(kVK_Return), flags: .command, phase: .reviewing) == .confirm)
        for phase in [IslandPhase.reserving, .ready, .paused, .typing, .consent, .idle, .ended] {
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Return), flags: .command, phase: phase) == .pass)
        }
        #expect(KeyRules.decision(keyCode: UInt32(kVK_Return), flags: [], phase: .reviewing) == .pass)
        #expect(KeyRules.decision(keyCode: UInt32(kVK_Return), flags: [.command, .shift], phase: .reviewing) == .pass)
    }

    @Test func everyOtherKeyPassesThrough() {
        let phases: [IslandPhase] = [.idle, .reserving, .consent, .ready, .paused, .typing, .reviewing, .ended]
        for phase in phases {
            #expect(KeyRules.decision(keyCode: UInt32(kVK_ANSI_A), flags: [], phase: phase) == .pass)
            #expect(KeyRules.decision(keyCode: UInt32(kVK_Space), flags: [], phase: phase) == .pass)
            #expect(KeyRules.decision(keyCode: UInt32(kVK_ANSI_Comma), flags: .command, phase: phase) == .pass)
        }
    }
}
