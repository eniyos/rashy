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
}
