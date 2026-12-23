import AppKit
import CoreImage
@preconcurrency import ScreenCaptureKit

protocol ScreenFeed: AnyObject, Sendable {
    func start(frame: @escaping @Sendable (Data) -> Void, lost: @escaping @Sendable () -> Void)
    func stop()
}

/// One stream for the lifetime of a consent. Include windows explicitly, never
/// fall back to a raw display. The microphone has its own independent gate.
final class LiveScreen: NSObject, ScreenFeed, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private let queue = DispatchQueue(label: "dev.apexdeck.driver.video", qos: .userInitiated)
    private let context = CIContext(options: [.cacheIntermediates: false])
    private let lock = NSLock()
    private var frame: (@Sendable (Data) -> Void)?
    private var lost: (@Sendable () -> Void)?
    private var capture: Task<Void, Never>?
    private var stream: SCStream?
    // The output queue owns one pending sample. A short change followed by
    // idle must still reach the observer on the next tick.
    private var pending: CVPixelBuffer?
    private var lastReport: ContinuousClock.Instant?
    private var timer: DispatchSourceTimer?
    private var retired = false

    // Mirror the helper's LiveTargetChoice policy. Only regular app windows
    // are eligible. No system panels, notifications, menu bar or child windows.
    static func allowed(_ bundle: String) -> Bool {
        let id = bundle.lowercased()
        guard id.count <= 255, id.contains("."), !id.hasSuffix("."),
              id.utf8.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) || [45,46,95].contains($0) })
        else { return false }
        return !["dev.apexdeck.driver", "dev.apexdeck.unified-computer-use",
                 "com.apple.securityagent", "com.apple.loginwindow", "com.apple.keychainaccess",
                 "com.apple.passwords", "com.apple.usernotificationcenter", "com.apple.notificationcenterui",
                 "com.1password.", "com.agilebits.", "com.bitwarden.", "com.lastpass.", "com.dashlane.",
                 "org.keepassxc.", "com.callpod.", "com.nordpass.", "com.nordsec.nordpass", "me.proton.pass",
                 "in.sinew.enpass", "com.markmcguill.strongbox", "com.outercorner.secrets",
                 "com.roboform.", "com.siber.roboform", "com.keepersecurity."].contains { id.hasPrefix($0) }
    }

    func start(frame: @escaping @Sendable (Data) -> Void, lost: @escaping @Sendable () -> Void) {
        lock.withLock {
            guard !retired else { return }
            self.frame = frame
            self.lost = lost
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.setEventHandler { [weak self] in self?.flush() }
            timer.schedule(deadline: .now() + 1, repeating: 1)
            self.timer = timer
            timer.activate()
            capture = Task { [weak self] in
                do { try await self?.run() }
                catch { self?.fail() }
            }
        }
    }

    private func run() async throws {
        guard #available(macOS 14.2, *), CGPreflightScreenCaptureAccess() else { fail(); return }
        let displayID = CGMainDisplayID()
        var previous = Set<CGWindowID>()
        while !Task.isCancelled {
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
            try Task.checkCancellation()
            guard CGPreflightScreenCaptureAccess(), displayID == CGMainDisplayID(),
                  let screen = content.displays.first(where: { $0.displayID == displayID }),
                  screen.width > 0, screen.height > 0 else { fail(); return }
            let windows = content.windows.filter { w in
                guard w.isOnScreen, w.windowLayer == 0, w.frame.width >= 100, w.frame.height >= 60,
                      w.frame.intersects(screen.frame), let owner = w.owningApplication,
                      Self.allowed(owner.bundleIdentifier),
                      let app = NSRunningApplication(processIdentifier: owner.processID),
                      app.bundleIdentifier == owner.bundleIdentifier, app.activationPolicy == .regular else { return false }
                return true
            }
            guard !windows.isEmpty else { fail(); return }
            let ids = Set(windows.map(\.windowID))
            if ids != previous {
                let filter = SCContentFilter(display: screen, including: windows)
                filter.includeMenuBar = false
                if let active = lock.withLock({ stream }) {
                    try await active.updateContentFilter(filter)
                } else {
                    let config = SCStreamConfiguration()
                    config.width = min(1280, screen.width)
                    config.height = max(1, screen.height * config.width / screen.width)
                    config.minimumFrameInterval = CMTime(value: 1, timescale: 5)
                    config.queueDepth = 3
                    config.capturesAudio = false
                    config.includeChildWindows = false
                    config.showsCursor = true
                    config.pixelFormat = kCVPixelFormatType_32BGRA
                    let active = SCStream(filter: filter, configuration: config, delegate: self)
                    try active.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
                    try Task.checkCancellation()
                    try await active.startCapture()
                    let accepted = lock.withLock {
                        guard frame != nil, !Task.isCancelled else { return false }
                        stream = active
                        return true
                    }
                    if !accepted { try? await active.stopCapture(); return }
                }
                previous = ids
            }
            try await Task.sleep(for: .seconds(1))
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sample.isValid,
              let info = (CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]])?.first,
              let raw = info[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else { fail(); return }
        if status == .idle { lastReport = .now; return }
        if status == .started { return }
        guard status == .complete, let buffer = sample.imageBuffer,
              let ticks = info[.displayTime] as? UInt64, ticks > 0, ticks <= mach_absolute_time(),
              ProcessInfo.processInfo.systemUptime - CMClockMakeHostTimeFromSystemUnits(ticks).seconds < 1
        else { fail(); return }
        lastReport = .now
        pending = buffer
    }

    private func flush() {
        guard let send = lock.withLock({ frame }) else { return }
        if let lastReport, ContinuousClock.now - lastReport > .seconds(3) { fail(); return }
        guard let buffer = pending else { return }
        pending = nil
        guard CGPreflightScreenCaptureAccess() else { fail(); return }
        guard let jpeg = context.jpegRepresentation(of: CIImage(cvPixelBuffer: buffer),
            colorSpace: CGColorSpaceCreateDeviceRGB(), options: [.init(rawValue: kCGImageDestinationLossyCompressionQuality as String): 0.65]),
              !jpeg.isEmpty, jpeg.count <= 1_500_000 else { fail(); return }
        send(jpeg)
    }

    func stream(_ stream: SCStream, didStopWithError error: any Error) { fail() }
    private func fail() { lock.withLock { lost }?() }
    func stop() {
        let active = lock.withLock {
            retired = true
            timer?.cancel()
            timer = nil
            frame = nil
            lost = nil
            capture?.cancel()
            capture = nil
            defer { stream = nil }
            return stream
        }
        active?.stopCapture(completionHandler: nil)
    }
}
