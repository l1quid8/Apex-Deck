import ApplicationServices
import SpikeCore
import XCTest
@testable import SpikeApp

final class WindowTargetingTests: XCTestCase {
  // Catches reading some other window because the asked-for one was misread.
  func testBothSpellingsOfAWindowNumberAreAccepted() throws {
    // list_windows prints "w-N"; a screenshot prints N.
    XCTAssertEqual(try WindowChoice.parse("w-4293"), .named(4293))
    XCTAssertEqual(try WindowChoice.parse("4293"), .named(4293))
    XCTAssertEqual(try WindowChoice.parse(4293), .named(4293))
    XCTAssertEqual(try WindowChoice.parse(NSNumber(value: UInt32.max)), .named(UInt32.max))
  }

  // Catches a guess standing in for a window the agent did not name.
  func testNoWindowNamedKeepsTheAppsOwnChoice() throws {
    XCTAssertEqual(try WindowChoice.parse(nil), .best)
    XCTAssertEqual(try WindowChoice.parse(NSNull()), .best)
    XCTAssertNil(try WindowChoice.parse(nil).id)
  }

  // Catches booleans, fractions, zero and junk silently becoming a window number.
  func testAnythingElseIsRefusedRatherThanGuessed() {
    let refused: [Any] = [true, false, NSNumber(value: true), 0, 1.5, -3, "", "w-", "w-abc", "0x10",
      " 12", "12 ", "w-1-2", String(repeating: "9", count: 11), UInt64(UInt32.max) + 1, ["w-1"], ["1": 1]]
    for value in refused {
      XCTAssertThrowsError(try WindowChoice.parse(value), "\(value)") {
        XCTAssertEqual(($0 as? Refusal)?.code, "invalid_window_id")
      }
    }
  }
}
