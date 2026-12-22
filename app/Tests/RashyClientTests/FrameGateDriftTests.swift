import Testing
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
}
