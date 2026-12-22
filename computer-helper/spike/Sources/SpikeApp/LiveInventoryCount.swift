#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import ApplicationServices

/// Size constraints on named document windows and browser tab groups.
/// A JSON boolean or a floating point value never describes a count.
enum LiveInventoryCount {
  // Native tab membership is ordered. Window order changes on raise, but
  // neither duplicates nor a different set of window handles are allowed.
  static func matches<T: Equatable>(_ expected: Int, original: [T], ordered: Bool,
    deadline: Double, now: () -> Double, total: () -> Int?, members: () -> [T]?) -> Bool {
    guard (1...64).contains(expected), original.count == expected,
      original.indices.allSatisfy({ !original[..<$0].contains(original[$0]) }),
      now() < deadline, total() == expected, now() < deadline,
      let current = members(), current.count == expected else { return false }
    let same = ordered ? original == current :
      original.allSatisfy { item in current.filter { $0 == item }.count == 1 }
    return same && now() < deadline
  }

  static func recheck(_ expected: Int, owner: AXUIElement, attribute: String,
    original: [AXUIElement], ordered: Bool) -> Bool {
    let now = { ProcessInfo.processInfo.systemUptime }
    let limit = min(now() + 0.15,Thread.current.threadDictionary["axDeadline"] as? Double ?? .infinity)
    func canRead() -> Bool {
      let remaining = limit - now()
      return remaining >= 0.001 &&
        AXUIElementSetMessagingTimeout(owner,Float(min(remaining,0.06))) == .success && now() < limit
    }
    return matches(expected,original:original,ordered:ordered,deadline:limit,now:now,total:{
      var count = 0
      guard canRead(), AXUIElementGetAttributeValueCount(owner,attribute as CFString,&count) == .success else { return nil }
      return count
    },members:{
      var raw: CFTypeRef?
      guard canRead(), AXUIElementCopyAttributeValue(owner,attribute as CFString,&raw) == .success else { return nil }
      return raw as? [AXUIElement]
    })
  }

  static func read(_ value: Any, maximum: Int) -> Int? {
    guard let number = value as? NSNumber, CFGetTypeID(number) == CFNumberGetTypeID(),
      !CFNumberIsFloatType(number), let count = Int(number.stringValue),
      (2...maximum).contains(count) else { return nil }
    return count
  }
}
#endif
