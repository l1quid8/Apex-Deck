import XCTest
import SpikeCore
@testable import SpikeApp

final class TextEditSelectionTests: XCTestCase {
  private var params: [String:Any] {
    let scope: [String:Any] = ["ownerId":"server", "ownerName":"QA host", "assistantName":"Alfred", "hostId":"local", "assistantId":"asst-4", "hostEndpointId":String(repeating:"1",count:64),
      "taskId":"task-1", "actionId":"task-1:sha256:" + String(repeating:"a",count:64), "attemptId":"task-1-op-1", "grantId":"test",
      "leaseMs":30000]
    return ["scope":scope,"threadId":"alfred-selection","participantId":"alfred-selection","effectiveAccess":"read","promptFree":false,"assistantFullAccess":false]
  }

  func testFixedOperationScopeAndAccess() throws {
    let scope = try SelectionScope(params)
    XCTAssertTrue(scope.destination.contains("server"))
    XCTAssertTrue(scope.destination.contains("asst-4"))
    XCTAssertTrue(scope.destination.contains(scope.endpoint))
    for (key,value) in ["leaseMs":30001,"ownerId":"local","assistantId":"a\nNew label","actionId":"other","attemptId":"other","target":"other"] as [String:Any] {
      var fields = scope.fields
      fields[key] = value
      var input = params
      input["scope"] = fields
      XCTAssertThrowsError(try SelectionScope(input))
    }
    for (key,value) in ["effectiveAccess":"full","promptFree":true,"assistantFullAccess":true] as [String:Any] {
      var input = params; input[key] = value
      XCTAssertThrowsError(try SelectionScope(input))
    }
  }

  func testNoReadOrReleaseUntilEachLocalDecision() throws {
    let scope = try SelectionScope(params)
    for allow in 0...2 {
      var shown = [String?](), reads = 0
      let reply = try? scope.review(check:{}, approve:{ text in
        shown.append(text)
        if shown.count > allow { throw Refusal("declined") }
      },observe:{
        reads += 1
        return (97,"Synthetic draft")
      })
      XCTAssertEqual(reads,allow)
      XCTAssertEqual(shown.count,min(2,allow+1))
      XCTAssertNil(shown[0])
      if allow > 0 { XCTAssertEqual(shown[1],"Synthetic draft") }
      XCTAssertEqual(reply?["confirmed"] as? Bool,allow == 2 ? true : nil)
      XCTAssertEqual(reply?["text"] as? String,allow == 2 ? "Synthetic draft" : nil)
    }
  }

  func testLostAuthorityAndSelectionChangesDiscardPreview() throws {
    let scope = try SelectionScope(params)
    for stop in 1...5 {
      var checks = 0
      XCTAssertThrowsError(try scope.review(check:{
        checks += 1
        if checks == stop { throw Refusal("stopped") }
      },approve:{ _ in },observe:{ (1,"Synthetic") }))
    }
    for changed in [(2,"café"),(1,"edited"),(1,"cafe\u{301}")] {
      var reads = 0
      XCTAssertThrowsError(try scope.review(check:{}, approve:{_ in},observe:{
        reads += 1
        return reads == 1 ? (1,"café") : changed
      }))
    }
    XCTAssertTrue(SelectionScope.permitted(String(repeating:"é",count:256)))
    for text in ["   ","\n", "Line\u{202e}1","Blank\0",String(repeating:"é",count:257)] {
      XCTAssertFalse(SelectionScope.permitted(text))
    }
  }
}
