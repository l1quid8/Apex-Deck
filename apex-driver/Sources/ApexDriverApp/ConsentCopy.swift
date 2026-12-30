import Foundation

/// The per-session consent sheet, built from what this session will really do (UCU-Live §06.3):
/// the lifetime, the voice path, whether any text leaves the Mac and for where, and what may act.
enum ConsentCopy {
    static let sessionMinutes = 10
    static let takingOver = "Using the mouse or keyboard pauses it, and it may carry on a few seconds after you stop. Escape holds it until you tell it to go on. Stop ends it."
    static let takingOverLive = "Mute, pause or takeover ends Live."
    /// Without Autopilot or Full Access every one of these waits.
    static let eachAction = "sending, deleting, paying, installing, signing in or out, granting access, pasting or anything unclear"
    /// With Autopilot, what you ask for is the permission. Paying is the one thing that always shows a card.
    static let onlyWhatYouAsk = "It sends, posts, deletes or installs only what you ask for, and always waits for ⌘↵ before paying."
    static let fullAccessRule = "With Full Access, this driver can carry out requested actions, including payments, without asking for confirmation, even when Autopilot is off."

    /// The Host didn't say which rule it goes by. An older one asks before anything with an effect of its own; a newer one
    /// that didn't answer in time doesn't. This is true of both.
    static let ruleUnknown = "Depending on your version of Apex Deck, it may send, post, delete or install without waiting for ⌘↵. It always waits before paying."

    /// `onlyAsked`: the Host in use says that it does only what the person asked for.
    static func autopilotRule(onlyAsked: Bool) -> String { onlyAsked ? onlyWhatYouAsk : ruleUnknown }

    static func text(voice: VoiceMode, provider: CloudProvider, modelName: String?,
                     decide: Bool, supervised: Bool, screenshots: Bool = false, autopilot: Bool = false,
                     onlyAsked: Bool = false, fullAccessActions: Bool = false) -> String {
        var lines = ["This preview reserves the desktop for up to \(sessionMinutes) minutes."]
        switch voice {
        case .off: lines.append("The microphone stays off.")
        case .local: lines.append("The microphone listens and is turned into text on this Mac.")
        case .live:
            lines.append("Google Gemini Live receives continuous microphone audio, including background sounds, and video of eligible windows on your main display, including newly opened ones. Private content may be visible. Google API charges and data policies apply. ApexDriver does not save this feed.")
            lines.append("Speak to interrupt and give a correction. This Mac recognizes the words. Gemini can stop actions but cannot approve them. \(takingOverLive)")
        case .cloud:
            let name = provider == .openai ? "OpenAI" : "Google Gemini"
            lines.append("The microphone is on, and your speech leaves this Mac for \(name) to be turned into text.")
        }
        if decide, let modelName, !modelName.isEmpty {
            // The planner sees one display, not one window: say exactly what goes, and what is left out.
            lines.append("To decide each step, what you ask, the words in the window it is working in, the names of your open apps and the names and titles of the windows on that display are sent to \(modelName).")
            if screenshots { lines.append("It also sends \(modelName) pictures of that window and of the other windows on that display. They may contain private information.") }
            lines.append("Password managers, security windows and ApexDriver itself are left out of the app list, window list and pictures.")
        } else {
            lines.append("No model is used, and no window text leaves this Mac.")
        }
        // Autopilot ("Act without asking") is the person's own switch; the sheet says what it really means.
        if !(decide && supervised) {
            lines.append("It cannot click or type; it can only point.")
        } else {
            if fullAccessActions {
                lines.append(fullAccessRule)
            } else {
                lines.append(autopilot
                    ? "Autopilot is on: it clicks, types, switches apps and restores minimized windows without asking. \(autopilotRule(onlyAsked: onlyAsked))"
                    : "It can click, type, switch apps and restore minimized windows. You press ⌘↵ before each action, including \(eachAction).")
            }
            lines.append("It never types passwords, codes or payment details.")
            if voice != .live { lines.append(takingOver) }
        }
        return lines.joined(separator: " ")
    }

    /// One short line for the Island's details: what is on right now.
    static func summary(voice: VoiceMode, modelName: String?, decide: Bool, supervised: Bool, screenshots: Bool = false,
                        autopilot: Bool = false, fullAccessActions: Bool = false) -> String {
        let mic: String
        switch voice {
        case .off: mic = "Microphone off"
        case .local: mic = "Microphone on this Mac"
        case .live: mic = "Screen and mic to Gemini Live"
        case .cloud: mic = "Microphone to the cloud"
        }
        let model = decide && modelName?.isEmpty == false
            ? (screenshots ? "Window pictures to \(modelName ?? "the model")" : "Model decides") : "No model"
        let acts: String
        if !(decide && supervised) { acts = "Points only" }
        else if fullAccessActions { acts = "Full Access including payments without prompts" }
        else { acts = autopilot ? "Autopilot: acts without asking" : "Clicks need ⌘↵" }
        return [mic, model, acts].joined(separator: " · ")
    }
}
