#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// Only the active capture may supply observations or notify the Host.
/// Shutdown can revoke both captures without waiting on the action queue.
final class LiveCaptureSlot: @unchecked Sendable {
  typealias Notice = @Sendable (UInt64,UInt64) -> Void
  private let lock = NSLock()
  private var closed = false
  private var lastGeneration: UInt64 = 0
  private var active: LiveCapture?
  private var pending: LiveCapture?
  private var firstNotice: (UInt64,UInt64)?
  private var publish: Notice?

  var current: LiveCapture? { lock.withLock { active } }

  /// Promotion can lose continuity after publishing a notice. Reserve a
  /// number before even staging, including for streams that never bind.
  func reserveGeneration() -> UInt64? {
    lock.withLock {
      guard !closed, lastGeneration < UInt64.max else { return nil }
      lastGeneration += 1
      return lastGeneration
    }
  }

  private func listen(_ stream: LiveCapture) {
    stream.onFrameChange = { [weak self,weak stream] generation,revision in
      guard let self, let stream else { return }
      let send: Notice? = self.lock.withLock {
        if self.pending === stream {
          if self.firstNotice?.1 ?? 0 < revision { self.firstNotice = (generation,revision) }
          return nil
        }
        return self.active === stream ? self.publish : nil
      }
      send?(generation,revision)
    }
  }

  func install(_ capture: LiveCapture, onFrame: Notice?) -> Bool {
    lock.withLock {
      guard !closed, active == nil, pending == nil else { return false }
      listen(capture)
      publish = onFrame
      active = capture
      return true
    }
  }

  func stage(_ capture: LiveCapture, replacing old: LiveCapture) -> Bool {
    lock.withLock {
      guard !closed, old !== capture, active === old, pending == nil else { return false }
      listen(capture)
      pending = capture
      firstNotice = nil
      return true
    }
  }

  func discard(_ stream: LiveCapture) {
    let removed = lock.withLock {
      guard pending === stream else { return false }
      pending = nil
      firstNotice = nil
      return true
    }
    if removed { stream.stop() }
  }

  /// A started stream is not evidence until its first complete frame.
  /// Stop may detach both streams while we wait on the platform callback.
  func awaitFirstFrame(_ candidate: LiveCapture, check: () throws -> Void) throws -> Bool {
    let done = DispatchSemaphore(value:0)
    let deadline = DispatchTime.now() + 1
    var started = false
    candidate.start { result in
      if case .success = result { started = true }
      done.signal()
    }
    var received = false
    while DispatchTime.now() < deadline {
      try check()
      let (staged,reported) = lock.withLock { (pending === candidate,firstNotice != nil) }
      if !staged { return false }
      if !received {
        if done.wait(timeout:.now() + 0.012) == .success {
          guard started else { return false }
          received = true
        }
      } else if reported {
        return candidate.continuity == 0 && DispatchTime.now() < deadline
      } else { Thread.sleep(forTimeInterval:0.006) }
    }
    return false
  }

  func promote(_ candidate: LiveCapture, replacing old: LiveCapture, continuity: UInt64) -> Bool {
    guard old.continuity == continuity, candidate.continuity == 0 else { return false }
    let send: (Notice,UInt64,UInt64)? = lock.withLock {
      guard !closed, active === old, pending === candidate,
        let publish, let (generation,revision) = firstNotice else { return nil }
      active = candidate
      pending = nil
      firstNotice = nil
      return (publish,generation,revision)
    }
    guard let send else { return false }
    let valid = old.continuity == continuity && candidate.continuity == 0
    old.stop()
    guard valid, current === candidate else { retire(); return false }
    send.0(send.1,send.2)
    return current === candidate && candidate.continuity == 0
  }

  func shutdown() { retire(closing:true) }

  func retire(closing: Bool = false) {
    let streams = lock.withLock { () -> [LiveCapture] in
      let result = [active,pending].compactMap { $0 }
      closed = closed || closing
      active = nil
      pending = nil
      publish = nil
      firstNotice = nil
      return result
    }
    for capture in streams { capture.stop() }
  }
}
#endif
