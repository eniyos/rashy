import CoreGraphics
import Testing
import RashyCore
@testable import RashyClient

struct FrameGateDriftTests {
    @Test func reportsGradualChangesAgainstTheLastChangedFrame() {
        var gate = FrameGate(threshold: 6)
        var grid = [UInt8](repeating: 80, count: FrameGate.cols * FrameGate.rows)
        let changedCell = 10 * FrameGate.cols + 9
        #expect(gate.feed(grid, width: 1280, height: 800) == [0, 0, 1280, 800])

        grid[changedCell] = 84
        #expect(gate.feed(grid, width: 1280, height: 800) == nil)
        grid[changedCell] = 88
        #expect(gate.feed(grid, width: 1280, height: 800) == [45, 50, 5, 5])
        #expect(gate.feed(grid, width: 1280, height: 800) == nil)
    }

    @Test func aResizedFrameIsReportedWholeAndBecomesTheNewBaseline() {
        var gate = FrameGate(threshold: 6)
        let grid = [UInt8](repeating: 80, count: FrameGate.cols * FrameGate.rows)
        #expect(gate.feed(grid, width: 1280, height: 831) == [0, 0, 1280, 831])
        #expect(gate.feed(grid, width: 1280, height: 831) == nil)
        // Same pixels, different frame size (a changed resolution or a new
        // Private-mode crop): the whole new frame is reported and replaces the baseline.
        #expect(gate.feed(grid, width: 1280, height: 832) == [0, 0, 1280, 832])
        #expect(gate.feed(grid, width: 1280, height: 832) == nil)
        gate.reset()
        #expect(gate.feed(grid, width: 1470, height: 956) == [0, 0, 1470, 956])
    }

    /// The merged bounding rect of two far-apart changes covers the space
    /// between them, but the mask only holds the cells that really changed.
    @Test func feedChangeCarriesTheChangedCellsBesideTheBoundingRect() {
        var gate = FrameGate(threshold: 6)
        var grid = [UInt8](repeating: 80, count: FrameGate.cols * FrameGate.rows)
        let first = gate.feedChange(grid, width: 1280, height: 832)
        #expect(first?.rect == [0, 0, 1280, 832])
        #expect(first?.mask.isEmpty == false)
        #expect(first?.mask.hits(x: 100, y: 100, radius: 0) == true)
        #expect(gate.feedChange(grid, width: 1280, height: 832) == nil)

        grid[10 * FrameGate.cols + 10] = 200  // cell (10, 10): x 50..55, y 52..57
        grid[80 * FrameGate.cols + 220] = 200  // cell (220, 80): x 1100..1105, y 416..421
        let change = gate.feedChange(grid, width: 1280, height: 832)
        #expect(change?.rect == [50, 52, 1055, 369])
        let mask = change?.mask
        #expect(mask?.changed(col: 10, row: 10) == true)
        #expect(mask?.changed(col: 220, row: 80) == true)
        #expect(mask?.changed(col: 120, row: 40) == false)
        // The bbox covers (600, 200); the mask does not.
        #expect(mask?.hits(x: 600, y: 200, radius: 48) == false)
        #expect(mask?.hits(x: 52, y: 54, radius: 0) == true)
        #expect(mask?.hits(x: 1102, y: 418, radius: 0) == true)
        #expect(mask?.hits(x: 1160, y: 418, radius: 48) == false)
        #expect(gate.feedChange(grid, width: 1280, height: 832) == nil)
    }

    /// A drawing Rashy paints and animates over the target is its own pixels,
    /// not a screen change: ignored cells keep the pre-drawing baseline, so a
    /// click on the drawn target is not stale; a real change underneath is
    /// flagged once the drawing is gone.
    @Test func feedChangeIgnoresOwnDrawingFootprints() {
        let w = 1280, h = 832
        let drawing = CGRect(x: 950, y: 160, width: 100, height: 50)
        var gate = FrameGate(threshold: 6)
        let app = [UInt8](repeating: 80, count: FrameGate.cols * FrameGate.rows)
        let first = gate.feedChange(app, width: w, height: h)
        #expect(first?.rect == [0, 0, w, h])

        func cells(_ grid: inout [UInt8], in r: CGRect, _ value: UInt8) {
            let cw = Double(w) / Double(FrameGate.cols), rh = Double(h) / Double(FrameGate.rows)
            for row in 0..<FrameGate.rows {
                let cy0 = Double(Int(Double(row) * rh)), cy1 = Double(Int(Double(row + 1) * rh))
                guard r.maxY >= cy0, r.minY <= cy1 else { continue }
                for col in 0..<FrameGate.cols {
                    let cx0 = Double(Int(Double(col) * cw)), cx1 = Double(Int(Double(col + 1) * cw))
                    if r.maxX >= cx0, r.minX <= cx1 { grid[row * FrameGate.cols + col] = value }
                }
            }
        }

        // The drawing fades in, changes opacity, then disappears: never a change.
        var drawn = app
        cells(&drawn, in: drawing, 230)
        #expect(gate.feedChange(drawn, width: w, height: h, ignoring: [drawing]) == nil)
        for v: UInt8 in [180, 120, 80] {
            cells(&drawn, in: drawing, v)
            #expect(gate.feedChange(drawn, width: w, height: h, ignoring: [drawing]) == nil)
        }
        #expect(gate.feedChange(app, width: w, height: h) == nil)

        // A real app change under the drawing is held while covered...
        var appChanged = app
        cells(&appChanged, in: drawing, 30)
        #expect(gate.feedChange(appChanged, width: w, height: h, ignoring: [drawing]) == nil)
        // ...and reported (with its mask) once the drawing is gone.
        let uncovered = gate.feedChange(appChanged, width: w, height: h)
        #expect(uncovered != nil)
        #expect(uncovered?.mask.hits(x: 990, y: 175, radius: 48) == true)
        #expect(uncovered?.mask.isEmpty == false)
        #expect(gate.feedChange(appChanged, width: w, height: h) == nil)
    }

    /// Moving a drawing is ignored at both its old and its new place, while a
    /// change elsewhere in the app is still reported at once.
    @Test func feedChangeIgnoresMovingDrawingsWithoutHidingOtherChanges() {
        let w = 1280, h = 832
        let a = CGRect(x: 100, y: 100, width: 40, height: 40)
        let b = CGRect(x: 700, y: 400, width: 40, height: 40)
        var gate = FrameGate(threshold: 6)
        let app = [UInt8](repeating: 80, count: FrameGate.cols * FrameGate.rows)
        _ = gate.feedChange(app, width: w, height: h)

        func painted(_ r: CGRect) -> [UInt8] {
            var g = app
            let cw = Double(w) / Double(FrameGate.cols), rh = Double(h) / Double(FrameGate.rows)
            for row in 0..<FrameGate.rows {
                let cy0 = Double(Int(Double(row) * rh)), cy1 = Double(Int(Double(row + 1) * rh))
                guard r.maxY >= cy0, r.minY <= cy1 else { continue }
                for col in 0..<FrameGate.cols {
                    let cx0 = Double(Int(Double(col) * cw)), cx1 = Double(Int(Double(col + 1) * cw))
                    if r.maxX >= cx0, r.minX <= cx1 { g[row * FrameGate.cols + col] = 230 }
                }
            }
            return g
        }
        #expect(gate.feedChange(painted(a), width: w, height: h, ignoring: [a]) == nil)
        #expect(gate.feedChange(painted(b), width: w, height: h, ignoring: [b]) == nil)
        var other = painted(b)
        let cell = 120 * FrameGate.cols + 240  // near (1200, 620), away from both drawings
        other[cell] = 20
        let change = gate.feedChange(other, width: w, height: h, ignoring: [b])
        #expect(change?.mask.changed(col: 240, row: 120) == true)
        #expect(change?.mask.hits(x: 600, y: 200, radius: 48) == false)
    }

    /// Ignored cell mapping follows the grid's pixel rectangles (same rule as
    /// ChangedMask.hits): a small rect marks its own cell, off-frame rects none.
    @Test func ignoredCellsMapFramePixelsToGridCells() {
        let bits = FrameGate.ignoredCells([CGRect(x: 51, y: 53, width: 2, height: 2)], width: 1280, height: 832)
        func bit(_ col: Int, _ row: Int) -> Bool {
            let i = row * FrameGate.cols + col
            return bits[i >> 6] & (1 << UInt64(i & 63)) != 0
        }
        #expect(bit(10, 10))  // cell (10, 10): x 50..55, y 52..57
        #expect(!bit(20, 20))
        #expect(!bit(11, 10))
        let off = FrameGate.ignoredCells([CGRect(x: -100, y: -100, width: 50, height: 50),
                                          CGRect(x: 2000, y: 100, width: 50, height: 50)], width: 1280, height: 832)
        #expect(off.allSatisfy { $0 == 0 })
        let clipped = FrameGate.ignoredCells([CGRect(x: -5, y: -5, width: 10, height: 10)], width: 1280, height: 832)
        #expect(clipped[0] & 1 != 0)  // cell (0, 0)
    }

    /// Capture maps the published footprints through the frame's Mapping,
    /// and ignores none when the model cannot see the drawings or when
    /// Private mode's app filter leaves the drawing layer out.
    @Test func captureMapsDrawingFootprintsOnlyWhenFramesShowThem() {
        let area = DisplayGeometry(id: 1, x: 100, y: 50, widthPt: 500, heightPt: 250, scale: 2)
        var opts = CaptureOptions()
        let screen = ScreenCapturer(options: opts, clock: SessionClock()) { _ in }
        OwnWindows.setDrawFootprints([CGRect(x: 200, y: 100, width: 50, height: 25)])
        OwnWindows.setDrawWindows([42], visible: true)
        defer {
            OwnWindows.setDrawFootprints([])
            OwnWindows.setDrawWindows([], visible: true)
        }
        let rects = screen.footprintRects(width: 1000, height: 500, area: area)
        #expect(rects.count == 1)
        #expect(abs(rects[0].minX - 200) < 0.001 && abs(rects[0].minY - 100) < 0.001)
        #expect(abs(rects[0].width - 100) < 0.001 && abs(rects[0].height - 50) < 0.001)

        OwnWindows.setDrawWindows([42], visible: false)
        #expect(screen.footprintRects(width: 1000, height: 500, area: area).isEmpty)
        OwnWindows.setDrawWindows([42], visible: true)

        opts.mode = .app
        opts.targetApp = "FixtureApp"
        let privateMode = ScreenCapturer(options: opts, clock: SessionClock()) { _ in }
        #expect(privateMode.footprintRects(width: 1000, height: 500, area: area).isEmpty)
    }
}
