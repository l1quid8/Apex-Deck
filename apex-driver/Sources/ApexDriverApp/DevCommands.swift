#if APEX_DRIVER_DEV_LIVE
#if !DEBUG
#error("Driver Dev is debug-only")
#endif
import Foundation

/// One command per line on stdin, from the terminal that started `npm run driver:dev -- --live`.
/// There is deliberately no command that approves a step.
enum DevCommands: Sendable {
    case type(String, send: Bool), escape, stop

    init?(_ line: String) {
        let parts = line.split(separator: " ", maxSplits: 1).map(String.init)
        switch (parts.first, parts.count) {
        case ("goal", 2): self = .type(parts[1], send: true)
        case ("type", 2): self = .type(parts[1], send: false)
        case ("close", 1): self = .escape
        case ("stop", 1): self = .stop
        default: return nil
        }
    }

    static func listen(_ handle: @escaping @MainActor @Sendable (DevCommands) -> Void) {
        Thread.detachNewThread {
            while let line = readLine() {
                guard let command = DevCommands(line) else { NSLog("[Driver Dev] unknown command"); continue }
                DispatchQueue.main.async { MainActor.assumeIsolated { handle(command) } }
            }
        }
    }
}
#endif
