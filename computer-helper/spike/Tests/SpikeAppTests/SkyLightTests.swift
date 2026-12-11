import AppKit
import CoreGraphics
import Foundation
import XCTest
@testable import SpikeApp
import SpikeCore

final class SkyLightTests: XCTestCase {
  func testWindowLocationCoordinateSpaceByMacOSMajorVersion() {
    XCTAssertFalse(SkyLight.windowLocationIsWindowLocal(majorVersion: 15))
    XCTAssertFalse(SkyLight.windowLocationIsWindowLocal(majorVersion: 26))
    XCTAssertTrue(SkyLight.windowLocationIsWindowLocal(majorVersion: 27))
    XCTAssertTrue(SkyLight.windowLocationIsWindowLocal(majorVersion: 28))
  }

  func testStampedWindowLocationPreservesOffScreenPrimer() {
    let origin = CGPoint(x: 200, y: 120)
    let point = CGPoint(x: 350, y: 240)
    XCTAssertEqual(SkyLight.stampedWindowLocation(screen: point, windowOrigin: origin, windowLocal: true),
      CGPoint(x: 150, y: 120))
    XCTAssertEqual(SkyLight.stampedWindowLocation(screen: point, windowOrigin: origin, windowLocal: false),
      point)
    let offScreen = CGPoint(x: -1, y: -1)
    XCTAssertEqual(SkyLight.stampedWindowLocation(screen: offScreen, windowOrigin: origin, windowLocal: true), offScreen)
    XCTAssertEqual(SkyLight.stampedWindowLocation(screen: offScreen, windowOrigin: origin, windowLocal: false), offScreen)
  }

  func testFocusRecordLayout() {
    let wid: CGWindowID = 0x1234_5678
    let focus = SkyLight.focusRecord(windowID: wid, focus: true)
    XCTAssertEqual(focus.count, 0xF8)
    XCTAssertEqual(focus[0x04], 0xF8)
    XCTAssertEqual(focus[0x08], 0x0D)
    XCTAssertEqual(focus[0x3C], 0x78)
    XCTAssertEqual(focus[0x3D], 0x56)
    XCTAssertEqual(focus[0x3E], 0x34)
    XCTAssertEqual(focus[0x3F], 0x12)
    XCTAssertEqual(focus[0x8A], 0x01)

    let defocus = SkyLight.focusRecord(windowID: wid, focus: false)
    XCTAssertEqual(defocus[0x8A], 0x02)
  }

  func testBackgroundLeftClickPlanIncludesChromiumPrimer() {
    let steps = SkyLight.backgroundClickPlan(
      screen: CGPoint(x: 500, y: 300),
      windowOrigin: CGPoint(x: 100, y: 50),
      buttonNumber: 0,
      count: 2,
      windowLocal: true
    )
    XCTAssertEqual(steps.map(\.kind), [.move, .primerDown, .primerUp, .down, .up, .down, .up])
    XCTAssertEqual(steps[0].windowLocation, CGPoint(x: 400, y: 250))
    XCTAssertEqual(steps[0].phase, 2)
    XCTAssertEqual(steps[1].screenPoint, CGPoint(x: -1, y: -1))
    XCTAssertEqual(steps[1].windowLocation, CGPoint(x: -1, y: -1))
    XCTAssertEqual(steps[1].phase, 1)
    XCTAssertEqual(steps[2].phase, 2)
    XCTAssertEqual(steps[3].clickState, 1)
    XCTAssertEqual(steps[4].clickState, 1)
    XCTAssertEqual(steps[5].clickState, 2)
    XCTAssertEqual(steps[6].clickState, 2)
    XCTAssertEqual(steps[6].delayAfterSeconds, 0)
  }

  func testBackgroundRightClickPlanSkipsLeftPrimer() {
    let steps = SkyLight.backgroundClickPlan(
      screen: CGPoint(x: 500, y: 300),
      windowOrigin: CGPoint(x: 100, y: 50),
      buttonNumber: 1,
      count: 1,
      windowLocal: false
    )
    XCTAssertEqual(steps.map(\.kind), [.move, .down, .up])
    XCTAssertEqual(steps[1].buttonNumber, 1)
    XCTAssertEqual(steps[1].windowLocation, CGPoint(x: 500, y: 300))
  }

  func testBackgroundIsDefaultAndNeverQuietlyBecomesForeground() throws {
    XCTAssertEqual(try Input.deliveryMode(foregroundRequested: false, skyLightAvailable: true, minimized: false, hidden: false), .background)
    XCTAssertEqual(try Input.deliveryMode(foregroundRequested: true, skyLightAvailable: true, minimized: false, hidden: false), .foreground)
    XCTAssertEqual(try Input.deliveryMode(foregroundRequested: true, skyLightAvailable: false, minimized: true, hidden: true), .foreground)
    func refusal(_ sky: Bool, _ min: Bool, _ hid: Bool) -> String? {
      do { _ = try Input.deliveryMode(foregroundRequested: false, skyLightAvailable: sky, minimized: min, hidden: hid); return nil }
      catch { return (error as? Refusal)?.code }
    }
    XCTAssertEqual(refusal(false, false, false), Input.backgroundUnavailable)
    XCTAssertEqual(refusal(true, true, false), Input.backgroundNeedsWindow)
    XCTAssertEqual(refusal(true, false, true), Input.backgroundNeedsWindow)
  }

  func testInputToolsExposeOptionalForegroundBoolean() {
    let byName = Dictionary(uniqueKeysWithValues: Server.tools.map { (($0["name"] as? String) ?? "", $0) })
    for name in ["click", "click_point", "drag", "scroll", "type_text", "press_key"] {
      let schema = byName[name]?["inputSchema"] as? [String: Any]
      let props = schema?["properties"] as? [String: Any]
      let fg = props?["foreground"] as? [String: Any]
      XCTAssertEqual(fg?["type"] as? String, "boolean", name)
      let required = schema?["required"] as? [String] ?? []
      XCTAssertFalse(required.contains("foreground"), name)
    }
  }

  func testSkyLightSymbolsResolveOnMacOS() {
    XCTAssertTrue(SkyLight.isAvailable)
    XCTAssertTrue(SkyLight.isFocusWithoutRaiseAvailable)
  }

  // asstra PR #110 finding 3: only a confirmed window selection lets keystrokes through.
  func testBackgroundFocusNeedsStatusZero() {
    XCTAssertNoThrow(try Input.requireBackgroundFocus(0))
    for status: Int32? in [nil, SkyLight.invalidConnectionStatus, -50, 1, -25204] {
      XCTAssertThrowsError(try Input.requireBackgroundFocus(status), "status \(String(describing: status))") {
        XCTAssertTrue(($0 as? Refusal)?.code.hasPrefix("background_focus_failed") == true)
      }
    }
  }

  func testSyntheticActivationAndKeyFocusEventsCarryExpectedMetadataAndTag() throws {
    let activated = try XCTUnwrap(SkyLight.appActivatedEvent(windowID: 77))
    XCTAssertEqual(activated.type.rawValue, BackgroundFocusPolicy.appKitDefinedType)
    XCTAssertEqual(activated.getIntegerValueField(.eventSourceUserData), SkyLight.syntheticFocusEventTag)
    XCTAssertEqual(activated.getIntegerValueField(BackgroundFocusPolicy.appKitSubtypeField), Int64(NSEvent.EventSubtype.applicationActivated.rawValue))
    XCTAssertEqual(activated.getIntegerValueField(CGEventField(rawValue: 51)!), 77)
    XCTAssertEqual(activated.getIntegerValueField(CGEventField(rawValue: 59)!), Int64(SkyLight.activationWindowModifierFlags))

    let deactivated = try XCTUnwrap(SkyLight.appDeactivatedEvent())
    XCTAssertEqual(deactivated.type.rawValue, BackgroundFocusPolicy.appKitDefinedType)
    XCTAssertEqual(deactivated.getIntegerValueField(.eventSourceUserData), SkyLight.syntheticFocusEventTag)
    XCTAssertEqual(deactivated.getIntegerValueField(BackgroundFocusPolicy.appKitSubtypeField), Int64(NSEvent.EventSubtype.applicationDeactivated.rawValue))

    let returned = try XCTUnwrap(SkyLight.keyFocusEvent(returned: true))
    XCTAssertEqual(returned.type.rawValue, BackgroundFocusPolicy.cpsNotificationType)
    XCTAssertEqual(returned.getIntegerValueField(.eventSourceUserData), SkyLight.syntheticFocusEventTag)
    XCTAssertEqual(UInt16(truncatingIfNeeded: returned.getIntegerValueField(BackgroundFocusPolicy.cpsSubtypeField)), UInt16(bitPattern: SkyLight.CPSSubtype.keyFocusReturned))

    let taken = try XCTUnwrap(SkyLight.keyFocusEvent(returned: false))
    XCTAssertEqual(taken.type.rawValue, BackgroundFocusPolicy.cpsNotificationType)
    XCTAssertEqual(taken.getIntegerValueField(.eventSourceUserData), SkyLight.syntheticFocusEventTag)
    XCTAssertEqual(UInt16(truncatingIfNeeded: taken.getIntegerValueField(BackgroundFocusPolicy.cpsSubtypeField)), UInt16(bitPattern: SkyLight.CPSSubtype.keyFocusTaken))
  }
}
