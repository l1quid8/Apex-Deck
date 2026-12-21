import Foundation

/// The per-session consent sheet, built from what this session will really do (UCU-Live §06.3):
/// the lifetime, the voice path, whether any text leaves the Mac and for where, and what may act.
enum ConsentCopy {
    static let sessionMinutes = 10

    static func text(voice: VoiceMode, provider: CloudProvider, modelName: String?,
                     decide: Bool, supervised: Bool, screenshots: Bool = false, autopilot: Bool = false) -> String {
        var lines = ["This preview reserves the desktop for up to \(sessionMinutes) minutes."]
        switch voice {
        case .off: lines.append("The microphone stays off.")
        case .local: lines.append("The microphone listens and is turned into text on this Mac.")
        case .cloud:
            let name = provider == .openai ? "OpenAI" : "Google Gemini"
            lines.append("The microphone is on, and your speech leaves this Mac for \(name) to be turned into text.")
        }
        if decide, let modelName, !modelName.isEmpty {
            lines.append("The words in the window you are using, and what you ask, are sent to \(modelName) to decide each step.")
            if screenshots { lines.append("Each step also sends a screenshot of that window to \(modelName). It may contain private information.") }
        } else {
            lines.append("No model is used, and no window text leaves this Mac.")
        }
        // Autopilot ("Act without asking") is the person's own switch; the sheet says what it really means.
        lines.append(!(decide && supervised) ? "It cannot click or type; it can only point."
            : autopilot ? "Autopilot is on: it clicks and types without asking. When it works out the steps itself, it still asks before anything that looks like sending, deleting or paying. Move the mouse or press Stop to end it."
            : "It can click and type, but only after you press ⌘↵ for each action.")
        return lines.joined(separator: " ")
    }

    /// One short line for the Island's details: what is on right now.
    static func summary(voice: VoiceMode, modelName: String?, decide: Bool, supervised: Bool, screenshots: Bool = false,
                        autopilot: Bool = false) -> String {
        let mic: String
        switch voice {
        case .off: mic = "Microphone off"
        case .local: mic = "Microphone on this Mac"
        case .cloud: mic = "Microphone to the cloud"
        }
        let model = decide && modelName?.isEmpty == false
            ? (screenshots ? "Window screenshots to \(modelName ?? "the model")" : "Model decides") : "No model"
        let acts = !(decide && supervised) ? "Points only" : autopilot ? "Autopilot: acts without asking" : "Clicks need ⌘↵"
        return [mic, model, acts].joined(separator: " · ")
    }
}
