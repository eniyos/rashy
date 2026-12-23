import CoreGraphics
import Foundation

/// A display in Quartz global points: origin at the main display's top-left,
/// Y down, secondary displays offset by their bounds origin (can be negative).
public struct DisplayGeometry: Equatable, Sendable, Codable {
    public var id: UInt32
    public var x: Double
    public var y: Double
    public var widthPt: Double
    public var heightPt: Double
    public var scale: Double

    public init(id: UInt32, x: Double, y: Double, widthPt: Double, heightPt: Double, scale: Double) {
        self.id = id
        self.x = x
        self.y = y
        self.widthPt = widthPt
        self.heightPt = heightPt
        self.scale = scale
    }

    public func contains(_ gx: Double, _ gy: Double) -> Bool {
        gx >= x && gx < x + widthPt && gy >= y && gy < y + heightPt
    }

    /// Convert a Quartz global point (top-left origin) to AppKit screen
    /// coordinates (bottom-left origin of the main display).
    public static func quartzToAppKit(_ gx: Double, _ gy: Double, mainHeight: Double) -> (Double, Double) {
        (gx, mainHeight - gy)
    }
}

/// Screenshot pixels <-> Quartz global points. Pure math; mirrors `act/mapping.py`.
/// Retina is handled by mapping to points, never backing pixels.
///
/// `display` is the Quartz rect the frame's pixels cover (the whole display,
/// or a Private-mode crop around the target app's windows) with the display's
/// backing scale. `shotW`/`shotH` are the actual captured pixel dimensions
/// (long edge capped at `maxEdge` and rounded by the capture system). Every
/// conversion is derived from those two facts, never from assumed display
/// bounds: moved or resized windows, 1x/2x displays, downscaled frames and a
/// changed display resolution all map exactly.
public struct Mapping: Equatable, Sendable {
    public var shotW: Int
    public var shotH: Int
    public var display: DisplayGeometry

    public init(shotW: Int, shotH: Int, display: DisplayGeometry) {
        self.shotW = max(1, shotW)
        self.shotH = max(1, shotH)
        self.display = display
    }

    /// Mapping from the actual captured frame dimensions and the Quartz
    /// source rect the pixels cover. `pixelScale` overrides the source's
    /// backing scale when the capture reports its own.
    public init(frameWidth: Int, frameHeight: Int, source: DisplayGeometry, pixelScale: Double? = nil) {
        var area = source
        if let s = pixelScale, s.isFinite, s > 0 { area.scale = s }
        self.init(shotW: frameWidth, shotH: frameHeight, display: area)
    }

    /// Backing pixels per point on the display (1x or 2x).
    public var pixelScale: Double { display.scale.isFinite && display.scale > 0 ? display.scale : 1 }

    /// Frame pixels per point, per axis (`pixelScale * downscale`).
    public var frameScale: (x: Double, y: Double) {
        (Double(shotW) / max(display.widthPt, 0.0001), Double(shotH) / max(display.heightPt, 0.0001))
    }

    /// Frame pixels per backing pixel, per axis. A frame at the display's
    /// native resolution is 1; a frame capped to `maxEdge` is below 1.
    public var downscale: (x: Double, y: Double) {
        let ps = pixelScale, f = frameScale
        return (f.x / ps, f.y / ps)
    }

    /// Quartz global rect the frame's pixels cover.
    public var sourceRect: CGRect {
        CGRect(x: display.x, y: display.y, width: display.widthPt, height: display.heightPt)
    }

    /// Size of a frame whose long edge is capped at `maxEdge` pixels.
    public static func frameSize(widthPt: Double, heightPt: Double, scale: Double, maxEdge: Int = 1280) -> (Int, Int) {
        let pw = widthPt * scale, ph = heightPt * scale
        let long = max(pw, ph)
        let k = long > Double(maxEdge) ? Double(maxEdge) / long : 1.0
        return (max(1, Int((pw * k).rounded())), max(1, Int((ph * k).rounded())))
    }

    public func toGlobal(_ x: Double, _ y: Double) -> (x: Double, y: Double) {
        let cx = min(max(x, 0), Double(shotW - 1))
        let cy = min(max(y, 0), Double(shotH - 1))
        let gx = display.x + (cx + 0.5) * display.widthPt / Double(shotW)
        let gy = display.y + (cy + 0.5) * display.heightPt / Double(shotH)
        return ((gx * 10).rounded() / 10, (gy * 10).rounded() / 10)
    }

    /// Screenshot grid coordinate (a pixel edge, not a centre) in Quartz
    /// global points: 0 is the source rect's left/top edge, `shotW`/`shotH`
    /// its right/bottom edge. Used for window frames, where `window move X Y`
    /// puts the window's top-left on the corner of screenshot pixel X Y.
    public func toGlobalCorner(_ x: Double, _ y: Double) -> (x: Double, y: Double) {
        let cx = min(max(x, 0), Double(shotW))
        let cy = min(max(y, 0), Double(shotH))
        let gx = display.x + cx * display.widthPt / Double(shotW)
        let gy = display.y + cy * display.heightPt / Double(shotH)
        return ((gx * 10).rounded() / 10, (gy * 10).rounded() / 10)
    }

    /// Global point -> screenshot pixel, or nil if not on this frame.
    public func toShot(_ gx: Double, _ gy: Double) -> (x: Int, y: Int)? {
        let lx = gx - display.x, ly = gy - display.y
        guard lx.isFinite, ly.isFinite, lx >= 0, lx < display.widthPt, ly >= 0, ly < display.heightPt else { return nil }
        return (Int(lx * Double(shotW) / display.widthPt), Int(ly * Double(shotH) / display.heightPt))
    }

    public func scaleDelta(_ dx: Double, _ dy: Double) -> (Double, Double) {
        (dx * display.widthPt / Double(shotW), dy * display.heightPt / Double(shotH))
    }

    /// The frame-pixel rect covering the Quartz global rect `r`, clipped to
    /// this frame; nil when `r` has no area inside the frame.
    public func shotRect(_ r: CGRect) -> CGRect? {
        let d = display
        guard d.widthPt > 0, d.heightPt > 0,
              r.minX.isFinite, r.minY.isFinite, r.width.isFinite, r.height.isFinite else { return nil }
        let x0 = Double(r.minX), x1 = Double(r.maxX), y0 = Double(r.minY), y1 = Double(r.maxY)
        guard x1 >= d.x, x0 <= d.x + d.widthPt, y1 >= d.y, y0 <= d.y + d.heightPt else { return nil }
        let sx = Double(shotW) / d.widthPt, sy = Double(shotH) / d.heightPt
        let px0 = max(0, min(Double(shotW), (x0 - d.x) * sx))
        let px1 = max(0, min(Double(shotW), (x1 - d.x) * sx))
        let py0 = max(0, min(Double(shotH), (y0 - d.y) * sy))
        let py1 = max(0, min(Double(shotH), (y1 - d.y) * sy))
        guard px1 > px0, py1 > py0 else { return nil }
        return CGRect(x: px0, y: py0, width: px1 - px0, height: py1 - py0)
    }
}
