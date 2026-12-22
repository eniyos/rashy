import CoreGraphics
import CoreVideo
import Foundation
import ScreenCaptureKit
import Testing
@testable import RashyClient
@testable import RashyCore

/// Capture → coordinate metadata: frames carry their real source rect and
/// scale, changed resolutions reconfigure the stream, and stale frames are
/// dropped until the new geometry is live. Synthetic buffers only.
@Suite struct FrameGeometryTests {
    let old = DisplayGeometry(id: 1, x: -240, y: 40, widthPt: 80, heightPt: 60, scale: 2)

    func pixels(_ w: Int, _ h: Int) throws -> CVPixelBuffer {
        var buffer: CVPixelBuffer?
        CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA, nil, &buffer)
        let pb = try #require(buffer)
        CVPixelBufferLockBaseAddress(pb, [])
        memset(CVPixelBufferGetBaseAddress(pb), 255, CVPixelBufferGetBytesPerRow(pb) * h)
        CVPixelBufferUnlockBaseAddress(pb, [])
        return pb
    }

    @Test func capturedFrameMetaAlwaysCarriesSourceRectAndScale() throws {
        let full = CapturedFrame(jpeg: Data(), seq: 1, ts: 1, width: 160, height: 120, display: old)
        #expect(full.meta.region == [-240, 40, 80, 60])
        #expect(full.meta.scale == 2 && full.meta.display == 1 && full.meta.width == 160 && full.meta.height == 120)
        let g = full.mapping.toGlobal(80, 60)
        #expect(abs(g.x - (-240 + 80.5 * 0.5)) <= 0.11 && abs(g.y - (40 + 60.5 * 0.5)) <= 0.11)
        #expect(full.mapping.toShot(g.x, g.y)?.x == 80 && full.mapping.toShot(g.x, g.y)?.y == 60)

        let cropSource = DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2)
        let crop = CapturedFrame(jpeg: Data(), seq: 2, ts: 1, width: 872, height: 576, display: cropSource,
                                 changedRect: [], cropped: true, windows: 1)
        #expect(crop.meta.region == [1044, 662, 436, 288])
        #expect(crop.meta.windows == 1 && crop.meta.scale == 2)
        let c = crop.mapping.toGlobal(436, 288)
        #expect(abs(c.x - (1044 + 436.5 * 0.5)) <= 0.11)
        #expect(abs(c.y - (662 + 288.5 * 0.5)) <= 0.11)
        #expect(crop.mapping.toShot(c.x, c.y)?.x == 436 && crop.mapping.toShot(c.x, c.y)?.y == 288)
        // The wire metadata JSON carries both region and scale.
        let obj = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(crop.meta)) as? [String: Any])
        let region = try #require(obj["region"] as? [Double])
        #expect(region == [1044, 662, 436, 288])
        #expect((obj["scale"] as? Double) == 2)
    }

    @Test func aChangedDisplayResolutionReconfiguresAndDropsOldFrames() throws {
        let opts = CaptureOptions()
        let c = ScreenCapturer(options: opts, clock: SessionClock()) { _ in }
        c.fullDisplay = old
        c.display = old
        let next = DisplayGeometry(id: 1, x: -240, y: 40, widthPt: 100, heightPt: 75, scale: 2)
        c.displayGeometry = { _ in next }
        var configs: [SCStreamConfiguration] = []
        var done: ((Error?) -> Void)?
        c.pushConfiguration = { cfg, finish in
            configs.append(cfg)
            done = finish
        }
        c.refreshDisplayGeometryIfDue()
        #expect(c.regionPending)
        #expect(configs.count == 1 && configs[0].width == 200 && configs[0].height == 150)
        // While switching, frames are dropped.
        #expect(c.geometry(of: try pixels(160, 120), displayTime: nil) == nil)
        #expect(c.geometry(of: try pixels(200, 150), displayTime: nil) == nil)
        let finish = try #require(done)
        finish(nil)
        c.queue.sync {}
        #expect(c.fullDisplay == next && c.display == next && !c.regionPending)
        #expect(c.geometry(of: try pixels(200, 150), displayTime: nil) == next)
        #expect(c.geometry(of: try pixels(160, 120), displayTime: nil) == nil)
        #expect(c.gate.last == nil)
        // The same geometry again does not reconfigure.
        c.refreshDisplayGeometryIfDue()
        #expect(configs.count == 1)
    }

    @Test func aChangedDisplayKeepsThePrivateModeCropRelativeToTheNewBounds() throws {
        var opts = CaptureOptions()
        opts.targetApp = "FixtureApp"
        opts.cropToTarget = true
        let c = ScreenCapturer(options: opts, clock: SessionClock()) { _ in }
        c.fullDisplay = old
        c.display = DisplayGeometry(id: 1, x: -230, y: 50, widthPt: 40, heightPt: 30, scale: 2)
        c.targetPID = getpid()
        let next = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 75, scale: 2)
        let cropNew = DisplayGeometry(id: 1, x: 10, y: 5, widthPt: 60, heightPt: 40, scale: 2)
        c.displayGeometry = { _ in next }
        c.appRegionProvider = { _, full in
            #expect(full == next)
            return cropNew
        }
        var config: SCStreamConfiguration?
        var done: ((Error?) -> Void)?
        c.pushConfiguration = { cfg, finish in
            config = cfg
            done = finish
        }
        c.refreshDisplayGeometryIfDue()
        let cfg = try #require(config)
        #expect(cfg.width == 120 && cfg.height == 80)  // 60x40 pt @2x
        #expect(cfg.sourceRect == CGRect(x: 10, y: 5, width: 60, height: 40))
        let finish = try #require(done)
        finish(nil)
        c.queue.sync {}
        #expect(c.fullDisplay == next && c.display == cropNew && !c.regionPending)
        #expect(c.geometry(of: try pixels(120, 80), displayTime: nil) == cropNew)
    }

    @Test func aFailedDisplayReconfigurationKeepsTheOldGeometryAndReports() throws {
        let c = ScreenCapturer(options: CaptureOptions(), clock: SessionClock()) { _ in }
        c.fullDisplay = old
        c.display = old
        let next = DisplayGeometry(id: 1, x: -240, y: 40, widthPt: 100, heightPt: 75, scale: 2)
        c.displayGeometry = { _ in next }
        var errors: [String] = []
        c.onError = { errors.append($0) }
        var done: ((Error?) -> Void)?
        c.pushConfiguration = { _, finish in done = finish }
        c.refreshDisplayGeometryIfDue()
        let finish = try #require(done)
        finish(NSError(domain: "test", code: 1))
        c.queue.sync {}
        #expect(c.fullDisplay == old && c.display == old && !c.regionPending)
        #expect(errors.count == 1 && errors[0].contains("display change"))
    }

    @Test func mappingFromActualFrameSizeMatchesThePlannedMapping() {
        let d = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2)
        let actual = Displays.mapping(for: d, frameWidth: 1280, frameHeight: 831)
        let planned = Displays.mapping(for: d)
        let a = actual.toGlobal(640, 415), p = planned.toGlobal(640, 415)
        #expect(a.x == p.x && a.y == p.y)
        #expect(actual.sourceRect == CGRect(x: 0, y: 0, width: 1512, height: 982))
        #expect(actual.pixelScale == 2)
    }
}
