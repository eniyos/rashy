import AppKit
import CoreGraphics
import ImageIO
import SwiftUI

/// The companion characters offered in the Settings > Companion marketplace.
/// Lufy is the user-supplied cursor pack the companion started with and stays
/// the default; the four originals are Rashy's own pixel art in the same
/// three-face format (drawn in app/scripts/generate_companion_cursors.py,
/// with their facts recorded in Resources/Cursors/manifest.json).
public enum CursorCharacter: String, CaseIterable, Sendable, Hashable, Identifiable {
    case luffy = "luffy"
    case pip = "pip"
    case mochi = "mochi"
    case fenn = "fenn"
    case nori = "nori"

    public var id: String { rawValue }

    /// Name shown in the companion marketplace.
    public var name: String {
        switch self {
        case .luffy: return "Lufy"
        case .pip: return "Pip"
        case .mochi: return "Mochi"
        case .fenn: return "Fenn"
        case .nori: return "Nori"
        }
    }

    /// One line describing the character in the marketplace.
    public var blurb: String {
        switch self {
        case .luffy: return "The classic supplied cursor pack that started it all (and still the default)."
        case .pip: return "A cheerful mint robot with a glowing antenna and a cyan pointer arrow."
        case .mochi: return "A round pink bunny with a strawberry clip and an oversized pencil."
        case .fenn: return "An amber fox in a violet star hat with a sparkling wand."
        case .nori: return "A night-blue owl with a golden crescent moon."
        }
    }

    /// Short theme label, matching the manifest's `theme` fact.
    public var theme: String {
        switch self {
        case .luffy: return "Original supplied cursor pack"
        case .pip: return "Mint robot"
        case .mochi: return "Strawberry bunny"
        case .fenn: return "Fox wizard"
        case .nori: return "Moon owl"
        }
    }

    /// Marketplace tags: Lufy is the classic supplied pack and factory default;
    /// the rest are Rashy originals.
    public var tags: [String] {
        self == .luffy ? ["Classic", "Default"] : ["Original"]
    }

    /// The four companions drawn for Rashy, in roster order.
    public static let originals: [CursorCharacter] = [.pip, .mochi, .fenn, .nori]
}

/// Pixel-art cursor faces. The raw values are Lufy's decoded ANI ids
/// (app/Assets/Cursors, decoded by app/scripts/decode_cursors.py); the four
/// original characters use the same three faces in their own frames.
public enum CursorFace: String, CaseIterable, Sendable, Hashable {
    /// Resting face with a pointer arrow; hotspot at the arrow tip.
    case resting = "1162"
    /// Acting face with the hand/implement; hotspot at the implement.
    case acting = "1156"
    /// Full-body thinking/listening face with arms up; hotspot at the feet.
    case thinking = "1155"

    /// Pose name used by the original characters' frame files and manifest
    /// faces (Lufy's files keep the decoded ANI id raw values instead).
    public var poseName: String {
        switch self {
        case .resting: return "resting"
        case .acting: return "acting"
        case .thinking: return "thinking"
        }
    }
}

/// One place for the companion's state → face table, per-character
/// hotspots, frame timing and placement math.
public enum CursorSprite {
    public static let canvas = CGSize(width: 32, height: 32)
    public static let frameCount = 2

    public struct Spec: Equatable, Sendable {
        public let character: CursorCharacter
        public let face: CursorFace
        /// The hotspot in sprite pixels: this point sits on the logical tip.
        public let hotspot: CGPoint
        /// Per-step durations in 1/60 s jiffies (ANI `rate` for Lufy).
        public let jiffies: [Int]
        /// Playback seconds per frame.
        public let frameDuration: Double
    }

    /// What the companion shows in each state. Edit this table to change a face.
    ///
    /// - resting (pointer arrow + face): idle, paused, error. Parked at
    ///   the pointer; paused holds frame 0 still, error shakes it.
    /// - thinking (arms-up full body): listening, thinking, done.
    /// - acting (hand/implement): working, waiting. The companion is flying
    ///   to a target, clicking there, or waiting on a confirmation at it —
    ///   the implement hotspot lands on the target.
    public static func face(for state: BuddyState) -> CursorFace {
        switch state {
        case .idle, .paused, .error: return .resting
        case .listening, .thinking, .done: return .thinking
        case .working, .waiting: return .acting
        }
    }

    /// Per-character hotspot and timing table. Lufy's facts come from the
    /// decoded ANI manifest; the originals' from the generator (same
    /// manifest). `CursorSpriteTests` keeps this table and manifest.json in
    /// step; resting stays slow (50 jiffies) and active faces fast (20).
    private static let specs: [CursorCharacter: [CursorFace: Spec]] = {
        func make(_ character: CursorCharacter, _ face: CursorFace, _ x: CGFloat, _ y: CGFloat, _ jiffies: [Int]) -> Spec {
            Spec(character: character, face: face, hotspot: CGPoint(x: x, y: y), jiffies: jiffies,
                 frameDuration: Double(jiffies[0]) / 60.0)
        }
        let slow = [50, 50], fast = [20, 20]
        return [
            .luffy: [
                .resting: make(.luffy, .resting, 0, 0, slow),
                .acting: make(.luffy, .acting, 8, 24, fast),
                .thinking: make(.luffy, .thinking, 15, 25, fast),
            ],
            .pip: [
                .resting: make(.pip, .resting, 0, 0, slow),
                .acting: make(.pip, .acting, 3, 27, fast),
                .thinking: make(.pip, .thinking, 16, 29, fast),
            ],
            .mochi: [
                .resting: make(.mochi, .resting, 0, 0, slow),
                .acting: make(.mochi, .acting, 5, 30, fast),
                .thinking: make(.mochi, .thinking, 16, 29, fast),
            ],
            .fenn: [
                .resting: make(.fenn, .resting, 0, 0, slow),
                .acting: make(.fenn, .acting, 4, 30, fast),
                .thinking: make(.fenn, .thinking, 16, 29, fast),
            ],
            .nori: [
                .resting: make(.nori, .resting, 0, 0, slow),
                .acting: make(.nori, .acting, 5, 30, fast),
                .thinking: make(.nori, .thinking, 16, 29, fast),
            ],
        ]
    }()

    public static func spec(for face: CursorFace, character: CursorCharacter = .luffy) -> Spec {
        guard let spec = specs[character]?[face] else {
            preconditionFailure("missing cursor spec for \(character.rawValue)/\(face.rawValue)")
        }
        return spec
    }

    public static func spec(for state: BuddyState, character: CursorCharacter = .luffy) -> Spec {
        spec(for: face(for: state), character: character)
    }

    public static func hotspot(for state: BuddyState, character: CursorCharacter = .luffy) -> CGPoint {
        spec(for: state, character: character).hotspot
    }

    public static func hotspot(for face: CursorFace, character: CursorCharacter = .luffy) -> CGPoint {
        spec(for: face, character: character).hotspot
    }

    public static func frameDuration(for face: CursorFace, character: CursorCharacter = .luffy) -> Double {
        spec(for: face, character: character).frameDuration
    }

    public static func frameDuration(for state: BuddyState, character: CursorCharacter = .luffy) -> Double {
        spec(for: state, character: character).frameDuration
    }

    /// Whether a state cycles its two frames. Reduce Motion and Paused hold frame 0.
    public static func animates(_ state: BuddyState, reduceMotion: Bool) -> Bool {
        !reduceMotion && state != .paused
    }

    /// Frame (0 or 1) shown at `time` seconds on the model clock.
    public static func frameIndex(for state: BuddyState, at time: Double, reduceMotion: Bool = false,
                                  character: CursorCharacter = .luffy) -> Int {
        guard animates(state, reduceMotion: reduceMotion) else { return 0 }
        return frameIndex(for: face(for: state), at: time, reduceMotion: reduceMotion, character: character)
    }

    public static func frameIndex(for face: CursorFace, at time: Double, reduceMotion: Bool = false,
                                  character: CursorCharacter = .luffy) -> Int {
        guard !reduceMotion else { return 0 }
        let step = Int(floor(max(0, time) / spec(for: face, character: character).frameDuration))
        return step % frameCount
    }

    /// Bundle resource name (no extension) for one frame. Lufy keeps the
    /// decoder's cursor-<ani id>-<frame> names; the originals are
    /// cursor-<slug>-<face>-<frame>.
    public static func resourceName(character: CursorCharacter, face: CursorFace, frame: Int) -> String {
        let index = frame % frameCount
        if character == .luffy { return "cursor-\(face.rawValue)-\(index)" }
        return "cursor-\(character.rawValue)-\(face.poseName)-\(index)"
    }

    /// Lufy's resource name (the original decoded frames).
    public static func resourceName(face: CursorFace, frame: Int) -> String {
        resourceName(character: .luffy, face: face, frame: frame)
    }

    /// Top-left corner of the 32 × 32 box when the sprite's hotspot sits on `tip`.
    public static func topLeft(for state: BuddyState, hotspotAt tip: CGPoint, character: CursorCharacter = .luffy) -> CGPoint {
        let h = hotspot(for: state, character: character)
        return CGPoint(x: tip.x - h.x, y: tip.y - h.y)
    }

    /// Centre of the sprite box when its hotspot sits on `tip`: where the
    /// bubble and pill hang from, and the anchor for flight tilt and scale.
    public static func center(for state: BuddyState, hotspotAt tip: CGPoint, character: CursorCharacter = .luffy) -> CGPoint {
        let h = hotspot(for: state, character: character)
        return CGPoint(x: tip.x - h.x + canvas.width / 2, y: tip.y - h.y + canvas.height / 2)
    }
}

/// Decoded PNG frames, loaded once and cached.
public enum CursorAssets {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var cache: [String: CGImage] = [:]

    public static func url(character: CursorCharacter = .luffy, face: CursorFace, frame: Int) -> URL? {
        Bundle.module.url(forResource: CursorSprite.resourceName(character: character, face: face, frame: frame),
                          withExtension: "png", subdirectory: "Cursors")
    }

    public static func cgImage(character: CursorCharacter = .luffy, face: CursorFace, frame: Int) -> CGImage? {
        let name = CursorSprite.resourceName(character: character, face: face, frame: frame)
        lock.lock()
        defer { lock.unlock() }
        if let hit = cache[name] { return hit }
        guard let url = url(character: character, face: face, frame: frame),
              let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
        cache[name] = image
        return image
    }
}

/// The companion sprite for one state and character, at its current frame.
/// Drawn at 32 pt with nearest-neighbour interpolation so its pixels stay
/// crisp on Retina.
public struct CursorSpriteView: View {
    public let state: BuddyState
    public var time: Double = 0
    public var reduceMotion: Bool = Theme.Motion.reduce
    public var character: CursorCharacter = .luffy

    public init(state: BuddyState, time: Double = 0, reduceMotion: Bool = Theme.Motion.reduce,
                character: CursorCharacter = .luffy) {
        self.state = state
        self.time = time
        self.reduceMotion = reduceMotion
        self.character = character
    }

    public var body: some View {
        let face = CursorSprite.face(for: state)
        let frame = CursorSprite.frameIndex(for: state, at: time, reduceMotion: reduceMotion, character: character)
        Group {
            if let image = CursorAssets.cgImage(character: character, face: face, frame: frame) {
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
