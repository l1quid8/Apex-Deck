#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation

/// A terminal, single dispatch. There is no transfer of input authority.
final class LiveItemTransfer<Proof: Equatable> {
  enum Reading { case pending, conflict, verified(Proof) }
  private(set) var sent = false

  func apply(check: () throws -> Void, invoke: () -> Void, read: () -> Reading,
    now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
    wait: () -> Void = { Thread.sleep(forTimeInterval:0.055) }) rethrows -> Bool {
    guard !sent else { return false }
    let deadline = now() + 2.8
    try check()
    guard !sent, now() < deadline else { return false }
    sent = true
    invoke()
    var proof: Proof?
    for _ in 0..<36 {
      try check()
      guard now() < deadline else { return false }
      let observation = read()
      try check()
      guard now() < deadline else { return false }
      switch observation {
      case .conflict: return false
      case .pending:
        if proof != nil { return false }
      case .verified(let next):
        if let proof { return proof == next }
        proof = next
      }
      wait()
    }
    return false
  }
}
#endif
