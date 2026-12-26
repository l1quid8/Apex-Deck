#if APEXDRIVER_PREVIEW && !APEX_NIGHTLY
import AppKit
import XCTest
import SpikeCore
@testable import SpikeApp

final class DriverRegistryTests: XCTestCase {
  let lease = ActionLease()
  let session = String(repeating: "a", count: 64)
  let other = String(repeating: "b", count: 64)
  private var sockets = [Int32](repeating: -1, count: 2)

  override func setUp() {
    XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets), 0)
  }

  override func tearDown() {
    for socket in sockets { close(socket) }
  }

  private func expectReservationReply() throws {
    let data = try XCTUnwrap(Wire.firstLine(fd: sockets[1], limit: 512, timeout: 1))
    let reply = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    XCTAssertEqual(reply["id"] as? Int, 1)
    XCTAssertEqual((reply["result"] as? [String: Any])?["reserved"] as? Bool, true)
  }

  private func expectEnd(_ reason: String) throws {
    let data = try XCTUnwrap(Wire.firstLine(fd: sockets[1], limit: 512, timeout: 1))
    let note = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    XCTAssertEqual(Set(note.keys), ["jsonrpc", "method", "params"])
    XCTAssertEqual(note["jsonrpc"] as? String, "2.0")
    XCTAssertEqual(note["method"] as? String, "driver/ended")
    XCTAssertEqual(note["params"] as? [String: String], ["session": session, "reason": reason])
    XCTAssertNil(Wire.firstLine(fd: sockets[1], limit: 512, timeout: 0.1))
  }

  func testProtocolEndCannotEchoCallerSuppliedDetails() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    gate.receive(session, Data(#"{"reason":"sensitive text","method":"driver/unknown"}"#.utf8))
    gate.stop()
    try expectEnd("protocol_end")
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
  }

  func testAwayEndsTheReservation() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    gate.setAway(true)
    try expectEnd("screen_lock_or_away")
  }

  func testScreenLockEndsTheReservation() throws {
    let server = Server()
    XCTAssertTrue(server.driver.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    server.stopIsolatedRun(screenLocked: true)
    try expectEnd("screen_lock_or_away")
  }

  func testSessionEndDoesNotAssumeScreenLock() throws {
    let server = Server()
    XCTAssertTrue(server.driver.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    server.stopIsolatedRun()
    try expectEnd("session_ended")
  }

  func testAppStopRequiresTheRightOwnerAndKeepsTheFirstReason() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    gate.stop(other, reason: .appStop)
    XCTAssertFalse(gate.admitOperation())
    gate.stop(session, reason: .appStop)
    gate.stop(session, reason: .socketClosed)
    try expectEnd("app_stop")
  }

  func testTapLossRevokesTheOwnerWithoutARequest() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    gate.stop(reason: .tapLoss)
    try expectEnd("tap_loss")
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
  }

  func testReaderEndWhenPeerCanStillReceive() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    try expectReservationReply()
    shutdown(sockets[1], SHUT_WR)
    gate.stop(session, reason: .socketClosed)
    try expectEnd("socket_closed")
  }

  func testIdleGapsRespectTheExistingDesktopLeaseUntilExpiry() throws {
    let gate = DriverRegistry()
    try lease.claim("ucu")
    XCTAssertFalse(gate.reserve(session, channel: sockets[0], lease: lease))
    try lease.claim("ucu", now: ProcessInfo.processInfo.systemUptime - 61)
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    gate.stop()
  }

  func testBackpressuredAckNeverPublishesAnOwner() {
    let gate = DriverRegistry()
    XCTAssertEqual(fcntl(sockets[0], F_SETFL, O_NONBLOCK), 0)
    let bytes = [UInt8](repeating: 0, count: 4096)
    while Darwin.send(sockets[0], bytes, bytes.count, MSG_DONTWAIT) > 0 {}
    XCTAssertEqual(errno, EAGAIN)
    XCTAssertFalse(gate.reserve(session, channel: sockets[0], lease: lease))
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
  }

  func testWaitingAndBrokeredOperationsAreCountedUntilBothReturn() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.admitOperation())
    XCTAssertTrue(gate.admitOperation())
    XCTAssertFalse(gate.reserve(session, channel: sockets[0], lease: lease))
    gate.finishOperation()
    XCTAssertFalse(gate.reserve(session, channel: sockets[0], lease: lease))
    gate.finishOperation()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    XCTAssertFalse(gate.admitOperation())
    XCTAssertFalse(gate.reserve(other, channel: sockets[0], lease: lease))
    gate.stop(other)
    XCTAssertFalse(gate.admitOperation())
    gate.stop(session)
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
    try expectReservationReply()
    try expectEnd("unknown")
  }

  func testAwayAndDoubleEscape() throws {
    let gate = DriverRegistry()
    gate.setAway(true)
    XCTAssertFalse(gate.reserve(session, channel: sockets[0], lease: lease))
    gate.setAway(false)
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease))
    gate.escape(at: 1)
    gate.escape(at: 2)
    XCTAssertFalse(gate.admitOperation())
    gate.escape(at: 2.25)
    try expectReservationReply()
    try expectEnd("escape")
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
  }

  func testOwnerExpiresOnIndependentDeadline() throws {
    let gate = DriverRegistry()
    XCTAssertTrue(gate.reserve(session, channel: sockets[0], lease: lease, lifetime: 0.01))
    try expectReservationReply()
    try expectEnd("deadline")
    XCTAssertTrue(gate.admitOperation())
    gate.finishOperation()
  }

  func testStopCommitsDespiteBlockedOutputAndActions() {
    let server = Server()
    let ready = DispatchSemaphore(value: 0), release = DispatchSemaphore(value: 0)
    server.queue.async { ready.signal(); release.wait() }
    server.output.lock()
    defer { server.output.unlock(); release.signal() }
    XCTAssertEqual(ready.wait(timeout: .now() + 1), .success)
    XCTAssertTrue(server.driver.reserve(session, channel: sockets[0], lease: lease))
    let bytes = [UInt8](repeating: 0, count: 4096)
    guard fcntl(sockets[0], F_GETFL) & O_NONBLOCK != 0 else { return XCTFail("Stop socket can block") }
    for _ in 0..<1024 {
      if Darwin.send(sockets[0], bytes, bytes.count, MSG_DONTWAIT) < 0 { break }
    }
    XCTAssertEqual(errno, EAGAIN)
    let start = ContinuousClock.now
    server.driver.stop(session)
    let elapsed = start.duration(to: .now)
    XCTAssertLessThan(elapsed, .milliseconds(50))
    XCTAssertTrue(server.driver.admitOperation())
    server.driver.finishOperation()
  }

  func testAdmissionRejectsUnknownPeersAndMalformedRequests() {
    XCTAssertFalse(DriverRegistry.authenticApp(sockets[0]))
    XCTAssertFalse(Policy.target("dev.apexdeck.driver", fullAccess: true))
    XCTAssertFalse(Policy.target("dev.apexdeck.driver.dev", fullAccess: true))
    XCTAssertEqual(DriverRegistry.session(["version": 1, "session": session]), session)
    XCTAssertNil(DriverRegistry.session(["version": true, "session": session]))
    XCTAssertNil(DriverRegistry.session(["version": 1, "session": session.uppercased()]))
    XCTAssertNil(DriverRegistry.session(["version": 1, "session": session, "turnToken": other]))
  }

  /// Each helper takes Stop from its own ApexDriver only, never from the one beside it.
  func testEachHelperNamesOnlyItsOwnApp() {
    let installed = "/Applications/ApexDriver.app/Contents/MacOS/ApexDriverApp"
    let dev = "/Users/me/apex-deck/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp"
    #if APEX_DEV_HMR
    XCTAssertEqual(DriverRegistry.appIdentifier, "dev.apexdeck.driver.dev")
    XCTAssertTrue(DriverRegistry.appPath(dev))
    XCTAssertFalse(DriverRegistry.appPath(installed))
    XCTAssertFalse(DriverRegistry.appPath("/tmp/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp"))
    #else
    XCTAssertEqual(DriverRegistry.appIdentifier, "dev.apexdeck.driver")
    XCTAssertTrue(DriverRegistry.appPath(installed))
    XCTAssertFalse(DriverRegistry.appPath(dev))
    #endif
  }
}
#endif
