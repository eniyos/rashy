import CoreGraphics
import Testing
@testable import RashyCore

@Suite struct MappingAndPlanTests {
    let main = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2)

    @Test func frameSizeCapsLongEdge() {
        let (w, h) = Mapping.frameSize(widthPt: 1512, heightPt: 982, scale: 2)
        #expect(w == 1280)
        #expect(h == 831)
        let (w2, h2) = Mapping.frameSize(widthPt: 800, heightPt: 600, scale: 1)
        #expect(w2 == 800 && h2 == 600)
    }

    @Test func toGlobalAndBack() {
        let m = Mapping(shotW: 1280, shotH: 831, display: main)
        let p = m.toGlobal(640, 415)
        #expect(abs(p.x - 756.6) < 0.2)
        #expect(abs(p.y - 491.0) < 0.6)
        let s = m.toShot(p.x, p.y)
        #expect(s?.x == 640)
        #expect(s?.y == 415)
        // clamps outside points
        let c = m.toGlobal(-50, 99999)
        #expect(c.x > 0 && c.y < 982)
    }

    @Test func shotRectMapsFootprintRectsToFramePixels() {
        let m = Mapping(shotW: 1280, shotH: 831, display: main)
        let f = m.frameScale
        let s = m.shotRect(CGRect(x: 100, y: 50, width: 60, height: 30))
        #expect(s != nil)
        #expect(abs(s!.minX - 100 * f.x) < 0.001 && abs(s!.maxX - 160 * f.x) < 0.001)
        #expect(abs(s!.minY - 50 * f.y) < 0.001 && abs(s!.maxY - 80 * f.y) < 0.001)
        // Rects off this frame are nil; a rect crossing the edge is clipped.
        #expect(m.shotRect(CGRect(x: -100, y: 100, width: 50, height: 50)) == nil)
        #expect(m.shotRect(CGRect(x: 1512, y: 0, width: 10, height: 10)) == nil)
        let clipped = m.shotRect(CGRect(x: -10, y: -10, width: 30, height: 30))
        #expect(clipped?.minX == 0 && clipped?.minY == 0 && clipped!.maxX > 0 && clipped!.maxY > 0)
        // A Private-mode crop / secondary display maps through its source rect.
        let crop = Mapping(frameWidth: 872, frameHeight: 576,
                           source: DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2))
        let c = crop.shotRect(CGRect(x: 1044 + 109, y: 662 + 72, width: 109, height: 72))
        #expect(abs(c!.minX - 218) < 0.001 && abs(c!.minY - 144) < 0.001)
        #expect(abs(c!.width - 218) < 0.001 && abs(c!.height - 144) < 0.001)
    }

    @Test func secondaryDisplayWithNegativeOrigin() {
        let left = DisplayGeometry(id: 2, x: -1920, y: -200, widthPt: 1920, heightPt: 1080, scale: 1)
        let m = Mapping(shotW: 1280, shotH: 720, display: left)
        let p = m.toGlobal(0, 0)
        #expect(abs(p.x - (-1919.2)) < 0.1)
        #expect(abs(p.y - (-199.25)) < 0.06)
        #expect(m.toShot(10, 10) == nil)  // that point is on the main display
        #expect(left.contains(-5, 0))
        #expect(!left.contains(5, 0))
    }

    @Test func planClickAndDouble() throws {
        var held = HeldState()
        let m = Mapping(shotW: 1512, shotH: 982, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 1))
        let evs = try EventPlanner.plan(.click(x: 10, y: 20, button: .left, count: 1), mapping: m, held: &held)
        #expect(evs.map(\.kind) == [.mouseMove, .mouseDown, .mouseUp])
        #expect(evs[1].x == 10.5)
        let dbl = try EventPlanner.plan(.double(x: 10, y: 20), mapping: m, held: &held)
        #expect(dbl.filter { $0.kind == .mouseDown }.map(\.clickState) == [1, 2])
        #expect(throws: EventPlanner.PlanError.noMapping) { try EventPlanner.plan(.move(x: 1, y: 1), mapping: nil, held: &held) }
    }

    @Test func planPressWithHeldModifier() throws {
        var held = HeldState()
        _ = try EventPlanner.plan(.hold(key: "shift"), mapping: nil, held: &held)
        #expect(held.flags == 0x0002_0000)
        let evs = try EventPlanner.plan(.press(keys: ["cmd", "t"]), mapping: nil, held: &held)
        #expect(evs.map(\.describe) == [
            "key_down(cmd=0x37) flags=0x120000",
            "key_down(t=0x11) flags=0x120000",
            "key_up(t=0x11) flags=0x120000",
            "key_up(cmd=0x37) flags=0x20000",
        ])
    }

    @Test func holdMouseMakesMoveADrag() throws {
        var held = HeldState()
        let m = Mapping(shotW: 100, shotH: 100, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 100, scale: 1))
        _ = try EventPlanner.plan(.holdMouse(button: .left), mapping: m, held: &held)
        let mv = try EventPlanner.plan(.move(x: 50, y: 50), mapping: m, held: &held)
        #expect(mv.first?.kind == .mouseDrag)
        _ = try EventPlanner.plan(.hold(key: "cmd"), mapping: nil, held: &held)
        #expect(held.names == ["cmd", "mouse_left"])
        let rel = EventPlanner.releaseAll(&held)
        #expect(rel.map(\.kind) == [.mouseUp, .keyUp])
        #expect(held.isEmpty)
    }

    @Test func releaseAllAtThePressPointDragsBackThenLetsGoThere() {
        var held = HeldState()
        held.button = .left
        held.keys = ["shift"]
        let rel = EventPlanner.releaseAll(&held, at: (x: 10, y: 72))
        #expect(rel.map(\.kind) == [.mouseDrag, .mouseUp, .keyUp])
        #expect(rel[0].x == 10 && rel[0].y == 72 && rel[1].x == 10 && rel[1].y == 72)
        #expect(held.isEmpty)
    }

    @Test func typeChunksAt20UTF16Units() throws {
        var held = HeldState()
        let text = String(repeating: "a", count: 45)
        let evs = try EventPlanner.plan(.type(text: text), mapping: nil, held: &held)
        #expect(evs.map { $0.text?.count ?? 0 } == [20, 20, 5])
        // emoji are 2 UTF-16 units and must not be split
        let e = try EventPlanner.plan(.type(text: String(repeating: "\u{1F600}", count: 11)), mapping: nil, held: &held)
        #expect(e.map { $0.text?.utf16.count ?? 0 } == [20, 2])
    }

    @Test func scrollDirection() throws {
        var held = HeldState()
        let m = Mapping(shotW: 100, shotH: 100, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 100, scale: 1))
        let evs = try EventPlanner.plan(.scroll(x: 5, y: 5, dx: 0, dy: 120), mapping: m, held: &held)
        #expect(evs[1].dy == -3)
        let small = try EventPlanner.plan(.scroll(x: 5, y: 5, dx: 0, dy: -5), mapping: m, held: &held)
        #expect(small[1].dy == 1)
    }

    struct MappingCase {
        let name: String
        let source: DisplayGeometry
        let shotW: Int
        let shotH: Int
    }

    static let mappingCases: [MappingCase] = [
        .init(name: "retina 1512x982 capped at 1280",
              source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2), shotW: 1280, shotH: 831),
        .init(name: "retina 1470x956 native 2940",
              source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1470, heightPt: 956, scale: 2), shotW: 2940, shotH: 1912),
        .init(name: "1x 1470x956 capped at 1280",
              source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1470, heightPt: 956, scale: 1), shotW: 1280, shotH: 832),
        .init(name: "1x 1470x956 native",
              source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1470, heightPt: 956, scale: 1), shotW: 1470, shotH: 956),
        .init(name: "private crop moved and resized",
              source: DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2), shotW: 872, shotH: 576),
        .init(name: "private crop on the left at 1x",
              source: DisplayGeometry(id: 2, x: -120, y: 300, widthPt: 640, heightPt: 400, scale: 1), shotW: 640, shotH: 400),
        .init(name: "second display negative origin",
              source: DisplayGeometry(id: 2, x: -1920, y: -200, widthPt: 1920, heightPt: 1080, scale: 1), shotW: 1280, shotH: 720),
        .init(name: "retina second display negative origin",
              source: DisplayGeometry(id: 2, x: -2560, y: -360, widthPt: 2560, heightPt: 1440, scale: 2), shotW: 1280, shotH: 720),
        .init(name: "changed resolution 1470x956@2",
              source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1470, heightPt: 956, scale: 2), shotW: 1280, shotH: 832),
    ]

    @Test func mappingLandsWithinTwoPixelsAcrossDisplaysScalesAndCrops() {
        for c in Self.mappingCases {
            let m = Mapping(frameWidth: c.shotW, frameHeight: c.shotH, source: c.source)
            #expect(m.sourceRect == CGRect(x: c.source.x, y: c.source.y, width: c.source.widthPt, height: c.source.heightPt),
                    "\(c.name)")
            #expect(m.pixelScale == c.source.scale, "\(c.name)")
            let pxPtX = c.source.widthPt / Double(c.shotW), pxPtY = c.source.heightPt / Double(c.shotH)
            #expect(abs(m.downscale.x - (Double(c.shotW) / c.source.widthPt) / c.source.scale) < 0.0001, "\(c.name)")
            #expect(abs(m.downscale.y - (Double(c.shotH) / c.source.heightPt) / c.source.scale) < 0.0001, "\(c.name)")
            var points = [(0, 0), (c.shotW - 1, 0), (0, c.shotH - 1), (c.shotW / 2, c.shotH / 2), (c.shotW - 1, c.shotH - 1)]
            points.append((min(123, c.shotW - 1), min(456, c.shotH - 1)))
            for (x, y) in points {
                let g = m.toGlobal(Double(x), Double(y))
                let ex = c.source.x + (Double(x) + 0.5) * pxPtX
                let ey = c.source.y + (Double(y) + 0.5) * pxPtY
                #expect(abs(g.x - ex) <= 2 * pxPtX, "\(c.name) (\(x),\(y))")
                #expect(abs(g.y - ey) <= 2 * pxPtY, "\(c.name) (\(x),\(y))")
                #expect(g.x >= c.source.x && g.x < c.source.x + c.source.widthPt, "\(c.name)")
                #expect(g.y >= c.source.y && g.y < c.source.y + c.source.heightPt, "\(c.name)")
                let back = m.toShot(g.x, g.y)
                #expect(back?.x == x && back?.y == y, "\(c.name) (\(x),\(y))")
            }
            let low = m.toGlobal(-100, -100), zero = m.toGlobal(0, 0)
            #expect(low.x == zero.x && low.y == zero.y, "\(c.name)")
            let high = m.toGlobal(Double(c.shotW + 100), Double(c.shotH + 100))
            let last = m.toGlobal(Double(c.shotW - 1), Double(c.shotH - 1))
            #expect(high.x == last.x && high.y == last.y, "\(c.name)")
            #expect(m.toShot(c.source.x - 0.01, c.source.y) == nil, "\(c.name)")
            #expect(m.toShot(c.source.x, c.source.y - 0.01) == nil, "\(c.name)")
            #expect(m.toShot(c.source.x + c.source.widthPt, c.source.y) == nil, "\(c.name)")
            #expect(m.toShot(c.source.x, c.source.y + c.source.heightPt) == nil, "\(c.name)")
            // Window-frame corners: 0 is the source origin, shotW/shotH the far edge.
            let corner0 = m.toGlobalCorner(0, 0)
            #expect(abs(corner0.x - c.source.x) < 0.051 && abs(corner0.y - c.source.y) < 0.051, "\(c.name)")
            let corner1 = m.toGlobalCorner(Double(c.shotW), Double(c.shotH))
            #expect(abs(corner1.x - (c.source.x + c.source.widthPt)) < 0.051, "\(c.name)")
            #expect(abs(corner1.y - (c.source.y + c.source.heightPt)) < 0.051, "\(c.name)")
            let d = m.scaleDelta(Double(c.shotW), Double(c.shotH))
            #expect(abs(d.0 - c.source.widthPt) < 0.0001 && abs(d.1 - c.source.heightPt) < 0.0001, "\(c.name)")
            let clamped0 = m.toGlobalCorner(-20, -20)
            #expect(clamped0.x == corner0.x && clamped0.y == corner0.y, "\(c.name)")
            let clamped1 = m.toGlobalCorner(Double(c.shotW + 20), Double(c.shotH + 20))
            #expect(clamped1.x == corner1.x && clamped1.y == corner1.y, "\(c.name)")
        }
    }

    @Test func actualFrameSizeDrivesTheMappingAndChangedResolutionUsesNewBounds() {
        // A frame whose actual pixels differ from frameSize (an external
        // capture, a changed mode, a resized crop) still maps through its real dimensions.
        let source = DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2)
        let m = Mapping(frameWidth: 1000, frameHeight: 600, source: source)
        let g = m.toGlobal(500, 300)
        #expect(abs(g.x - (1044 + 500.5 * 436 / 1000)) <= 2 * 436 / 1000)
        #expect(abs(g.y - (662 + 300.5 * 288 / 600)) <= 2 * 288 / 600)
        #expect(m.toShot(g.x, g.y)?.x == 500 && m.toShot(g.x, g.y)?.y == 300)
        // The same screenshot pixel maps differently after a resolution change;
        // the new geometry maps through the new bounds.
        let old = Mapping(frameWidth: 1280, frameHeight: 831, source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2))
        let new = Mapping(frameWidth: 1280, frameHeight: 832, source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1470, heightPt: 956, scale: 2))
        let oldPoint = old.toGlobal(1279, 830), newPoint = new.toGlobal(1279, 830)
        #expect(oldPoint.x != newPoint.x)
        #expect(abs(newPoint.x - 1279.5 * 1470 / 1280) <= 2 * 1470 / 1280)
        #expect(abs(newPoint.y - 830.5 * 956 / 832) <= 2 * 956 / 832)
        // pixelScale and downscale reflect the capture scale and cap.
        #expect(new.pixelScale == 2 && abs(new.downscale.x - (1280 / 1470 / 2)) < 0.0001)
        // frameSize rounds halves the same way as the Python capture helpers.
        let (w1, h1) = Mapping.frameSize(widthPt: 1470, heightPt: 956, scale: 2)
        #expect(w1 == 1280 && h1 == 832)
        let (w2, h2) = Mapping.frameSize(widthPt: 1470, heightPt: 956, scale: 1)
        #expect(w2 == 1280 && h2 == 832)
    }
}
