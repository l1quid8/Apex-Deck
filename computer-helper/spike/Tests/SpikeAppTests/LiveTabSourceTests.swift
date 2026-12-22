#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import XCTest
@testable import SpikeApp

final class LiveTabSourceTests: XCTestCase {
  func testOnlyAnIdleEmptyPageComboBoxCanPrecedeANativeTabPress() throws {
    let document = CGRect(x:0,y:100,width:800,height:600)
    func source(role: String = "AXComboBox", subrole: String? = "", enabled: Bool? = true,
      focused: Bool? = true, expanded: Bool? = false, count: Int? = 0,
      range: NSRange? = NSRange(location:0,length:0), onlyRange: Bool = true,
      unmarked: Bool = true, path: [Int]? = [3,4],
      frame: CGRect? = CGRect(x:50,y:133,width:320,height:26)) -> LiveTabSource<Int>? {
      .init(role:role,subrole:subrole,enabled:enabled,focused:focused,expanded:expanded,
        count:count,range:range,onlyRange:onlyRange,unmarked:unmarked,
        document:document,frame:frame,path:path)
    }
    let before = try XCTUnwrap(source())
    XCTAssertEqual(before,source())
    XCTAssertNotEqual(before,source(path:[2,4]))
    XCTAssertNotEqual(before,source(frame:CGRect(x:51,y:133,width:320,height:26)))
    for role in ["AXSecureTextField","AXTextArea","AXSearchField","AXTextField","AXMenu"] {
      XCTAssertNil(source(role:role))
    }
    XCTAssertNil(source(subrole:"AXPassword"))
    XCTAssertNil(source(subrole:"AXSecureTextField"))
    XCTAssertNil(source(subrole:nil))
    XCTAssertNil(source(enabled:nil))
    XCTAssertNil(source(enabled:false))
    XCTAssertNil(source(focused:nil))
    XCTAssertNil(source(focused:false))
    XCTAssertNil(source(expanded:true))
    XCTAssertNil(source(expanded:nil))
    XCTAssertNil(source(count:nil))
    XCTAssertNil(source(count:1))
    XCTAssertNil(source(range:nil))
    XCTAssertNil(source(range:NSRange(location:1,length:0)))
    XCTAssertNil(source(range:NSRange(location:0,length:1)))
    XCTAssertNil(source(onlyRange:false))
    XCTAssertNil(source(unmarked:false))
    XCTAssertNil(source(path:nil))
    XCTAssertNil(source(path:[]))
    XCTAssertNil(source(frame:nil))
    XCTAssertNil(source(frame:.zero))
    XCTAssertNil(source(frame:document.offsetBy(dx:0,dy:-1)))
  }
}
#endif
