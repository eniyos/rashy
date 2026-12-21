import AppKit
import CoreGraphics
import Foundation
import SwiftUI
import Testing
@testable import RashyClient

/// The companion's pixel-art cursors: state → face table, bundled frames,
/// hotspot placement, frame timing and crisp offscreen rendering, for Lufy
/// (the default supplied pack) and the four original characters.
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

    // MARK: Roster

    @Test func rosterKeepsLufyDefaultAndAddsFourOriginals() {
        #expect(CursorCharacter.allCases == [.luffy, .pip, .mochi, .fenn, .nori])
        #expect(CursorCharacter.originals == [.pip, .mochi, .fenn, .nori])
        #expect(CursorCharacter.allCases.first == .luffy)
        #expect(Set(CursorCharacter.allCases.map(\.name)).count == CursorCharacter.allCases.count)
        for character in CursorCharacter.allCases {
            #expect(!character.name.isEmpty)
            #expect(!character.blurb.isEmpty)
            #expect(character.id == character.rawValue)
        }
        #expect(CursorSprite.spec(for: .idle).character == .luffy)
        #expect(CursorSprite.hotspot(for: .idle) == CGPoint(x: 0, y: 0))
        #expect(CursorSprite.hotspot(for: .working) == CGPoint(x: 8, y: 24))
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

    @Test func everyCharacterKeepsThePoseMappingAndItsOwnHotspotsAndRates() {
        let expected: [(BuddyState, CursorFace)] = [
            (.idle, .resting), (.paused, .resting), (.error, .resting),
            (.listening, .thinking), (.thinking, .thinking), (.done, .thinking),
            (.working, .acting), (.waiting, .acting),
        ]
        for character in CursorCharacter.allCases {
            for (state, face) in expected {
                let spec = CursorSprite.spec(for: state, character: character)
                #expect(spec.character == character)
                #expect(spec.face == face)
                #expect(spec == CursorSprite.spec(for: face, character: character))
                #expect(CursorSprite.hotspot(for: state, character: character) == spec.hotspot)
                #expect(CursorSprite.hotspot(for: face, character: character) == spec.hotspot)
                #expect(abs(CursorSprite.frameDuration(for: state, character: character) - spec.frameDuration) < 1e-9)
            }
            #expect(CursorSprite.spec(for: .resting, character: character).jiffies == [50, 50])
            #expect(CursorSprite.spec(for: .acting, character: character).jiffies == [20, 20])
            #expect(CursorSprite.spec(for: CursorFace.thinking, character: character).jiffies == [20, 20])
            #expect(abs(CursorSprite.frameDuration(for: .resting, character: character) - 50.0 / 60.0) < 1e-9)
            #expect(abs(CursorSprite.frameDuration(for: .acting, character: character) - 20.0 / 60.0) < 1e-9)
            #expect(abs(CursorSprite.frameDuration(for: CursorFace.thinking, character: character) - 20.0 / 60.0) < 1e-9)
            for face in CursorFace.allCases {
                let spec = CursorSprite.spec(for: face, character: character)
                #expect(spec.jiffies.count == CursorSprite.frameCount)
                #expect(abs(spec.frameDuration - Double(spec.jiffies[0]) / 60) < 1e-9)
            }
        }
        // The original characters' hotspots sit on their own pointer/implement/feet pixels.
        for character in CursorCharacter.originals {
            #expect(CursorSprite.hotspot(for: .resting, character: character) == CGPoint(x: 0, y: 0))
            #expect(CursorSprite.hotspot(for: CursorFace.thinking, character: character) == CGPoint(x: 16, y: 29))
        }
        #expect(CursorSprite.hotspot(for: .acting, character: .pip) == CGPoint(x: 3, y: 27))
        #expect(CursorSprite.hotspot(for: .acting, character: .mochi) == CGPoint(x: 5, y: 30))
        #expect(CursorSprite.hotspot(for: .acting, character: .fenn) == CGPoint(x: 4, y: 30))
        #expect(CursorSprite.hotspot(for: .acting, character: .nori) == CGPoint(x: 5, y: 30))
    }

    /// The bundled manifest is the generator's record of the .ani files and
    /// the original art; the Swift table must not drift from it.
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

    @Test func bundledManifestListsEveryCharacterWithItsFacts() throws {
        let manifestURL = try #require(CursorAssets.url(character: .pip, face: .resting, frame: 0)?
            .deletingLastPathComponent().appendingPathComponent("manifest.json"))
        struct Manifest: Decodable {
            struct Face: Decodable {
                let width: Int
                let height: Int
                let hotspot: [Int]
                let rateJiffies: [Int]
                let frames: [String]
                let cursor: String?
            }
            struct Character: Decodable {
                let name: String
                let theme: String?
                let origin: String
                let provenance: String
                let faces: [String: Face]
            }
            let defaultCharacter: String
            let characters: [String: Character]
        }
        let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: manifestURL))
        #expect(manifest.defaultCharacter == CursorCharacter.luffy.rawValue)
        #expect(Set(manifest.characters.keys) == Set(CursorCharacter.allCases.map(\.rawValue)))
        #expect(manifest.characters.count == CursorCharacter.allCases.count)
        for character in CursorCharacter.allCases {
            let entry = try #require(manifest.characters[character.rawValue], "manifest missing \(character.rawValue)")
            #expect(entry.name == character.name)
            #expect(entry.theme == character.theme)
            #expect(entry.origin == (character == .luffy ? "supplied-ani" : "original"))
            let provenance = entry.provenance.lowercased()
            if character == .luffy {
                #expect(provenance.contains("user-supplied"))
            } else {
                #expect(provenance.contains("original"))
                #expect(provenance.contains("no third-party licence"))
            }
            #expect(Set(entry.faces.keys) == Set(CursorFace.allCases.map(\.poseName)))
            for face in CursorFace.allCases {
                let spec = CursorSprite.spec(for: face, character: character)
                let fact = try #require(entry.faces[face.poseName], "\(character)/\(face) missing from manifest")
                #expect(fact.width == 32 && fact.height == 32)
                #expect(fact.hotspot == [Int(spec.hotspot.x), Int(spec.hotspot.y)])
                #expect(fact.rateJiffies == spec.jiffies)
                #expect(fact.frames == (0..<CursorSprite.frameCount).map {
                    CursorSprite.resourceName(character: character, face: face, frame: $0) + ".png"
                })
                if character == .luffy {
                    #expect(fact.cursor == face.rawValue)
                } else {
                    #expect(fact.cursor == nil)
                    #expect(fact.frames.allSatisfy { $0.hasPrefix("cursor-\(character.rawValue)-\(face.poseName)-") })
                }
            }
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

    @Test func frameTimingIsPerCharacterAndStillStatesHoldFrameZero() {
        let slow = 50.0 / 60.0
        let fast = 20.0 / 60.0
        for character in CursorCharacter.allCases {
            #expect(CursorSprite.frameIndex(for: .idle, at: 0, character: character) == 0)
            #expect(CursorSprite.frameIndex(for: .idle, at: slow - 0.001, character: character) == 0)
            #expect(CursorSprite.frameIndex(for: .idle, at: slow, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .idle, at: 2 * slow - 0.001, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .idle, at: 2 * slow, character: character) == 0)
            #expect(CursorSprite.frameIndex(for: .working, at: fast - 0.001, character: character) == 0)
            #expect(CursorSprite.frameIndex(for: .working, at: fast, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .waiting, at: fast, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: CursorFace.thinking, at: fast, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .done, at: 1.0, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .working, at: -5, character: character) == 0)
            #expect(CursorSprite.frameIndex(for: .resting, at: slow, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: .acting, at: fast, character: character) == 1)
            #expect(CursorSprite.frameIndex(for: CursorFace.thinking, at: fast, character: character) == 1)
            for state in BuddyState.allCases {
                #expect(CursorSprite.frameIndex(for: state, at: 10, reduceMotion: true, character: character) == 0)
                #expect(CursorSprite.frameIndex(for: state, at: 10, reduceMotion: true, character: character) == 0)
                #expect(!CursorSprite.animates(state, reduceMotion: true))
            }
            // Paused is still: frame 0 even without Reduce Motion, for every character.
            #expect(CursorSprite.frameIndex(for: .paused, at: 10, reduceMotion: false, character: character) == 0)
            #expect(!CursorSprite.animates(.paused, reduceMotion: false))
            for state in BuddyState.allCases where state != .paused {
                #expect(CursorSprite.animates(state, reduceMotion: false))
                let d = CursorSprite.frameDuration(for: state, character: character)
                #expect(CursorSprite.frameIndex(for: state, at: d, reduceMotion: false, character: character) == 1)
            }
        }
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

    @Test func hotspotPlacementUsesTheSelectedCharacter() {
        let tip = CGPoint(x: 412.5, y: 233.25)
        for character in CursorCharacter.allCases {
            for state in BuddyState.allCases {
                let hot = CursorSprite.hotspot(for: state, character: character)
                let topLeft = CursorSprite.topLeft(for: state, hotspotAt: tip, character: character)
                let center = CursorSprite.center(for: state, hotspotAt: tip, character: character)
                #expect(abs(topLeft.x + hot.x - tip.x) < 1e-9)
                #expect(abs(topLeft.y + hot.y - tip.y) < 1e-9)
                #expect(abs(center.x - (topLeft.x + CursorSprite.canvas.width / 2)) < 1e-9)
                #expect(abs(center.y - (topLeft.y + CursorSprite.canvas.height / 2)) < 1e-9)
            }
            #expect(CursorSprite.topLeft(for: .idle, hotspotAt: tip, character: character) == tip)
        }
        // Known values: the same tip places different characters by their own hotspot.
        #expect(CursorSprite.center(for: .working, hotspotAt: tip, character: .pip)
                == CGPoint(x: tip.x - 3 + 16, y: tip.y - 27 + 16))
        #expect(CursorSprite.center(for: .working, hotspotAt: tip, character: .luffy)
                == CGPoint(x: tip.x - 8 + 16, y: tip.y - 24 + 16))
        #expect(CursorSprite.center(for: .thinking, hotspotAt: tip, character: .fenn)
                == CGPoint(x: tip.x - 16 + 16, y: tip.y - 29 + 16))
        #expect(CursorSprite.center(for: .listening, hotspotAt: tip, character: .nori)
                == CGPoint(x: tip.x - 16 + 16, y: tip.y - 29 + 16))
        // Pip's acting box sits two pixels further right at the same target (hotspot 3 vs 5).
        #expect(CursorSprite.topLeft(for: .working, hotspotAt: tip, character: .pip).x
                == CursorSprite.topLeft(for: .working, hotspotAt: tip, character: .mochi).x + 2)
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

    @Test func originalCharactersBundleCrispAnimatedFramesWithOpaqueHotspots() throws {
        // The exact RGBA of every (character, face) hotspot pixel, frame 0 and 1.
        let hotspotPixel: [CursorCharacter: [CursorFace: [UInt8]]] = [
            .luffy: [.resting: [0, 0, 0, 255], .acting: [255, 115, 72, 255], .thinking: [255, 212, 142, 255]],
            .pip: [.resting: [27, 42, 56, 255], .acting: [27, 42, 56, 255], .thinking: [27, 42, 56, 255]],
            .mochi: [.resting: [58, 31, 43, 255], .acting: [43, 25, 38, 255], .thinking: [58, 31, 43, 255]],
            .fenn: [.resting: [52, 28, 26, 255], .acting: [52, 28, 26, 255], .thinking: [52, 28, 26, 255]],
            .nori: [.resting: [26, 22, 48, 255], .acting: [26, 22, 48, 255], .thinking: [96, 106, 214, 255]],
        ]
        // One exact palette pixel per original character's resting frame 0.
        let accentPixel: [CursorCharacter: (x: Int, y: Int, rgba: [UInt8])] = [
            .pip: (1, 2, [120, 232, 255, 255]),      // cyan pointer arrow
            .mochi: (18, 24, [232, 66, 88, 255]),    // strawberry nose
            .fenn: (19, 6, [255, 255, 255, 255]),    // white star glint on the hat
            .nori: (17, 10, [255, 214, 96, 255]),    // gold forehead crescent
        ]
        var signatures: [CursorCharacter: [[UInt8]]] = [:]
        for character in CursorCharacter.allCases {
            var allFrames: [[UInt8]] = []
            for face in CursorFace.allCases {
                var frames: [[UInt8]] = []
                for frame in 0..<CursorSprite.frameCount {
                    let name = character == .luffy
                        ? "cursor-\(face.rawValue)-\(frame)"
                        : "cursor-\(character.rawValue)-\(face.poseName)-\(frame)"
                    #expect(CursorSprite.resourceName(character: character, face: face, frame: frame) == name)
                    #expect(CursorAssets.url(character: character, face: face, frame: frame)?.lastPathComponent == "\(name).png")
                    let image = try #require(CursorAssets.cgImage(character: character, face: face, frame: frame),
                                             "missing \(name).png")
                    #expect(image.width == 32 && image.height == 32)
                    let pixels = try rgba(image)
                    #expect(pixels.count == 32 * 32 * 4)
                    var opaque = 0
                    for i in stride(from: 3, to: pixels.count, by: 4) {
                        #expect(pixels[i] == 0 || pixels[i] == 255)
                        if pixels[i] == 255 { opaque += 1 }
                    }
                    #expect(opaque > 400, "\(name) should be a full character, not a placeholder")
                    let h = CursorSprite.hotspot(for: face, character: character)
                    let at = (Int(h.y) * 32 + Int(h.x)) * 4
                    #expect(Array(pixels[at..<at + 4]) == hotspotPixel[character]?[face],
                            "hotspot pixel of \(character.rawValue)/\(face.rawValue) frame \(frame)")
                    #expect(pixels[(31 * 32 + 31) * 4 + 3] == 0, "\(name) bottom-right corner stays transparent")
                    frames.append(pixels)
                    allFrames.append(pixels)
                }
                // Real motion: the two frames must differ in a meaningful number of pixels, not a near-duplicate.
                var changed = 0
                for p in 0..<(32 * 32) where frames[0][p * 4..<p * 4 + 4] != frames[1][p * 4..<p * 4 + 4] {
                    changed += 1
                }
                #expect(changed >= 40, "\(character.rawValue)/\(face.rawValue) needs real motion between frames")
            }
            if let accent = accentPixel[character] {
                let rest0 = try #require(CursorAssets.cgImage(character: character, face: .resting, frame: 0))
                let pixels = try rgba(rest0)
                let at = (accent.y * 32 + accent.x) * 4
                #expect(Array(pixels[at..<at + 4]) == accent.rgba, "\(character.rawValue) resting accent pixel")
            }
            signatures[character] = allFrames
        }
        // No two characters share a frame: each is its own original art.
        for a in CursorCharacter.allCases {
            for b in CursorCharacter.allCases where a != b {
                #expect(signatures[a]?[0] != signatures[b]?[0], "\(a.rawValue) and \(b.rawValue) share resting frame 0")
                #expect(signatures[a]?[3] != signatures[b]?[3], "\(a.rawValue) and \(b.rawValue) share acting frame 1")
            }
        }
    }

    /// One ImageRenderer pass at 2× covers every character × pose. Keeping
    /// SwiftUI rendering to a single main-actor pass stops it from starving
    /// concurrent MainActor suites (DrawClientTests polls in 10 ms steps) on
    /// slow CI runners; timing/frame state is asserted without rendering.
    @Test func spriteDrawsNearestNeighbourCrispAtTwoX() async throws {
        let poses: [(state: BuddyState, face: CursorFace)] = [
            (.idle, .resting), (.working, .acting), (.listening, .thinking),
        ]
        let characters = CursorCharacter.allCases
        let image = await MainActor.run { () -> CGImage? in
            _ = NSApplication.shared
            let grid = VStack(spacing: 0) {
                ForEach(characters) { character in
                    HStack(spacing: 0) {
                        ForEach(poses.indices, id: \.self) { i in
                            CursorSpriteView(state: poses[i].state, time: 0, reduceMotion: true, character: character)
                                .frame(width: 32, height: 32)
                        }
                    }
                }
            }
            let size = CGSize(width: CGFloat(poses.count * 32), height: CGFloat(characters.count * 32))
            return DrawShots.render(grid, size: size, scale: 2)
        }
        let rendered = try #require(image)
        #expect(rendered.width == poses.count * 64 && rendered.height == characters.count * 64)
        let out = try rgba(rendered)
        let w = rendered.width
        let stride = w * 4
        var checked = 0
        var badBlocks = 0
        var badTransparent = 0
        for (row, character) in characters.enumerated() {
            for col in 0..<poses.count {
                let face = poses[col].face
                let source = try rgba(try #require(CursorAssets.cgImage(character: character, face: face, frame: 0)))
                for y in 0..<32 {
                    for x in 0..<32 {
                        let s = (y * 32 + x) * 4
                        let ox = col * 64 + x * 2
                        let oy = row * 64 + y * 2
                        let p00 = (oy * w + ox) * 4
                        let p01 = p00 + 4
                        let p10 = p00 + stride
                        let p11 = p10 + 4
                        if source[s + 3] == 0 {
                            if out[p00 + 3] != 0 || out[p01 + 3] != 0 || out[p10 + 3] != 0 || out[p11 + 3] != 0 {
                                badTransparent += 1
                            }
                            continue
                        }
                        var ok = true
                        if out[p00] != out[p01] || out[p00] != out[p10] || out[p00] != out[p11] { ok = false }
                        if out[p00 + 1] != out[p01 + 1] || out[p00 + 1] != out[p10 + 1] || out[p00 + 1] != out[p11 + 1] { ok = false }
                        if out[p00 + 2] != out[p01 + 2] || out[p00 + 2] != out[p10 + 2] || out[p00 + 2] != out[p11 + 2] { ok = false }
                        if out[p00 + 3] != 255 || out[p01 + 3] != 255 || out[p10 + 3] != 255 || out[p11 + 3] != 255 { ok = false }
                        let dr = abs(Int(out[p00]) - Int(source[s]))
                        let dg = abs(Int(out[p00 + 1]) - Int(source[s + 1]))
                        let db = abs(Int(out[p00 + 2]) - Int(source[s + 2]))
                        if dr > 1 || dg > 1 || db > 1 { ok = false }
                        if !ok { badBlocks += 1 }
                        checked += 1
                    }
                }
            }
        }
        #expect(badBlocks == 0, "\(badBlocks) blended or missing 2×2 blocks")
        #expect(badTransparent == 0, "\(badTransparent) transparent source pixels drew colour")
        #expect(checked > 6_000)
    }

    /// The single 2× grid above checks how every character × pose renders.
    /// This test stays off the main actor and checks the bundled CGImage pixels
    /// the view reads for every character and pose.
    @Test func everyCharacterDrawsCrispAtTwoXInAllThreePoses() throws {
        for character in CursorCharacter.allCases {
            for face in CursorFace.allCases {
                let image = try #require(CursorAssets.cgImage(character: character, face: face, frame: 0))
                #expect(image.width == 32 && image.height == 32)
                let pixels = try rgba(image)
                var opaque = 0
                var nonBinary = 0
                for i in stride(from: 3, to: pixels.count, by: 4) {
                    if pixels[i] == 255 { opaque += 1 } else if pixels[i] != 0 { nonBinary += 1 }
                }
                #expect(opaque > 400, "\(character.rawValue)/\(face.rawValue) should be a full character")
                #expect(nonBinary == 0, "\(character.rawValue)/\(face.rawValue) has anti-aliased alpha")
            }
        }
    }

    /// The 2× grid above checks the view output for these states; keep this
    /// test off the main actor and check the selection inputs it uses.
    @Test func spriteViewShowsThePickedCharacterAndHoldsFrameZeroWhenStill() throws {
        let slow = 50.0 / 60.0
        #expect(CursorSprite.frameIndex(for: .idle, at: 0, reduceMotion: false, character: .mochi) == 0)
        #expect(CursorSprite.frameIndex(for: .idle, at: slow, reduceMotion: false, character: .mochi) == 1)
        #expect(CursorSprite.frameIndex(for: .idle, at: slow, reduceMotion: true, character: .mochi) == 0)
        #expect(CursorSprite.frameIndex(for: .paused, at: slow, reduceMotion: false, character: .mochi) == 0)
        #expect(CursorSprite.frameIndex(for: .idle, at: slow, reduceMotion: false, character: .pip) == 1)
        let mochi = try rgba(try #require(CursorAssets.cgImage(character: .mochi, face: .resting, frame: 1)))
        let pip = try rgba(try #require(CursorAssets.cgImage(character: .pip, face: .resting, frame: 1)))
        #expect(pip != mochi)
        let view = CursorSpriteView(state: .idle, time: slow, reduceMotion: false, character: .pip)
        #expect(view.character == .pip && view.state == .idle && view.time == slow && !view.reduceMotion)
    }

    /// One scene render: the scene keeps the chosen character and its acting
    /// hotspot lands on the tip with that character's own pixel colour.
    @MainActor @Test func drawShotsSceneDrawsTheSceneCharacterAtItsHotspot() throws {
        _ = NSApplication.shared
        let size = CGSize(width: 480, height: 400)
        let origin = CGPoint(x: 20, y: 20)
        let tip = CGPoint(x: 300, y: 220)
        let scene = DrawShots.Scene(items: [], time: 0, companion: tip,
                                    companionState: .working, companionCharacter: .pip)
        #expect(scene.companionCharacter == .pip)
        #expect(DrawShots.Scene(items: [], time: 0).companionCharacter == .luffy)
        let image = try #require(DrawShots.scene(scene, fixture: nil, size: size, windowOrigin: origin, scale: 1))
        #expect(image.width == 480 && image.height == 400)
        let out = try rgba(image)
        let hotspot = CursorSprite.hotspot(for: .working, character: .pip)
        let topLeft = CursorSprite.topLeft(for: .working, hotspotAt: tip, character: .pip)
        let sx = Int(topLeft.x + hotspot.x)
        let sy = Int(topLeft.y + hotspot.y)
        let source = try rgba(try #require(CursorAssets.cgImage(character: .pip, face: .acting, frame: 0)))
        let s = (Int(hotspot.y) * 32 + Int(hotspot.x)) * 4
        let at = (sy * 480 + sx) * 4
        #expect(out[at + 3] == 255)
        for c in 0..<3 {
            #expect(abs(Int(out[at + c]) - Int(source[s + c])) <= 1,
                    "tip pixel channel \(c) should be Pip's acting ink, not Lufy's")
        }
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
