import CoreGraphics
import Darwin
import Foundation
import XCTest
import SpikeCore
@testable import SpikeApp

final class ServerPrivacyTests: XCTestCase {
  func testProofBindingAfterInitializationIsRejectedBeforeConnecting() throws {
    signal(SIGPIPE, SIG_IGN)
    let server = Server()
    var sockets: [Int32] = [-1, -1]
    XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets), 0)
    let sender = sockets[0], client = sockets[1]
    defer { close(sender) }
    let done = expectation(description: "reader closed")
    Thread.detachNewThread { server.read(client); done.fulfill() }
    Wire.send(["jsonrpc": "2.0", "id": 1, "method": "initialize"], fd: sender)
    XCTAssertNotNil(Wire.firstLine(fd: sender, limit: 65536, timeout: 2))
    Wire.send(["jsonrpc": "2.0", "id": 2, "method": "spike/bind-proof", "params": [
      "room": "room", "participant": "dsfoe", "socket": "/tmp/must-not-connect.sock"]], fd: sender)
    let bytes = try XCTUnwrap(Wire.firstLine(fd: sender, limit: 65536, timeout: 2))
    let reply = try XCTUnwrap(try JSONSerialization.jsonObject(with: bytes) as? [String: Any])
    let result = try XCTUnwrap(reply["result"] as? [String: Any])
    XCTAssertEqual(result["isError"] as? Bool, true)
    XCTAssertEqual(result["content"] as? [[String: String]],
      [["type": "text", "text": "proof_binding_must_precede_protocol"]])
    shutdown(sender, SHUT_RDWR)
    wait(for: [done], timeout: 3)
  }

  func testUnsignedControlPeerCannotRegisterWhileToolDiscoveryWorks() throws {
    signal(SIGPIPE, SIG_IGN)
    let server = Server()
    var sockets: [Int32] = [-1, -1]
    XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets), 0)
    let sender = sockets[0], client = sockets[1]
    defer { close(sender) }
    let done = expectation(description: "reader closed")
    Thread.detachNewThread { server.read(client); done.fulfill() }
    Wire.send(["jsonrpc": "2.0", "id": 1, "method": "unified/register-turn", "params": [
      "threadId": "assistant:a", "participantId": "agent", "turnToken": String(repeating: "a", count: 64),
      "enabled": true, "effectiveAccess": "full", "assistantFullAccess": true, "grantScope": "scope"]], fd: sender)
    let bytes = try XCTUnwrap(Wire.firstLine(fd: sender, limit: 65536, timeout: 2))
    XCTAssertTrue(String(decoding: bytes, as: UTF8.self).contains("authenticated_daemon_required"))
    Wire.send(["jsonrpc": "2.0", "id": 2, "method": "tools/list"], fd: sender)
    let listing = try XCTUnwrap(Wire.firstLine(fd: sender, limit: 65536, timeout: 2))
    XCTAssertTrue(String(decoding: listing, as: UTF8.self).contains("list_apps"))
    shutdown(sender, SHUT_RDWR); wait(for: [done], timeout: 3)
  }

  func testStoppedReadScreenIsRefusedBeforeAccessibilityRead() {
    let server = Server(turns: TurnRegistry(sessionAvailable: { true }))
    XCTAssertThrowsError(try server.call(["name": "read_screen"], id: "read")) {
      XCTAssertTrue(["cancelled_or_stopped", "turn_unregistered_or_ended"].contains(($0 as? Refusal)?.code ?? ""))
    }
    XCTAssertNil(server.snapshot)
  }

  func testHumanInputNeverEndsAReplyButStopDoes() throws {
    let server = Server(turns: TurnRegistry(sessionAvailable: { true }))
    let state = ClientSession()
    let turn: [String: Any] = ["threadId": "thread", "participantId": "agent", "turnToken": String(repeating: "a", count: 64),
      "enabled": true, "effectiveAccess": "full", "grantScope": "scope"]
    _ = try server.turns.register(turn, control: -1)
    state.token = try server.turns.bind(turn, latch: state.latch)
    state.latch.setTap(true)
    state.latch.event(); state.latch.motion()
    XCTAssertNoThrow(try server.replyCheck(state, "reply"), "one mouse move closed the bot's connection")
    state.latch.stop()
    XCTAssertThrowsError(try server.replyCheck(state, "reply"))
  }

  func testOnlyPointerMotionLeavesAReadingUsable() throws {
    let latch = Latch(); latch.start(); latch.setTap(true)
    let tap = ActivityTap(latch)
    let epoch = latch.state().0
    tap.outside(.mouseMoved)
    XCTAssertNoThrow(try latch.check("x", epoch: epoch))
    for type: CGEventType in [.keyDown, .flagsChanged, .leftMouseDown, .leftMouseDragged, .scrollWheel] {
      let fresh = latch.state().0
      tap.outside(type)
      XCTAssertThrowsError(try latch.check("x", epoch: fresh), "\(type.rawValue)")
    }
  }

  func testRefusedRequestContainsOnlyFailureCode() throws {
    signal(SIGPIPE, SIG_IGN)
    let server = Server(turns: TurnRegistry(sessionAvailable: { true }))
    var sockets: [Int32] = [-1, -1]
    XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets), 0)
    let sender = sockets[0], client = sockets[1]
    defer { close(sender) }
    let done = expectation(description: "server closed")
    Thread.detachNewThread { server.read(client); done.fulfill() }
    Wire.send(["jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": [
      "name": "request_app", "arguments": ["app": "com.apple.TextEdit"]]], fd: sender)
    var buffer = [UInt8](repeating: 0, count: 65536)
    var bytes = Data()
    while !bytes.contains(10) {
      var ready = pollfd(fd: sender, events: Int16(POLLIN), revents: 0)
      guard Darwin.poll(&ready, 1, 2000) > 0 else { XCTFail("response timed out"); break }
      let n = Darwin.read(sender, &buffer, buffer.count)
      if n <= 0 { break }
      bytes.append(buffer, count: n)
    }
    shutdown(sender, SHUT_RDWR)
    wait(for: [done], timeout: 3)
    let reply = try XCTUnwrap(try JSONSerialization.jsonObject(with: bytes) as? [String: Any])
    let result = try XCTUnwrap(reply["result"] as? [String: Any])
    XCTAssertEqual(result["isError"] as? Bool, true)
    let content = try XCTUnwrap(result["content"] as? [[String: String]])
    XCTAssertEqual(content, [["type": "text", "text": "turn_unregistered_or_ended"]])
  }
}
