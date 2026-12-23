import CoreGraphics
import Foundation
import RashyCore

/// One changed frame: the coarse bounding rect `[x, y, w, h]` plus the exact
/// grid cells that changed, so callers can check a specific target.
public struct FrameChange: Equatable, Sendable {
    public var rect: [Int]
    public var mask: ChangedMask

    public init(rect: [Int], mask: ChangedMask) {
        self.rect = rect
        self.mask = mask
    }
}

/// Cheap change detection for screen frames: a dense 256 x 160 luma sample
/// grid per frame (one point every ~5 px of a 1280 px frame); a frame counts
/// as changed when any point moves by more than `threshold`. Returns the
/// changed region in frame pixels. Pure, unit tested.
///
/// The grid used to be 32 x 20 with four points per cell, which missed small
/// changes such as a few typed characters or a label update. ScreenCaptureKit
/// then stops delivering frames for the idle screen, so the brain planned and
/// verified on a frame from before the action until something else moved.
public struct FrameGate {
    public static let cols = 256, rows = 160
    public var threshold: Int
    public private(set) var last: [UInt8]?
    /// Pixel dimensions of the frame the baseline grid came from. A frame of
    /// a different size (display resolution change or a new Private-mode
    /// crop) is always reported whole and becomes the new baseline.
    public private(set) var lastWidth = 0
    public private(set) var lastHeight = 0

    public init(threshold: Int = 6) { self.threshold = threshold }

    /// Sample a luma grid from 32-bit BGRA (or RGBA) pixels.
    public static func grid(bytes: UnsafeRawPointer, width: Int, height: Int, bytesPerRow: Int) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: cols * rows)
        let p = bytes.assumingMemoryBound(to: UInt8.self)
        // Sample at cell centers so a cell's point is not always its first pixel.
        let xs = (0..<cols).map { min(width - 1, ($0 * width + width / 2) / cols) * 4 }
        for r in 0..<rows {
            let row = p + min(height - 1, (r * height + height / 2) / rows) * bytesPerRow
            for c in 0..<cols {
                let o = xs[c]
                out[r * cols + c] = UInt8((Int(row[o]) * 29 + Int(row[o + 1]) * 150 + Int(row[o + 2]) * 77) >> 8)
            }
        }
        return out
    }

    /// Feed a grid; returns nil when unchanged, else the changed rect
    /// `[x, y, w, h]` in a `width` x `height` frame. The first grid and any
    /// frame whose pixel dimensions changed report the whole frame.
    public mutating func feed(_ grid: [UInt8], width: Int, height: Int) -> [Int]? {
        feedChange(grid, width: width, height: height)?.rect
    }

    /// Feed a grid; returns nil when unchanged, else the changed rect and the
    /// mask of the grid cells that changed. The first grid and any frame
    /// whose pixel dimensions changed report the whole frame.
    ///
    /// Cells inside `ignoring` (frame pixels; Rashy's own drawings) keep the
    /// previous baseline value, so a drawing appearing, fading, moving or
    /// disappearing never reports a change there. A real change under a
    /// drawing is still reported once the drawing is gone and the cells are
    /// compared with the pre-drawing baseline.
    public mutating func feedChange(_ grid: [UInt8], width: Int, height: Int, ignoring: [CGRect] = []) -> FrameChange? {
        let w = max(1, width), h = max(1, height)
        let words = (Self.cols * Self.rows + 63) / 64
        guard let prev = last, prev.count == grid.count, lastWidth == w, lastHeight == h else {
            last = grid
            lastWidth = w
            lastHeight = h
            let full = [UInt64](repeating: ~UInt64(0), count: words)
            return FrameChange(rect: [0, 0, w, h],
                               mask: ChangedMask(cols: Self.cols, rows: Self.rows, width: w, height: h, bits: full))
        }
        var effective = grid
        if !ignoring.isEmpty {
            let ignore = Self.ignoredCells(ignoring, width: w, height: h)
            for i in 0..<effective.count where ignore[i >> 6] & (1 << UInt64(i & 63)) != 0 {
                effective[i] = prev[i]
            }
        }
        var bits = [UInt64](repeating: 0, count: words)
        var minC = Int.max, minR = Int.max, maxC = -1, maxR = -1
        for i in 0..<effective.count where abs(Int(effective[i]) - Int(prev[i])) > threshold {
            let r = i / Self.cols, c = i % Self.cols
            bits[i >> 6] |= 1 << UInt64(i & 63)
            minC = min(minC, c); maxC = max(maxC, c); minR = min(minR, r); maxR = max(maxR, r)
        }
        guard maxC >= 0 else { return nil }
        // Keep the baseline until a change is reported so successive small
        // updates can accumulate instead of disappearing into heartbeats.
        last = effective
        let cw = Double(w) / Double(Self.cols), rh = Double(h) / Double(Self.rows)
        let x = Int(Double(minC) * cw), y = Int(Double(minR) * rh)
        let rect = [x, y, Int(Double(maxC + 1) * cw) - x, Int(Double(maxR + 1) * rh) - y]
        return FrameChange(rect: rect,
                           mask: ChangedMask(cols: Self.cols, rows: Self.rows, width: w, height: h, bits: bits))
    }

    /// Grid cells whose pixel rectangle touches any rect in `rects` (frame
    /// pixels), as a bitset with the row-major layout of `ChangedMask`.
    public static func ignoredCells(_ rects: [CGRect], width: Int, height: Int) -> [UInt64] {
        let w = max(1, width), h = max(1, height)
        let words = (cols * rows + 63) / 64
        var bits = [UInt64](repeating: 0, count: words)
        let cw = Double(w) / Double(cols), rh = Double(h) / Double(rows)
        for raw in rects {
            guard raw.minX.isFinite, raw.minY.isFinite, raw.width.isFinite, raw.height.isFinite else { continue }
            let rx0 = Double(raw.minX), rx1 = Double(raw.maxX)
            let ry0 = Double(raw.minY), ry1 = Double(raw.maxY)
            guard rx1 >= 0, rx0 <= Double(w), ry1 >= 0, ry0 <= Double(h) else { continue }
            let x0 = max(0, min(Double(w), rx0)), x1 = max(0, min(Double(w), rx1))
            let y0 = max(0, min(Double(h), ry0)), y1 = max(0, min(Double(h), ry1))
            guard x1 > x0, y1 > y0 else { continue }
            let c0 = max(0, Int(floor(x0 / cw)) - 1), c1 = min(cols - 1, Int(floor(x1 / cw)) + 1)
            let r0 = max(0, Int(floor(y0 / rh)) - 1), r1 = min(rows - 1, Int(floor(y1 / rh)) + 1)
            guard c0 <= c1, r0 <= r1 else { continue }
            for r in r0...r1 {
                let cy0 = Int(Double(r) * rh), cy1 = Int(Double(r + 1) * rh)
                guard y1 >= Double(cy0), y0 <= Double(cy1) else { continue }
                for c in c0...c1 {
                    let cx0 = Int(Double(c) * cw), cx1 = Int(Double(c + 1) * cw)
                    if x1 >= Double(cx0), x0 <= Double(cx1) {
                        let i = r * cols + c
                        bits[i >> 6] |= 1 << UInt64(i & 63)
                    }
                }
            }
        }
        return bits
    }

    public mutating func reset() {
        last = nil
        lastWidth = 0
        lastHeight = 0
    }
}
