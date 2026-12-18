#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit

/// Active key tap that exists only while a confirm cue is pending. It consumes ⌘↵ / ⌘-keypad-Enter
/// and a bare Esc (plus their matching key-ups) and passes everything else through. The callback
/// does no AX and no IO: it classifies and hands the result to `handler`.
final class LiveKeyCapture: LiveCueCapturing {
  enum Decision: Equatable { case approve, decline, consumeSilently, pass }

  /// Pure classification. `flags` ignore caps lock, numeric pad and fn; any other modifier disqualifies.
  static func classify(keyCode: Int64, flags: CGEventFlags, isKeyUp: Bool, autorepeat: Bool,
    consumedDown: Set<Int64>) -> Decision {
    let mods = flags.intersection([.maskCommand, .maskShift, .maskControl, .maskAlternate])
    let isReturn = keyCode == 36 || keyCode == 76
    if isKeyUp {
      // Consume only the up of a down we consumed, so the target never sees an unpaired key-up.
      return consumedDown.contains(keyCode) ? .consumeSilently : .pass
    }
    if isReturn, mods == .maskCommand { return autorepeat ? .consumeSilently : .approve }
    if keyCode == 53, mods.isEmpty { return autorepeat ? .consumeSilently : .decline }
    return .pass
  }

  private let lock = NSLock()
  private var tap: CFMachPort?
  private var source: CFRunLoopSource?
  private var handler: (@Sendable (LiveCueKey) -> Void)?
  private var consumedDown = Set<Int64>()

  func start(_ handler: @escaping @Sendable (LiveCueKey) -> Void) -> Bool {
    stop()
    lock.lock(); self.handler = handler; consumedDown = []; lock.unlock()
    let types: [CGEventType] = [.keyDown, .keyUp]
    let mask = types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
    guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
      eventsOfInterest: mask, callback: { _, type, event, context in
        guard let context else { return Unmanaged.passUnretained(event) }
        let owner = Unmanaged<LiveKeyCapture>.fromOpaque(context).takeUnretainedValue()
        return owner.callback(type, event)
      }, userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return false }
    let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
    lock.lock(); self.tap = tap; self.source = source; lock.unlock()
    CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
    CGEvent.tapEnable(tap: tap, enable: true)
    return true
  }

  private func callback(_ type: CGEventType, _ event: CGEvent) -> Unmanaged<CGEvent>? {
    lock.lock(); let handler = self.handler; lock.unlock()
    if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
      handler?(.tapLost)
      return Unmanaged.passUnretained(event)
    }
    // Our own synthetic events never count as an approval.
    guard event.getIntegerValueField(.eventSourceUnixProcessID) != Int64(ProcessInfo.processInfo.processIdentifier) else {
      return Unmanaged.passUnretained(event)
    }
    let code = event.getIntegerValueField(.keyboardEventKeycode)
    lock.lock()
    let decision = Self.classify(keyCode: code, flags: event.flags, isKeyUp: type == .keyUp,
      autorepeat: event.getIntegerValueField(.keyboardEventAutorepeat) != 0, consumedDown: consumedDown)
    switch decision {
    case .approve, .decline, .consumeSilently:
      if type == .keyDown { consumedDown.insert(code) } else { consumedDown.remove(code) }
    case .pass: break
    }
    lock.unlock()
    switch decision {
    case .approve: handler?(.approve); return nil
    case .decline: handler?(.decline); return nil
    case .consumeSilently: return nil
    case .pass: return Unmanaged.passUnretained(event)
    }
  }

  func stop() {
    lock.lock()
    let tap = self.tap, source = self.source
    self.tap = nil; self.source = nil; handler = nil; consumedDown = []
    lock.unlock()
    if let tap { CGEvent.tapEnable(tap: tap, enable: false); CFMachPortInvalidate(tap) }
    if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
  }
}
#endif
