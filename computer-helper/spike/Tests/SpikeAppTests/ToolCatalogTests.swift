import XCTest
@testable import SpikeApp

final class ToolCatalogTests: XCTestCase {
  private func tool(_ name: String) throws -> [String: Any] {
    try XCTUnwrap(Server.tools.first { $0["name"] as? String == name }, name)
  }
  private func input(_ name: String) throws -> [String: Any] {
    try XCTUnwrap(try tool(name)["inputSchema"] as? [String: Any])
  }
  private func properties(_ name: String) throws -> Set<String> {
    Set(try XCTUnwrap(try input(name)["properties"] as? [String: Any]).keys)
  }
  private func readOnly(_ name: String) throws -> Bool? {
    (try tool(name)["annotations"] as? [String: Any])?["readOnlyHint"] as? Bool
  }

  // Catches a tool listed twice, or one whose name a client can't match.
  func testEveryToolIsListedOnceWithASchema() {
    let names = Server.tools.compactMap { $0["name"] as? String }
    XCTAssertEqual(Set(names).count, Server.tools.count)
    XCTAssertTrue(names.contains("set_value"))
    XCTAssertTrue(names.contains("get_app_state"))
    for name in names { XCTAssertNoThrow(try tool(name), name) }
  }

  // Catches a write that looks read-only to a client, or one missing a required input.
  func testSetValueTakesAReadingAnElementAndTheText() throws {
    XCTAssertEqual(try input("set_value")["required"] as? [String], ["snapshot", "element", "value"])
    XCTAssertEqual(try properties("set_value"), ["snapshot", "element", "value"])
    XCTAssertEqual(try input("set_value")["additionalProperties"] as? Bool, false)
    XCTAssertEqual(try readOnly("set_value"), false)
  }

  // Catches a read that asks for approval every time, or that takes an undeclared input.
  func testGetAppStateIsAReadThatNamesOnlyAnAppAWindowAndThePicture() throws {
    XCTAssertEqual(try input("get_app_state")["required"] as? [String], [])
    XCTAssertEqual(try properties("get_app_state"), ["app", "window_id", "include_screenshot"])
    XCTAssertEqual(try input("get_app_state")["additionalProperties"] as? Bool, false)
    XCTAssertEqual(try readOnly("get_app_state"), true)
  }

  // Catches reads and captures that can't be pointed at the app's other windows.
  func testReadsAndCapturesCanNameAWindow() throws {
    for name in ["read_screen", "get_screenshot", "get_app_state"] {
      XCTAssertEqual(try properties(name).intersection(["window_id"]), ["window_id"], name)
      let window = try XCTUnwrap((try input(name)["properties"] as? [String: Any])?["window_id"] as? [String: Any])
      XCTAssertEqual(window["type"] as? [String], ["string", "integer"], name)
    }
    XCTAssertEqual(try readOnly("read_screen"), true)
    XCTAssertEqual(try readOnly("get_screenshot"), true)
  }

  // Catches adding a camera-free tool but leaving a required picture the model can't use.
  func testTheCombinedReadCanLeaveOutThePicture() throws {
    let include = try XCTUnwrap((try input("get_app_state")["properties"] as? [String: Any])?["include_screenshot"] as? [String: Any])
    XCTAssertEqual(include["type"] as? String, "boolean")
  }
}
