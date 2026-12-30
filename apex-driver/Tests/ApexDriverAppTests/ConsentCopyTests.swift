import Foundation
import Testing
@testable import ApexDriverApp

/// The consent sheet must describe what this session will really do (UCU-Live §06.3).
struct ConsentCopyTests {
    @Test func screenshotsAreDisclosedOnlyWhenTheSelectedModelSeesTheWindow() {
        for on in [true, false] {
            let text = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true,
                                        supervised: true, screenshots: on)
            let details = ConsentCopy.summary(voice: .off, modelName: "Flash", decide: true, supervised: true, screenshots: on)
            #expect(text.contains("sends Flash pictures of that window and of the other windows on that display. They may contain private information.") == on)
            #expect(details.contains("Window pictures to Flash") == on)
        }
    }

    @Test func autopilotIsNeverDescribedAsPerActionApproval() {
        let on = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: true, onlyAsked: true)
        #expect(on.contains("without asking") && !on.contains("before each action"))
        #expect(on.contains("only what you ask for") && on.contains("always waits for ⌘↵ before paying"))
        // No answer: an older Host asks before each of these, a newer one that was slow doesn't. The sheet promises neither.
        let older = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: true)
        #expect(older.contains("may send, post, delete or install without waiting for ⌘↵") && older.contains("always waits before paying"))
        #expect(!older.contains("before sending") && !older.contains("only what you ask for"))
        #expect(RuntimeSession.parseRules(Data(#"{"version":1,"state":"rules","only_asked":true}"#.utf8)).onlyAsked)
        for reply in ["", "{}", #"{"version":1,"state":"rules"}"#, #"{"version":1,"state":"profiles","only_asked":true}"#, #"{"version":2,"state":"rules","only_asked":true}"#] {
            #expect(!RuntimeSession.parseRules(Data(reply.utf8)).onlyAsked)
        }
        #expect(ConsentCopy.summary(voice: .off, modelName: "Flash", decide: true, supervised: true, autopilot: true)
            .contains("Autopilot: acts without asking"))
        let off = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: false)
        #expect(off.contains("You press ⌘↵ before each action") && !off.contains("without asking"))
        // Autopilot can't act where clicking isn't allowed at all.
        #expect(ConsentCopy.text(voice: .off, provider: .openai, modelName: nil, decide: false, supervised: false, autopilot: true)
            .contains("only point"))
    }

    @Test func onlyAnExplicitHostRuleEnablesFullAccessActions() {
        let supported = RuntimeSession.parseRules(Data(#"{"version":1,"state":"rules","only_asked":true,"full_access_actions":true}"#.utf8))
        #expect(supported.onlyAsked && supported.fullAccessActions)
        for reply in ["", "{}", #"{"version":1,"state":"rules","only_asked":true}"#,
                      #"{"version":1,"state":"rules","full_access_actions":false}"#,
                      #"{"version":1,"state":"rules","full_access_actions":1}"#,
                      #"{"version":1,"state":"rules","full_access_actions":"true"}"#,
                      #"{"version":1,"state":"profiles","full_access_actions":true}"#,
                      #"{"version":2,"state":"rules","full_access_actions":true}"#] {
            #expect(!RuntimeSession.parseRules(Data(reply.utf8)).fullAccessActions)
        }
    }

    @Test(arguments: [false, true])
    func fullAccessDisclosesPaymentsEvenWithoutAutopilot(_ autopilot: Bool) {
        let text = ConsentCopy.text(voice: .live, provider: .gemini, modelName: "Flash", decide: true,
                                    supervised: true, autopilot: autopilot, onlyAsked: true, fullAccessActions: true)
        #expect(text.contains("Gemini Live") && text.contains("including payments, without asking"))
        #expect(!text.contains("⌘↵") && text.contains("never types passwords, codes or payment details"))
        let details = ConsentCopy.summary(voice: .off, modelName: "Flash", decide: true,
                                          supervised: true, autopilot: autopilot, fullAccessActions: true)
        #expect(details.contains("Full Access") && details.contains("payments") && !details.contains("⌘↵"))
        let off = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true,
                                   supervised: false, autopilot: autopilot, fullAccessActions: true)
        #expect(off.contains("only point") && !off.contains("Full Access"))
    }

    @Test func theWholeDisplayAndWhatIsLeftOutAreSaidPlainly() {
        let t = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true)
        #expect(t.contains("names of your open apps and the names and titles of the windows on that display are sent to Flash"))
        #expect(t.contains("Password managers, security windows and ApexDriver itself are left out"))
        #expect(t.contains("switch apps and restore minimized windows"))
        for word in ["sending", "deleting", "paying", "installing", "signing in or out", "granting access", "pasting", "anything unclear"] {
            #expect(t.contains(word))
        }
        #expect(t.contains("never types passwords, codes or payment details"))
        // Pointing only: no claim that it switches or types anything.
        let points = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: false)
        #expect(!points.contains("switch apps") && points.contains("only point"))
    }

    @Test func pausingAndStoppingAreNotConfused() {
        for autopilot in [true, false] {
            let t = ConsentCopy.text(voice: .off, provider: .openai, modelName: "Flash", decide: true, supervised: true, autopilot: autopilot)
            #expect(t.contains("mouse or keyboard pauses it, and it may carry on"))
            #expect(t.contains("Escape holds it") && t.contains("Stop ends it"))
            // The Autopilot question says it with the same words.
            #expect(t.contains(ConsentCopy.takingOver) && !t.contains("at once"))
            #expect(!t.contains("Move the mouse or press Stop to end it"))
        }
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
        #expect(t.contains("You press ⌘↵ before each action"))
        #expect(!t.contains("stays off"))
    }

    @Test func localVoiceStaysOnThisMacAndNeverClaimsTheMicIsOff() {
        let t = ConsentCopy.text(voice: .local, provider: .openai, modelName: nil, decide: true, supervised: true)
        #expect(t.contains("on this Mac") && !t.contains("stays off") && !t.contains("leaves this Mac for"))
        // Decisions allowed but no model chosen: nothing is sent, and it says so.
        #expect(t.contains("No model is used"))
    }
}
