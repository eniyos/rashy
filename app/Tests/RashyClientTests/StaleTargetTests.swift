import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// RASH-53 (Wave 11): a click is dropped as stale only when the region it
/// lands on changed since the frame it was planned on. A video, spinner or
/// ticker changing elsewhere on the screen (even one whose changed-rect
/// bounding box spans the whole screen) no longer makes the target stale.
struct StaleTargetTests {
    static let w = 1280, h = 800
    static let cols = FrameGate.cols, rows = FrameGate.rows
    static let point = (x: 600, y: 80)

    static func grid(_ fill: UInt8 = 40) -> [UInt8] {
        [UInt8](repeating: fill, count: cols * rows)
    }

    /// Paint a frame-pixel rectangle with `value`, touching the grid cells
    /// whose sample points (FrameGate.grid samples cell centers) fall inside.
    static func paint(_ g: inout [UInt8], x: Int, y: Int, w: Int, h: Int, _ value: UInt8) {
        for r in 0..<rows {
            let py = min(Self.h - 1, (r * Self.h + Self.h / 2) / rows)
            guard py >= y && py < y + h else { continue }
            for c in 0..<cols {
                let px = min(Self.w - 1, (c * Self.w + Self.w / 2) / cols)
                if px >= x && px < x + w { g[r * cols + c] = value }
            }
        }
    }

    static func luma(_ g: [UInt8], width: Int = w, height: Int = h) -> FrameLuma {
        FrameLuma(width: width, height: height, cols: cols, rows: rows, values: g)!
    }

    /// A static screen with a search box around `point`.
    static func withSearchBox() -> [UInt8] {
        var g = grid(40)
        paint(&g, x: 560, y: 65, w: 80, h: 30, 200)
        return g
    }

    // MARK: - Unrelated animation

    @Test func videoAndSpinnerElsewhereDoNotMakeTheClickStale() throws {
        var gate = FrameGate()
        let base = Self.withSearchBox()
        #expect(gate.feed(base, width: Self.w, height: Self.h) == [0, 0, Self.w, Self.h])
        let baseLuma = try #require(gate.lastLuma)

        // A video plays in the lower window and a spinner ticks at the left.
        var next = base
        Self.paint(&next, x: 300, y: 400, w: 400, h: 300, 120)
        Self.paint(&next, x: 40, y: 60, w: 40, h: 60, 230)
        let rawChanged = gate.feed(next, width: Self.w, height: Self.h)
        let changed = try #require(rawChanged)
        let nextLuma = try #require(gate.lastLuma)
        // FrameGate reports one bounding box of every changed cell: it spans
        // the click point, which is why the old changed-rect-only check failed.
        #expect(changed[0] <= 40 && changed[1] <= 60)
        #expect(changed[0] + changed[2] >= 700 && changed[1] + changed[3] >= 700)
        // The point is inside that single bounding box.
        #expect(Self.point.x - 48 <= changed[0] + changed[2] && Self.point.x + 48 >= changed[0])
        #expect(Self.point.y - 48 <= changed[1] + changed[3] && Self.point.y + 48 >= changed[1])
        var rectOnly = FrameHistory(staleMs: 1500)
        rectOnly.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h])
        rectOnly.record(seq: 2, ts: 0.7, changedRect: changed)
        #expect(rectOnly.isStale(seq: 1, now: 2.0, point: Self.point))

        // The video keeps moving on the next frames; the target box does not.
        var third = next
        Self.paint(&third, x: 350, y: 450, w: 300, h: 200, 160)
        let rawChanged2 = gate.feed(third, width: Self.w, height: Self.h)
        let changed2 = try #require(rawChanged2)
        let thirdLuma = try #require(gate.lastLuma)

        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h], luma: baseLuma)
        h.record(seq: 2, ts: 0.7, changedRect: changed, luma: nextLuma)
        h.record(seq: 3, ts: 1.4, changedRect: changed2, luma: thirdLuma)
        #expect(!h.isStale(seq: 1, now: 2.6, point: Self.point))
        #expect(!h.isStale(seq: 2, now: 2.6, point: Self.point))
    }

    @Test func aVideoRightBelowAHeaderDoesNotBlockAHeaderClick() {
        // The live YouTube layout: the search box sits in the header and the
        // Shorts video starts 30 px below the click point, outside the 16 px
        // patch but inside the old 48 px changed-rect tolerance.
        var base = Self.withSearchBox()
        Self.paint(&base, x: 560, y: 110, w: 80, h: 30, 120)  // static frame under the header
        var later = base
        Self.paint(&later, x: 100, y: 110, w: 1080, h: 650, 180)  // video changes from the header down
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h], luma: Self.luma(base))
        h.record(seq: 2, ts: 0.5, changedRect: [100, 110, 1080, 650], luma: Self.luma(later))
        #expect(!h.isStale(seq: 1, now: 2.0, point: Self.point))
    }

    // MARK: - Target region changed

    @Test func aMovedCoveredOrReplacedTargetIsStale() {
        let base = Self.withSearchBox()
        let baseLuma = Self.luma(base)

        func stale(_ latest: [UInt8]) -> Bool {
            var h = FrameHistory(staleMs: 1500)
            h.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h], luma: baseLuma)
            h.record(seq: 2, ts: 0.5, changedRect: [0, 0, Self.w, Self.h], luma: Self.luma(latest))
            return h.isStale(seq: 1, now: 2.0, point: Self.point)
        }

        // The button moved down: the old place now shows the background.
        var moved = Self.grid(40)
        Self.paint(&moved, x: 560, y: 110, w: 80, h: 30, 200)
        #expect(stale(moved))

        // A dialog appeared over the target.
        var dialog = base
        Self.paint(&dialog, x: 500, y: 20, w: 300, h: 200, 90)
        #expect(stale(dialog))

        // A new button appeared under the pointer on a blank screen.
        var blank = FrameHistory(staleMs: 1500)
        blank.record(seq: 1, ts: 0, changedRect: [], luma: Self.luma(Self.grid(40)))
        var appeared = Self.grid(40)
        Self.paint(&appeared, x: 585, y: 65, w: 30, h: 30, 200)
        blank.record(seq: 2, ts: 0.5, changedRect: [], luma: Self.luma(appeared))
        #expect(blank.isStale(seq: 1, now: 2.0, point: Self.point))

        // The whole screen changed (another app came forward).
        #expect(stale(Self.grid(220)))
    }

    @Test func aBlinkingCaretOrTinyNoiseDoesNotMakeTheTargetStale() {
        // A caret is about one grid column wide and a few rows tall.
        var withCaret = Self.grid(240)
        Self.paint(&withCaret, x: 590, y: 65, w: 5, h: 15, 20)
        let caretPoint = (x: 595, y: 73)
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0, changedRect: [590, 65, 5, 15], luma: Self.luma(withCaret))
        h.record(seq: 2, ts: 0.5, changedRect: [590, 65, 5, 15], luma: Self.luma(Self.grid(240)))
        #expect(!h.isStale(seq: 1, now: 2.0, point: caretPoint))

        // A single changed cell (noise) is under the change floor too.
        var noise = Self.withSearchBox()
        noise[16 * Self.cols + 120] = 47
        var n = FrameHistory(staleMs: 1500)
        n.record(seq: 1, ts: 0, changedRect: [], luma: Self.luma(Self.withSearchBox()))
        n.record(seq: 2, ts: 0.5, changedRect: [600, 80, 5, 5], luma: Self.luma(noise))
        #expect(!n.isStale(seq: 1, now: 2.0, point: Self.point))

        // A real control appearing at the same place (30 x 30 px) is stale.
        var button = Self.withSearchBox()
        Self.paint(&button, x: 585, y: 70, w: 30, h: 30, 230)
        var b = FrameHistory(staleMs: 1500)
        b.record(seq: 1, ts: 0, changedRect: [], luma: Self.luma(Self.withSearchBox()))
        b.record(seq: 2, ts: 0.5, changedRect: [585, 70, 30, 30], luma: Self.luma(button))
        #expect(b.isStale(seq: 1, now: 2.0, point: Self.point))
    }

    // MARK: - Timing and geometry boundaries

    @Test func timingBoundariesKeepYoungCommandsFresh() {
        let base = Self.luma(Self.withSearchBox())
        var dialog = Self.withSearchBox()
        Self.paint(&dialog, x: 500, y: 20, w: 300, h: 200, 90)
        let changed = Self.luma(dialog)
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 10.0, changedRect: [0, 0, Self.w, Self.h], luma: base)
        h.record(seq: 2, ts: 10.5, changedRect: [500, 20, 300, 200], luma: changed)
        // Exactly staleMs old is not past staleMs; one millisecond more is.
        #expect(!h.isStale(seq: 1, now: 11.5, point: Self.point))
        #expect(h.isStale(seq: 1, now: 11.501, point: Self.point))
        #expect(!h.isStale(seq: 1, now: 11.499, point: Self.point))
        // The newest frame and any frame with no later one are never stale.
        #expect(!h.isStale(seq: 2, now: 999, point: Self.point))
        h.record(seq: 3, ts: 20.0, changedRect: [0, 0, Self.w, Self.h], luma: changed)
        #expect(!h.isStale(seq: 3, now: 999, point: Self.point))
        // Unknown or missing seq: keep the command.
        #expect(!h.isStale(seq: 99, now: 999, point: Self.point))
        #expect(!h.isStale(seq: nil, now: 999, point: Self.point))
        // Without a point, any later frame after staleMs counts as changed.
        #expect(h.isStale(seq: 1, now: 12.0))
        #expect(!h.isStale(seq: 1, now: 11.5))
    }

    @Test func aDifferentFrameSizeOrCropIsStale() {
        let base = Self.luma(Self.withSearchBox())
        let small = Self.luma(Self.grid(40), width: 872, height: 576)
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h], luma: base)
        h.record(seq: 2, ts: 0.5, changedRect: [], luma: small)
        #expect(h.isStale(seq: 1, now: 2.0, point: Self.point))
    }

    // MARK: - Capture wiring

    @Test func frameGateCarriesTheLumaFingerprintAndResetsIt() throws {
        var gate = FrameGate()
        let w = 64, h = 40
        let pixels = [UInt8](repeating: 128, count: w * h * 4)
        func grid() -> [UInt8] {
            pixels.withUnsafeBytes { FrameGate.grid(bytes: $0.baseAddress!, width: w, height: h, bytesPerRow: w * 4) }
        }
        _ = gate.feed(grid(), width: w, height: h)
        let luma = try #require(gate.lastLuma)
        #expect(luma.width == w && luma.height == h && luma.cols == FrameGate.cols && luma.rows == FrameGate.rows)
        #expect(luma.values == grid())
        gate.reset()
        #expect(gate.lastLuma == nil)
    }

    @MainActor
    func click(_ targetChanged: Bool) async throws -> ExecOutcome? {
        var cfg = SessionConfig()
        cfg.mode = .dryRun
        cfg.captureEnabled = false
        cfg.inputTap = false
        let s = ClientSession(config: cfg)
        let display = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: Double(Self.w), heightPt: Double(Self.h), scale: 1)
        let map = Mapping(shotW: Self.w, shotH: Self.h, display: display)
        s.frames[1] = map
        s.latest = map
        s.history.staleMs = 0
        let base = Self.withSearchBox()
        s.history.record(seq: 1, ts: 0, changedRect: [0, 0, Self.w, Self.h], luma: Self.luma(base))
        var later = base
        Self.paint(&later, x: 200, y: 300, w: 800, h: 400, 150)  // a video plays far below
        if targetChanged { Self.paint(&later, x: 560, y: 65, w: 80, h: 30, 90) }  // the target itself changed
        // The old changed-rect bbox spans the click point in both cases.
        s.history.record(seq: 2, ts: 0.01, changedRect: [0, 0, Self.w, Self.h], luma: Self.luma(later))
        try await Task.sleep(nanoseconds: 5_000_000)  // the session clock is past both frame times
        var got: ExecOutcome?
        s.events.commandDone = { _, out in got = out }
        s.queue = [WireCommand(cmdID: "c1", line: "click 600 80", frameSeq: 1, mode: "dry-run")]
        s.pump()
        let deadline = Date().addingTimeInterval(10)
        while got == nil && Date() < deadline { try await Task.sleep(nanoseconds: 5_000_000) }
        return got
    }

    @MainActor @Test func aClickRunsWhenOnlyUnrelatedPartsAnimateAndDropsWhenTheTargetChanged() async throws {
        let ok = try #require(await click(false))
        #expect(ok.ok && ok.error == nil)
        let stale = try #require(await click(true))
        #expect(!stale.ok && stale.error == "stale_target" && stale.via == "none")
        #expect(stale.postedAt == nil)
    }
}
