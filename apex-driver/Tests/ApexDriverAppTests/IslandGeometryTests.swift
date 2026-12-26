import CoreGraphics
import Testing
@testable import ApexDriverApp

/// Geometry is pure, so it can be checked without hardware.
struct IslandGeometryTests {
    /// Opening an app can shrink the Dock by a few points (81 to 78 here), which must never end the task that opened it.
    @Test func aDockThatGrowsOrShrinksDoesNotEndTheSession() {
        func display(_ bottom: CGFloat, id: UInt32 = 1, scale: CGFloat = 2, top: CGFloat = 849, left: CGFloat = 0) -> DisplayPlace {
            DisplayPlace(id: id, frame: CGRect(x: 0, y: 0, width: 1352, height: 878),
                         visible: CGRect(x: left, y: bottom, width: 1352 - left, height: top - bottom), scale: scale)
        }
        let before = [display(81)]
        let after = [display(78)]
        #expect(DisplayPlace.sameButForTheDock(before, after))
        #expect(DisplayPlace.sameButForTheDock(after, before))
        #expect(DisplayPlace.sameButForTheDock(before, before), "a notice about nothing")
        #expect(DisplayPlace.sameButForTheDock([display(0, left: 70)], [display(0, left: 64)]), "a Dock on the side")
        let external = DisplayPlace(id: 2, frame: CGRect(x: 0, y: 878, width: 1920, height: 1080),
                                    visible: CGRect(x: 0, y: 878, width: 1920, height: 1050), scale: 1)
        #expect(DisplayPlace.sameButForTheDock(before + [external], after + [external]))
        #expect(!DisplayPlace.sameButForTheDock(before + [external], [external] + after))
        #expect(!DisplayPlace.sameButForTheDock(before, before + [external]), "a display was plugged in")
        #expect(!DisplayPlace.sameButForTheDock([], []))
        for changed in [[], [display(-1)], [display(849)], [display(78, id: 2)], [display(78, scale: 1)], [display(78, top: 840)]] {
            #expect(!DisplayPlace.sameButForTheDock(before, changed))
        }
    }

    private let screen = CGRect(x: 0, y: 0, width: 1512, height: 982)
    // Real readings from a 14-inch MacBook Pro: the areas either side of the camera.
    private let left = CGRect(x: 0, y: 950, width: 663.5, height: 32)
    private let right = CGRect(x: 848.5, y: 950, width: 663.5, height: 32)

    @Test func fractionalMenuDoesNotCoverTheForegroundTabStripWhileWorking() throws {
        let bounds = CGRect(x:0,y:0,width:1352,height:878)
        let layout = try #require(IslandLayout(screen:bounds,
            visibleFrame:CGRect(x:0,y:86,width:1352,height:763),
            left:CGRect(x:0,y:849.5,width:593.5,height:28.5),
            right:CGRect(x:758.5,y:849.5,width:593.5,height:28.5)))
        let wings = layout.hitAreas(shelfOpen:false)
        #expect(wings.count == 2)
        #expect(wings.allSatisfy { $0.height == 28 && $0.minY == 0 })
        let open = layout.hitAreas(shelfOpen:true)
        #expect(Array(open.prefix(2)) == wings)
        #expect(open.last?.minY == 28)
        let tab = CGRect(x:578,y:809,width:248,height:40)
        let strip = try #require(layout.placement.wings.first).union(try #require(layout.placement.wings.last))
        #expect(!strip.intersects(tab))
        #expect(layout.exclusion.intersects(tab))
        #expect(IslandRects.global(frame:strip,primaryScreenHeight:878) == [468,0,416,28])
        #expect(!wings.contains(where:{ $0.contains(CGPoint(x:strip.width/2,y:14)) }))
    }

    @Test func wingsFlankTheCameraInsideTheMenuBar() throws {
        let layout = try #require(IslandLayout(screen: screen, left: left, right: right))
        guard case .notch(let leftWing, let rightWing) = layout.placement else {
            Issue.record("expected notch wings"); return
        }
        #expect(!layout.isPill)
        #expect(leftWing.maxX == left.maxX)
        #expect(rightWing.minX == right.minX)
        #expect(leftWing.maxY == screen.maxY)
        #expect(leftWing.height == IslandLayout.barHeight)
        #expect(leftWing.width <= IslandLayout.wingWidth)
        #expect(!leftWing.intersects(CGRect(x: left.maxX, y: 950, width: 185, height: 32)))
    }

    /// On a notch and on a pill, the shelf grows until a step to approve fits, and every part of the Island agrees on it.
    @Test func theShelfGrowsForALongStepToApprove() throws {
        let visible = CGRect(x: 0, y: 0, width: 1512, height: 950)
        for layout in [IslandLayout(screen: screen, left: left, right: right),
                       IslandLayout(screen: screen, visibleFrame: visible, left: nil, right: nil)] {
            let layout = try #require(layout)
            func extra(_ words: String) -> CGFloat {
                ShelfRow.extraHeight(for: .confirm(words), shelfWidth: layout.shelf.width)
            }
            #expect(extra("Click “Send”?") == 0)
            let some = extra(String(repeating: "four ", count: 60)), more = extra(String(repeating: "four ", count: 120))
            #expect(some > 0 && more > some)
            #expect(extra("One\nTwo\nThree\nFour") > 0)
            // Nothing else ever changes the height.
            #expect(ShelfRow.extraHeight(for: ShelfMessage(.steer, String(repeating: "four ", count: 60)), shelfWidth: layout.shelf.width) == 0)
            let grown = try #require(layout.growing(by: more))
            #expect(grown.shelf.height == IslandLayout.shelfHeight + more && grown.shelf.maxY == layout.shelf.maxY)
            #expect(grown.panelFrame(shelfOpen: true) == grown.exclusion && grown.exclusion.minY == grown.shelf.minY)
            #expect(grown.panelFrame(shelfOpen: false) == layout.panelFrame(shelfOpen: false))
            #expect(grown.hitAreas(shelfOpen: true).last?.height == grown.shelf.height)
            #expect(layout.growing(by: 0) == layout)
            #expect(layout.growing(by: 2_000) == nil && layout.growing(by: .infinity) == nil, "no room on this screen")
            #expect(layout.growing(by: extra(String(repeating: "four ", count: 220))) != nil, "the longest typed instruction fits")
        }
    }

    @Test func wingsShrinkOnANarrowScreen() throws {
        let narrow = CGRect(x: 0, y: 0, width: 640, height: 400)
        let layout = try #require(IslandLayout(screen: narrow,
                                              left: CGRect(x: 0, y: 368, width: 270, height: 32),
                                              right: CGRect(x: 370, y: 368, width: 270, height: 32)))
        for wing in layout.placement.wings {
            #expect(wing.minX >= narrow.minX)
            #expect(wing.maxX <= narrow.maxX)
        }
    }

    @Test func externalDisplayGetsAPillBelowTheMenuBar() throws {
        let visible = CGRect(x: 0, y: 0, width: 1512, height: 982 - 32)
        let layout = try #require(IslandLayout(screen: screen, visibleFrame: visible, left: nil, right: nil))
        #expect(layout.isPill)
        guard case .pill(let rect) = layout.placement else {
            Issue.record("expected a pill"); return
        }
        #expect(rect.maxY == screen.maxY - IslandLayout.barHeight - IslandLayout.pillInset)
        #expect(rect.midX == screen.midX)
        #expect(rect.width <= IslandLayout.pillWidth)
        #expect(screen.contains(rect))
    }

    @Test func externalPillSitsBelowTheTopEdgeWhenTheMenuBarIsHidden() throws {
        // An auto-hidden menu bar leaves visibleFrame at the top edge.
        let layout = try #require(IslandLayout(screen: screen, visibleFrame: screen, left: nil, right: nil))
        guard case .pill(let rect) = layout.placement else {
            Issue.record("expected a pill"); return
        }
        #expect(rect.maxY == screen.maxY - IslandLayout.pillInset)
        #expect(screen.contains(rect))
    }

    @Test func pillIsNarrowerThanANarrowScreen() throws {
        let narrow = CGRect(x: 0, y: 0, width: 320, height: 240)
        let layout = try #require(IslandLayout(screen: narrow, left: nil, right: nil))
        let rect = try #require(layout.placement.wings.first)
        #expect(rect.width == 320 - 2 * IslandLayout.pillInset)
    }

    @Test func tinyOrUnusableAreasFallBackToThePill() throws {
        #expect(IslandLayout(screen: CGRect(x: 0, y: 0, width: 200, height: 120), left: nil, right: nil) == nil)
        // Areas that are not at the top are not a notch.
        let low = try #require(IslandLayout(screen: screen,
                                           left: CGRect(x: 0, y: 600, width: 600, height: 32),
                                           right: CGRect(x: 800, y: 600, width: 600, height: 32)))
        #expect(low.isPill)
        // A camera gap with too little room on both sides is a pill too.
        let cramped = try #require(IslandLayout(screen: screen,
                                               left: CGRect(x: 0, y: 950, width: 40, height: 32),
                                               right: CGRect(x: 1470, y: 950, width: 42, height: 32)))
        #expect(cramped.isPill)
        // Overlapping or inverted areas are a pill as well.
        let inverted = try #require(IslandLayout(screen: screen, left: right, right: left))
        #expect(inverted.isPill)
    }

    @Test func shelfHangsUnderTheWingsAndExclusionCoversBoth() throws {
        let layout = try #require(IslandLayout(screen: screen, left: left, right: right))
        let shelf = layout.shelf
        #expect(shelf.maxY == layout.placement.wings[0].minY)
        #expect(shelf.minX == layout.placement.wings[0].minX)
        #expect(shelf.maxX == layout.placement.wings[1].maxX)
        let exclusion = layout.exclusion
        #expect(exclusion.minY == shelf.minY)
        #expect(exclusion.maxY == screen.maxY)
        #expect(exclusion.contains(shelf))
        for wing in layout.placement.wings { #expect(exclusion.contains(wing)) }
    }

    @Test func shelfAndWingsAreClickableInPanelCoordinates() throws {
        let layout = try #require(IslandLayout(screen: screen, left: left, right: right))
        let closed = layout.hitAreas(shelfOpen: false)
        #expect(closed.count == 2)
        for area in closed { #expect(area.minY == 0 && area.height == IslandLayout.barHeight) }
        let open = layout.hitAreas(shelfOpen: true)
        #expect(open.count == 3)
        let shelfArea = try #require(open.last)
        // The shelf sits directly below the wings, never on top of them.
        #expect(shelfArea.minY == IslandLayout.barHeight)
        #expect(shelfArea.height == IslandLayout.shelfHeight)
        #expect(shelfArea.width == layout.exclusion.width)
        for wing in open.dropLast() { #expect(!wing.intersects(shelfArea)) }
    }

    @Test func pillShelfIsClickableToo() throws {
        let layout = try #require(IslandLayout(screen: screen, left: nil, right: nil))
        let open = layout.hitAreas(shelfOpen: true)
        #expect(open.count == 2)
        let shelfArea = try #require(open.last)
        #expect(shelfArea.minY == IslandLayout.barHeight)
        #expect(shelfArea.width == layout.placement.wings[0].width)
        #expect(open[0].width == layout.placement.wings[0].width)
    }

    @Test func pointerScreenWinsAndEmptyFallsBackToNil() throws {
        let secondFrame = CGRect(x: 1512, y: 0, width: 1920, height: 1080)
        let second = IslandScreen(frame: secondFrame, visibleFrame: secondFrame, leftArea: nil, rightArea: nil)
        let main = IslandScreen(frame: screen, visibleFrame: screen, leftArea: left, rightArea: right)
        let onSecond = try #require(IslandPlacement.current(screens: [main, second],
                                                           pointer: CGPoint(x: 2000, y: 500)))
        #expect(onSecond.isPill)
        let elsewhere = try #require(IslandPlacement.current(screens: [main, second],
                                                            pointer: CGPoint(x: -50, y: -50)))
        #expect(!elsewhere.isPill)
        #expect(IslandPlacement.current(screens: [], pointer: .zero) == nil)
    }
}
