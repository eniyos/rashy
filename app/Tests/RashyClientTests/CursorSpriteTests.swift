import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import RashyClient

/// The companion's pixel-art cursors: state → face table, bundled frames,
/// hotspot placement, frame timing and crisp offscreen rendering.
@Suite struct CursorSpriteTests {
    // MARK: State → face

    @Test func everyStateMapsToItsFace() {
        let expected: [(BuddyState, CursorFace)] = [
            (.idle, .resting), (.paused, .resting), (.error, .resting),
            (.listening, CursorFace.thinking), (.thinking, CursorFace.thinking), (.done, CursorFace.thinking),
            (.working, .acting), (.waiting, .acting),
        ]
        for (state, face) in expected {
            #expect(CursorSprite.face(for: state) == face, "\(state) should show \(face)")
        }
        #expect(Set(BuddyState.allCases.map { CursorSprite.face(for: $0) }) == Set(CursorFace.allCases))
    }

    @Test func hotspotsAndRatesMatchTheDecodedANI() {
        #expect(CursorSprite.hotspot(for: .resting) == CGPoint(x: 0, y: 0))
        #expect(CursorSprite.hotspot(for: .acting) == CGPoint(x: 8, y: 24))
        #expect(CursorSprite.hotspot(for: CursorFace.thinking) == CGPoint(x: 15, y: 25))
        #expect(CursorSprite.spec(for: .resting).jiffies == [50, 50])
        #expect(CursorSprite.spec(for: .acting).jiffies == [20, 20])
        #expect(CursorSprite.spec(for: CursorFace.thinking).jiffies == [20, 20])
        #expect(abs(CursorSprite.frameDuration(for: .resting) - 50.0 / 60.0) < 1e-9)
        #expect(abs(CursorSprite.frameDuration(for: .acting) - 20.0 / 60.0) < 1e-9)
        #expect(abs(CursorSprite.frameDuration(for: CursorFace.thinking) - 20.0 / 60.0) < 1e-9)
        for face in CursorFace.allCases {
            let spec = CursorSprite.spec(for: face)
            #expect(spec.jiffies.count == CursorSprite.frameCount)
            #expect(abs(spec.frameDuration - Double(spec.jiffies[0]) / 60) < 1e-9)
        }
    }

    /// The bundled manifest is the decode script's record of the .ani files;
    /// the Swift table must not drift from it.
    @Test func bundledManifestMatchesTheSwiftTable() throws {
        let manifestURL = try #require(CursorAssets.url(face: .resting, frame: 0)?.deletingLastPathComponent()
            .appendingPathComponent("manifest.json"))
        struct Manifest: Decodable {
            struct Cursor: Decodable {
                let width: Int
                let height: Int
                let hotspot: [Int]
                let rateJiffies: [Int]
                let frames: [String]
                let sha256: String
            }
            let cursors: [String: Cursor]
        }
        let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: manifestURL))
        #expect(manifest.cursors.count == CursorFace.allCases.count)
        for face in CursorFace.allCases {
            let spec = CursorSprite.spec(for: face)
            let entry = try #require(manifest.cursors[face.rawValue], "manifest missing ani\(face.rawValue)")
            #expect(entry.width == 32 && entry.height == 32)
            #expect(entry.hotspot == [Int(spec.hotspot.x), Int(spec.hotspot.y)])
            #expect(entry.rateJiffies == spec.jiffies)
            #expect(entry.frames == (0..<CursorSprite.frameCount).map { CursorSprite.resourceName(face: face, frame: $0) + ".png" })
            #expect(entry.sha256.count == 64)
        }
    }

    // MARK: Timing and Reduce Motion

    @Test func framesAdvanceAtTheANIRateAndWrap() {
        let resting = 50.0 / 60.0
        let acting = 20.0 / 60.0
        // Resting (ani1162): 833 ms per frame — the rate chunk, not a 33 ms flicker.
        #expect(CursorSprite.frameIndex(for: .idle, at: 0) == 0)
        #expect(CursorSprite.frameIndex(for: .idle, at: resting - 0.001) == 0)
        #expect(CursorSprite.frameIndex(for: .idle, at: resting) == 1)
        #expect(CursorSprite.frameIndex(for: .idle, at: 2 * resting - 0.001) == 1)
        #expect(CursorSprite.frameIndex(for: .idle, at: 2 * resting) == 0)
        // Acting (ani1156) and thinking (ani1155): 333 ms per frame.
        #expect(CursorSprite.frameIndex(for: .working, at: acting - 0.001) == 0)
        #expect(CursorSprite.frameIndex(for: .working, at: acting) == 1)
        #expect(CursorSprite.frameIndex(for: .working, at: 2 * acting) == 0)
        #expect(CursorSprite.frameIndex(for: BuddyState.thinking, at: 1.0) == 1)
        #expect(CursorSprite.frameIndex(for: .done, at: 1.0) == 1)
        // Negative times (clock before start) hold the first frame.
        #expect(CursorSprite.frameIndex(for: .idle, at: -5) == 0)
        #expect(CursorSprite.frameIndex(for: .working, at: -5) == 0)
    }

    @Test func reduceMotionAndPausedHoldTheFirstFrame() {
        for state in BuddyState.allCases {
            #expect(CursorSprite.frameIndex(for: state, at: 10, reduceMotion: true) == 0)
            #expect(!CursorSprite.animates(state, reduceMotion: true))
        }
        // Paused is still: frame 0 even without Reduce Motion.
        #expect(CursorSprite.frameIndex(for: .paused, at: 10, reduceMotion: false) == 0)
        #expect(!CursorSprite.animates(.paused, reduceMotion: false))
        // Every other state cycles.
        for state in BuddyState.allCases where state != .paused {
            #expect(CursorSprite.animates(state, reduceMotion: false))
            let d = CursorSprite.frameDuration(for: CursorSprite.face(for: state))
            #expect(CursorSprite.frameIndex(for: state, at: d, reduceMotion: false) == 1)
        }
    }

    // MARK: Hotspot placement

    @Test func hotspotSitsOnTheLogicalTipForEveryState() {
        let tip = CGPoint(x: 412.5, y: 233.25)
        for state in BuddyState.allCases {
            let hot = CursorSprite.hotspot(for: state)
            let topLeft = CursorSprite.topLeft(for: state, hotspotAt: tip)
            #expect(abs(topLeft.x + hot.x - tip.x) < 1e-9)
            #expect(abs(topLeft.y + hot.y - tip.y) < 1e-9)
            let center = CursorSprite.center(for: state, hotspotAt: tip)
            #expect(abs(center.x - (topLeft.x + CursorSprite.canvas.width / 2)) < 1e-9)
            #expect(abs(center.y - (topLeft.y + CursorSprite.canvas.height / 2)) < 1e-9)
            #expect(abs((center.x - CursorSprite.canvas.width / 2 + hot.x) - tip.x) < 1e-9)
            #expect(abs((center.y - CursorSprite.canvas.height / 2 + hot.y) - tip.y) < 1e-9)
        }
        // Resting: the box's top-left corner is the arrow tip at the logical tip.
        #expect(CursorSprite.topLeft(for: .idle, hotspotAt: tip) == tip)
        // Working, waiting and error shake use the same hotspot as their faces.
        #expect(CursorSprite.hotspot(for: .working) == CGPoint(x: 8, y: 24))
        #expect(CursorSprite.hotspot(for: .waiting) == CGPoint(x: 8, y: 24))
        #expect(CursorSprite.hotspot(for: CursorFace.thinking) == CGPoint(x: 15, y: 25))
    }

    // MARK: Bundled pixels

    @Test func bundledFramesAreExact32SquarePixelsWithBinaryAlpha() throws {
        // The opaque hotspot pixel of each face, decoded from the CUR frames.
        let hotspotPixel: [CursorFace: [UInt8]] = [
            .resting: [0, 0, 0, 255],
            .acting: [255, 115, 72, 255],
            .thinking: [255, 212, 142, 255],
        ]
        for face in CursorFace.allCases {
            var frames: [[UInt8]] = []
            for frame in 0..<CursorSprite.frameCount {
                let image = try #require(CursorAssets.cgImage(face: face, frame: frame),
                                         "missing cursor-\(face.rawValue)-\(frame).png")
                #expect(image.width == 32 && image.height == 32)
                #expect(CursorSprite.resourceName(face: face, frame: frame) == "cursor-\(face.rawValue)-\(frame)")
                let pixels = try rgba(image)
                #expect(pixels.count == 32 * 32 * 4)
                // Exact 1-bit alpha: every pixel is fully clear or fully opaque, no matte halo.
                for i in stride(from: 3, to: pixels.count, by: 4) {
                    #expect(pixels[i] == 0 || pixels[i] == 255)
                }
                // The ANI hotspot lands on an opaque pixel of the right colour.
                let h = CursorSprite.hotspot(for: face)
                let at = (Int(h.y) * 32 + Int(h.x)) * 4
                #expect(Array(pixels[at..<at + 4]) == hotspotPixel[face], "hotspot pixel of \(face)")
                #expect(pixels[(31 * 32 + 31) * 4 + 3] == 0, "bottom-right corner stays transparent")
                frames.append(pixels)
            }
            #expect(frames[0] != frames[1], "\(face) should have two different frames")
        }
    }

    @MainActor @Test func spriteDrawsNearestNeighbourCrispAtTwoX() throws {
        _ = NSApplication.shared
        let view = CursorSpriteView(state: .working, time: 0, reduceMotion: true)
            .frame(width: 32, height: 32)
        let rendered = try #require(DrawShots.render(view, size: CGSize(width: 32, height: 32), scale: 2))
        #expect(rendered.width == 64 && rendered.height == 64)
        let out = try rgba(rendered)
        let source = try rgba(try #require(CursorAssets.cgImage(face: .acting, frame: 0)))
        var checked = 0
        for y in 0..<32 {
            for x in 0..<32 {
                let o = (y * 32 + x) * 4
                guard source[o + 3] == 255 else { continue }
                var block: [UInt8] = []
                for dy in 0..<2 {
                    for dx in 0..<2 {
                        let p = ((y * 2 + dy) * 64 + (x * 2 + dx)) * 4
                        block += [out[p], out[p + 1], out[p + 2], out[p + 3]]
                    }
                }
                // Every 2×2 block is one solid source colour: no blending, no halo.
                #expect(block[0] == block[4] && block[0] == block[8] && block[0] == block[12])
                #expect(block[1] == block[5] && block[1] == block[9] && block[1] == block[13])
                #expect(block[2] == block[6] && block[2] == block[10] && block[2] == block[14])
                #expect(block[3] == 255 && block[7] == 255 && block[11] == 255 && block[15] == 255)
                // Colours match the source pixel (allow ±1 for colour-space rounding).
                for c in 0..<3 {
                    #expect(abs(Int(block[c]) - Int(source[o + c])) <= 1)
                }
                checked += 1
            }
        }
        #expect(checked > 500)
        // Transparent source pixels stay transparent around the sprite.
        let corner = (0 * 64 + 63) * 4
        #expect(out[corner + 3] == 0)
    }

    /// Top-down RGBA8 bytes of an image (alpha last, straight/premultiplied
    /// equivalent for our binary alpha).
    private func rgba(_ image: CGImage) throws -> [UInt8] {
        let w = image.width, h = image.height
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        let space = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        let ok: Bool = bytes.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                      space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        try #require(ok)
        return bytes
    }
}
