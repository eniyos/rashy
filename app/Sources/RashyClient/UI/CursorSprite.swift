import AppKit
import CoreGraphics
import ImageIO
import SwiftUI

/// Pixel-art cursor faces from the user's Windows .ani cursors
/// (app/Assets/Cursors, decoded by app/scripts/decode_cursors.py).
public enum CursorFace: String, CaseIterable, Sendable, Hashable {
    /// ani1162: face with a light-blue pointer arrow; hotspot (0, 0) at the arrow tip.
    case resting = "1162"
    /// ani1156: hat character holding a pointer; hotspot (8, 24) at the hand.
    case acting = "1156"
    /// ani1155: full-body character with arms up; hotspot (15, 25) at the feet.
    case thinking = "1155"
}

/// One place for the companion's state → face table, placeholders, hotspots,
/// frame timing and placement math.
public enum CursorSprite {
    public static let canvas = CGSize(width: 32, height: 32)
    public static let frameCount = 2

    public struct Spec: Equatable, Sendable {
        public let face: CursorFace
        /// The ANI hotspot in sprite pixels: this point sits on the logical tip.
        public let hotspot: CGPoint
        /// Per-step durations from the ANI `rate` chunk, in 1/60 s jiffies.
        public let jiffies: [Int]
        /// Playback seconds per frame (the ANI rate; see app/Assets/Cursors/README.md).
        public let frameDuration: Double
    }

    /// What the companion shows in each state. Edit this table to change a face.
    ///
    /// - resting (ani1162, pointer arrow + face): idle, paused, error. Parked at
    ///   the pointer; paused holds frame 0 still, error shakes it.
    /// - thinking (ani1155, arms-up full body): listening, thinking, done.
    /// - acting (ani1156, pointing hand holding a pointer): working, waiting.
    ///   The companion is flying to a target, clicking there, or waiting on a
    ///   confirmation at it — the hand hotspot lands on the target.
    public static func face(for state: BuddyState) -> CursorFace {
        switch state {
        case .idle, .paused, .error: return .resting
        case .listening, .thinking, .done: return .thinking
        case .working, .waiting: return .acting
        }
    }

    public static func spec(for face: CursorFace) -> Spec {
        switch face {
        case .resting:
            return Spec(face: .resting, hotspot: CGPoint(x: 0, y: 0), jiffies: [50, 50], frameDuration: 50.0 / 60.0)
        case .acting:
            return Spec(face: .acting, hotspot: CGPoint(x: 8, y: 24), jiffies: [20, 20], frameDuration: 20.0 / 60.0)
        case .thinking:
            return Spec(face: .thinking, hotspot: CGPoint(x: 15, y: 25), jiffies: [20, 20], frameDuration: 20.0 / 60.0)
        }
    }

    public static func spec(for state: BuddyState) -> Spec { spec(for: face(for: state)) }
    public static func hotspot(for state: BuddyState) -> CGPoint { spec(for: state).hotspot }
    public static func hotspot(for face: CursorFace) -> CGPoint { spec(for: face).hotspot }
    public static func frameDuration(for face: CursorFace) -> Double { spec(for: face).frameDuration }

    /// Whether a state cycles its two frames. Reduce Motion and Paused hold frame 0.
    public static func animates(_ state: BuddyState, reduceMotion: Bool) -> Bool {
        !reduceMotion && state != .paused
    }

    /// Frame (0 or 1) shown at `time` seconds on the model clock.
    public static func frameIndex(for state: BuddyState, at time: Double, reduceMotion: Bool = false) -> Int {
        guard animates(state, reduceMotion: reduceMotion) else { return 0 }
        return frameIndex(for: face(for: state), at: time, reduceMotion: reduceMotion)
    }

    public static func frameIndex(for face: CursorFace, at time: Double, reduceMotion: Bool = false) -> Int {
        guard !reduceMotion else { return 0 }
        let step = Int(floor(max(0, time) / spec(for: face).frameDuration))
        return step % frameCount
    }

    public static func resourceName(face: CursorFace, frame: Int) -> String {
        "cursor-\(face.rawValue)-\(frame % frameCount)"
    }

    /// Top-left corner of the 32 × 32 box when the sprite's hotspot sits on `tip`.
    public static func topLeft(for state: BuddyState, hotspotAt tip: CGPoint) -> CGPoint {
        let h = hotspot(for: state)
        return CGPoint(x: tip.x - h.x, y: tip.y - h.y)
    }

    /// Centre of the sprite box when its hotspot sits on `tip`: where the
    /// bubble and pill hang from, and the anchor for flight tilt and scale.
    public static func center(for state: BuddyState, hotspotAt tip: CGPoint) -> CGPoint {
        let h = hotspot(for: state)
        return CGPoint(x: tip.x - h.x + canvas.width / 2, y: tip.y - h.y + canvas.height / 2)
    }
}

/// Decoded PNG frames, loaded once and cached.
public enum CursorAssets {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var cache: [String: CGImage] = [:]

    public static func url(face: CursorFace, frame: Int) -> URL? {
        Bundle.module.url(forResource: CursorSprite.resourceName(face: face, frame: frame),
                          withExtension: "png", subdirectory: "Cursors")
    }

    public static func cgImage(face: CursorFace, frame: Int) -> CGImage? {
        let name = CursorSprite.resourceName(face: face, frame: frame)
        lock.lock()
        defer { lock.unlock() }
        if let hit = cache[name] { return hit }
        guard let url = url(face: face, frame: frame),
              let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
        cache[name] = image
        return image
    }
}

/// The companion sprite for one state, at its current frame. Drawn at 32 pt
/// with nearest-neighbour interpolation so its pixels stay crisp on Retina.
public struct CursorSpriteView: View {
    public let state: BuddyState
    public var time: Double = 0
    public var reduceMotion: Bool = Theme.Motion.reduce

    public init(state: BuddyState, time: Double = 0, reduceMotion: Bool = Theme.Motion.reduce) {
        self.state = state
        self.time = time
        self.reduceMotion = reduceMotion
    }

    public var body: some View {
        let face = CursorSprite.face(for: state)
        let frame = CursorSprite.frameIndex(for: state, at: time, reduceMotion: reduceMotion)
        Group {
            if let image = CursorAssets.cgImage(face: face, frame: frame) {
                Image(decorative: image, scale: 1)
                    .interpolation(.none)
                    .resizable()
            } else {
                Color.clear
            }
        }
        .frame(width: CursorSprite.canvas.width, height: CursorSprite.canvas.height)
        .accessibilityHidden(true)
    }
}
