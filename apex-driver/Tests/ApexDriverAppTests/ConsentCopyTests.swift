import Testing
@testable import ApexDriverApp

/// The consent sheet must describe what this session will really do (UCU-Live §06.3).
struct ConsentCopyTests {
    @Test func screenshotsAreDisclosedOnlyWhenTheSelectedModelSeesTheWindow() {
        for on in [true, false] {
            let text = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true,
                                        supervised: true, screenshots: on)
            let details = ConsentCopy.summary(voice: .off, modelName: "Flash", decide: true, supervised: true, screenshots: on)
            #expect(text.contains("sends a screenshot of that window to Flash. It may contain private information.") == on)
            #expect(details.contains("Window screenshots to Flash") == on)
        }
    }

    @Test func autopilotIsNeverDescribedAsPerActionApproval() {
        let on = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: true)
        #expect(on.contains("without asking") && !on.contains("⌘↵ for each action"))
        #expect(on.contains("still asks before anything that looks like sending, deleting or paying"))
        #expect(ConsentCopy.summary(voice: .off, modelName: "Flash", decide: true, supervised: true, autopilot: true)
            .contains("Autopilot: acts without asking"))
        let off = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: false)
        #expect(off.contains("⌘↵ for each action") && !off.contains("without asking"))
        // Autopilot can't act where clicking isn't allowed at all.
        #expect(ConsentCopy.text(voice: .off, provider: .openai, modelName: nil, decide: false, supervised: false, autopilot: true)
            .contains("only point"))
    }

    @Test func offMeansNoMicNoModelAndOnlyPointing() {
        let t = ConsentCopy.text(voice: .off, provider: .openai, modelName: nil, decide: false, supervised: false)
        #expect(t.contains("microphone stays off") && t.contains("No model is used") && t.contains("only point"))
        #expect(t.contains("10 minutes"))
    }

    @Test func cloudVoiceNamesTheProviderAndTheWindowTextDestination() {
        let t = ConsentCopy.text(voice: .cloud, provider: .gemini, modelName: "Qwen", decide: true, supervised: true)
        #expect(t.contains("leaves this Mac for Google Gemini"))
        #expect(t.contains("sent to Qwen"))
        #expect(t.contains("only after you press ⌘↵"))
        #expect(!t.contains("stays off"))
    }

    @Test func localVoiceStaysOnThisMacAndNeverClaimsTheMicIsOff() {
        let t = ConsentCopy.text(voice: .local, provider: .openai, modelName: nil, decide: true, supervised: true)
        #expect(t.contains("on this Mac") && !t.contains("stays off") && !t.contains("leaves this Mac for"))
        // Decisions allowed but no model chosen: nothing is sent, and it says so.
        #expect(t.contains("No model is used"))
    }
}
