import Foundation

/// Which runtime the shell talks to. The installed one is the default and
/// fails closed until the runtime client is wired in behind it; the preview one
/// is a local stand-in for judging the UI.
enum RuntimeChoice: String, Sendable {
    case installed, preview

    static let key = "runtime"

    var label: String {
        switch self {
        case .installed: return "Use the Mac runtime"
        case .preview: return "Preview the interface only"
        }
    }

    func make() -> any IslandRuntime {
        switch self {
        case .installed: return UnavailableRuntime()
        case .preview: return PreviewRuntime()
        }
    }

    static func restore() -> RuntimeChoice {
        guard let raw = UserDefaults.standard.string(forKey: key) else { return .installed }
        return RuntimeChoice(rawValue: raw) ?? .installed
    }

    func persist() { UserDefaults.standard.set(rawValue, forKey: Self.key) }
}
