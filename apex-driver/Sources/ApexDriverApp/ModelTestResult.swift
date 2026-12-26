import AppKit

/// Display only. The host's current profile list remains authoritative for driving.
struct ModelTestResult {
    let name: String
    let outcome: QualifyOutcome

    var summary: String {
        guard outcome.ok else { return "Test incomplete" }
        switch outcome.level {
        case "supervised": return "Supervised clicks"
        case "preview": return "Pointing only"
        default: return "Didn’t qualify"
        }
    }

    var notice: ShelfMessage {
        guard outcome.ok else { return ShelfMessage(.warn, "Test incomplete. See the ApexDriver menu.") }
        switch outcome.level {
        case "supervised": return ShelfMessage(.status, "Model ready for supervised clicks.")
        case "preview": return ShelfMessage(.status, "Model ready for pointing only.")
        default: return ShelfMessage(.warn, "Didn’t qualify. See the ApexDriver menu.")
        }
    }

    // Only display known explanations, never raw service or provider errors.
    private var explanation: String {
        switch outcome.error {
        case "no_key": return "Check the API key in Deck."
        case "sign_in": return "Sign in to this agent again, then test."
        case "unknown_target": return "Reopen the menu and check the saved model."
        case "http_error": return "The provider returned an error. Check the connection in Deck."
        case "busy": return "Another test is running."
        case "timeout": return "The test timed out."
        case "cancelled": return "The test was cancelled."
        case "save_failed": return "Deck couldn’t save the result."
        case "transport": return "Couldn’t reach the model or read its reply."
        default: return "No result received. Check Deck before retrying."
        }
    }

    @MainActor func menuItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Last test · \(summary)", action: nil, keyEquivalent: "")
        let details = NSMenu()
        func line(_ text: String) {
            details.addItem(withTitle: text, action: nil, keyEquivalent: "").isEnabled = false
        }
        line(name)
        if !outcome.ok {
            line(explanation)
        } else {
            if let cases = outcome.cases { line("\(cases) checks completed") }
            if let scores = outcome.scores {
                details.addItem(.separator())
                if let wrong = scores.wrongTarget { line("Wrong targets · \(wrong)") }
                func rate(_ label: String, _ value: Double?) {
                    if let value { line("\(label) · \(value.formatted(.percent))") }
                }
                rate("Valid responses", scores.valid)
                rate("Found the right row", scores.localization)
                rate("Held back when the row was missing", scores.refusal)
                rate("Asked about duplicate rows", scores.ambiguity)
            }
        }
        item.submenu = details
        return item
    }
}
