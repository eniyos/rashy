import CoreGraphics
import Testing
@testable import RashyClient

/// The confirmation pill stays wholly on screen: below the companion when it
/// fits, above it near the bottom edge, and clamped horizontally at the sides.
@Suite struct PillLayoutTests {
    let display = CGSize(width: 1000, height: 800)
    let pill = CGSize(width: 300, height: 34)

    func rect(_ companion: CGPoint, pill: CGSize? = nil, display: CGSize? = nil) -> CGRect {
        OverlayRootView.pillRect(companion: companion, pillSize: pill ?? self.pill, display: display ?? self.display)
    }

    @Test func pillStaysCentredBelowTheCompanionWhenItFits() {
        let companion = CGPoint(x: 500, y: 300)
        let r = rect(companion)
        #expect(r.midX == companion.x)
        #expect(r.midY == companion.y + Theme.Buddy.pillGap + 15)
        #expect(r.origin == CGPoint(x: 350, y: 320))
        #expect(r.size == pill)
    }

    @Test func pillMovesAboveTheCompanionNearTheBottomEdge() {
        let companion = CGPoint(x: 500, y: 790)
        let r = rect(companion)
        #expect(r.midY == companion.y - Theme.Buddy.pillGap - 15)
        #expect(r.midY < companion.y)
        #expect(r.minY >= 0 && r.maxY <= display.height)
    }

    @Test func pillClampsHorizontallyAtTheLeftAndRightEdges() {
        let left = rect(CGPoint(x: 0, y: 300))
        #expect(left.minX == 0 && left.maxX <= display.width)
        #expect(left.width == pill.width)
        let right = rect(CGPoint(x: 1000, y: 300))
        #expect(right.maxX == display.width && right.minX >= 0)
        #expect(right.width == pill.width)
    }

    @Test func pillClampsBothAxesAtCornersAndOffScreenCompanions() {
        for companion in [CGPoint(x: 0, y: 800), CGPoint(x: 1000, y: 0),
                          CGPoint(x: -200, y: 900), CGPoint(x: 1200, y: -200)] {
            let r = rect(companion)
            #expect(r.minX >= 0 && r.maxX <= display.width, "x inside for \(companion)")
            #expect(r.minY >= 0 && r.maxY <= display.height, "y inside for \(companion)")
            #expect(r.width == pill.width && r.height == pill.height)
        }
    }

    @Test func pillNearThePointerAtTheBottomRightCornerIsOnScreenAndClickable() {
        // The pointer sits on the display's bottom-right corner; the companion's
        // tip follows the pointer plus its rest offset, just past the edge.
        let pointer = CGPoint(x: display.width, y: display.height)
        let tip = CGPoint(x: pointer.x + Theme.Buddy.restOffset.width, y: pointer.y + Theme.Buddy.restOffset.height)
        #expect(OverlayRootView.isOnThisScreen(tip: tip, size: display))
        let companion = CursorSprite.center(for: .waiting, hotspotAt: tip)
        let r = rect(companion)
        #expect(r.minX >= 0 && r.maxX <= display.width)
        #expect(r.minY >= 0 && r.maxY <= display.height)
        #expect(r.size == pill)
    }

    @Test func onThisScreenAcceptsATipAtTheEdgeButNotFarOutside() {
        #expect(OverlayRootView.isOnThisScreen(tip: CGPoint(x: 0, y: 0), size: display))
        #expect(OverlayRootView.isOnThisScreen(tip: CGPoint(x: display.width, y: display.height), size: display))
        #expect(OverlayRootView.isOnThisScreen(tip: CGPoint(x: display.width + 24, y: display.height + 20), size: display))
        #expect(!OverlayRootView.isOnThisScreen(tip: CGPoint(x: display.width + 120, y: 400), size: display))
        #expect(!OverlayRootView.isOnThisScreen(tip: CGPoint(x: -120, y: 400), size: display))
    }
}
