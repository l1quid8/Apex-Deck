import Foundation

/// Minimal text WebSocket seam so the cloud route is testable without a network.
/// `send` must never block; implementations bound their own queue.
protocol WebSocketTransport: AnyObject, Sendable {
    func connect(url: URL, headers: [String: String],
                 onMessage: @escaping @Sendable (String) -> Void,
                 onClose: @escaping @Sendable (String) -> Void)
    func send(text: String)
    func close()
}

/// Real transport over `URLSessionWebSocketTask`. Never logs URLs, headers or payloads
/// (the URL may carry an ephemeral token).
final class URLSessionWebSocketTransport: WebSocketTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionWebSocketTask?
    private var session: URLSession?
    private var inFlight = 0
    private var closed = false
    private var onClose: (@Sendable (String) -> Void)?
    /// ~4 s of 32 ms frames; beyond this the link is too slow to be useful.
    static let maxInFlight = 128
    private let limit: Int
    init(limit: Int = maxInFlight) { self.limit = limit }

    func connect(url: URL, headers: [String: String],
                 onMessage: @escaping @Sendable (String) -> Void,
                 onClose: @escaping @Sendable (String) -> Void) {
        var request = URLRequest(url: url)
        for (k, v) in headers { request.setValue(v, forHTTPHeaderField: k) }
        let session = URLSession(configuration: .ephemeral)
        let task = session.webSocketTask(with: request)
        lock.lock()
        self.task = task
        self.session = session
        self.onClose = onClose
        lock.unlock()
        task.resume()
        receive(task, onMessage: onMessage)
    }

    private func receive(_ task: URLSessionWebSocketTask,
                         onMessage: @escaping @Sendable (String) -> Void) {
        task.receive { [weak self] result in
            guard let self else { return }
            switch result {
            case .failure:
                self.finish("transport_error")
            case .success(let message):
                switch message {
                case .string(let s): onMessage(s)
                case .data(let d): if let s = String(data: d, encoding: .utf8) { onMessage(s) }
                @unknown default: break
                }
                self.receive(task, onMessage: onMessage)
            }
        }
    }

    func send(text: String) {
        lock.lock()
        guard !closed, let task, inFlight < limit else {
            let overflow = !closed && task != nil
            lock.unlock()
            if overflow { finish("overflow") }
            return
        }
        inFlight += 1
        lock.unlock()
        task.send(.string(text)) { [weak self] error in
            guard let self else { return }
            self.lock.lock(); self.inFlight -= 1; self.lock.unlock()
            if error != nil { self.finish("transport_error") }
        }
    }

    func close() {
        lock.lock()
        closed = true
        onClose = nil
        let task = self.task, session = self.session
        self.task = nil; self.session = nil
        lock.unlock()
        task?.cancel(with: .normalClosure, reason: nil)
        session?.invalidateAndCancel()
    }

    private func finish(_ reason: String) {
        lock.lock()
        let cb = onClose
        closed = true
        onClose = nil
        lock.unlock()
        cb?(reason)
    }
}
