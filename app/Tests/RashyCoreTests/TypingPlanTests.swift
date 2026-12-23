import Foundation
import Testing
@testable import RashyCore

/// Typing plan: chunks of at most 20 UTF-16 units without splitting surrogate
/// pairs, newlines as Return and tabs as Tab key events.
@Suite struct TypingPlanTests {
    @Test func chunksStayWithin20UTF16UnitsAndKeepEmojiWhole() {
        let family = "👨‍👩‍👧‍👦"
        let text = String(repeating: "a", count: 19) + "😀" + family + "é" + "café "
            + String(repeating: "z", count: 25) + "👩🏽‍💻"
        let chunks = EventPlanner.chunkText(text)
        #expect(chunks.joined() == text)
        #expect(!chunks.isEmpty)
        #expect(chunks.allSatisfy { !$0.isEmpty && $0.utf16.count <= EventPlanner.typeChunk })
        // Decoding back to the same String proves no chunk ends inside a surrogate pair.
        #expect(chunks.allSatisfy { String(decoding: Array($0.utf16), as: UTF16.self) == $0 })
        #expect(chunks.contains { $0.contains(family) })
        #expect(chunks.contains { $0.contains("😀") })
        #expect(chunks.contains { $0.contains("👩🏽‍💻") })
    }

    @Test func oversizedGraphemeSplitsOnScalarBoundaries() {
        let combining = "a" + String(repeating: "\u{0301}", count: 30)
        #expect(combining.count == 1 && combining.utf16.count == 31)
        let chunks = EventPlanner.chunkText(combining)
        #expect(chunks.joined() == combining)
        #expect(chunks.map(\.utf16.count) == [20, 11])
        #expect(chunks.allSatisfy { String(decoding: Array($0.utf16), as: UTF16.self) == $0 })

        let emojiRun = "😀" + String(repeating: "\u{0301}", count: 20)
        #expect(emojiRun.count == 1 && emojiRun.utf16.count == 22)
        let emojiChunks = EventPlanner.chunkText(emojiRun)
        #expect(emojiChunks.joined() == emojiRun)
        #expect(emojiChunks.allSatisfy { $0.utf16.count <= EventPlanner.typeChunk })
        #expect(emojiChunks.allSatisfy { String(decoding: Array($0.utf16), as: UTF16.self) == $0 })
        #expect(emojiChunks.first?.unicodeScalars.first?.value == 0x1F600)  // surrogate pair never split
    }

    @Test func newlinesBecomeReturnAndTabsBecomeTabKeyEvents() throws {
        var held = HeldState()
        let evs = try EventPlanner.plan(.type(text: "a\nb\tc\r\nd"), mapping: nil, held: &held)
        #expect(evs.map(\.kind) == [.unicode, .keyDown, .keyUp, .unicode, .keyDown, .keyUp,
                                    .unicode, .keyDown, .keyUp, .unicode])
        #expect(evs[0].text == "a")
        #expect(evs[1].key == "return" && evs[2].key == "return")
        #expect(evs[1].keyCode == Keys.codes["return"] && evs[2].keyCode == Keys.codes["return"])
        #expect(evs[3].text == "b")
        #expect(evs[4].key == "tab" && evs[5].key == "tab")
        #expect(evs[4].keyCode == Keys.codes["tab"] && evs[5].keyCode == Keys.codes["tab"])
        #expect(evs[6].text == "c")
        #expect(evs[7].key == "return" && evs[8].key == "return")  // "\r\n" is one Return
        #expect(evs[9].text == "d")
        #expect(!evs.contains { $0.kind == .unicode && (($0.text ?? "").contains("\n") || ($0.text ?? "").contains("\t")) })
    }

    @Test func longMixedTextUnitsReconstructExactlyAndStayWithin20() {
        let text = String(repeating: "x", count: 19) + "\n" + String(repeating: "😀", count: 12) + "\t"
            + "café — résumé 👨‍👩‍👧‍👦 " + String(repeating: "y", count: 64)
        let units = EventPlanner.typeUnits(text, flags: 0)
        #expect(units.map(\.text).joined() == text)
        let unicode = units.filter { $0.events.count == 1 && $0.events[0].kind == .unicode }
        #expect(!unicode.isEmpty)
        #expect(unicode.allSatisfy { ($0.events[0].text ?? "").utf16.count <= EventPlanner.typeChunk })
        #expect(unicode.allSatisfy { $0.events[0].text == $0.text })
        let returns = units.filter { $0.text == "\n" }
        #expect(returns.count == 1)
        #expect(returns.allSatisfy { $0.events.map(\.kind) == [.keyDown, .keyUp] && $0.events.allSatisfy { $0.key == "return" } })
        let tabs = units.filter { $0.text == "\t" }
        #expect(tabs.count == 1)
        #expect(tabs.allSatisfy { $0.events.map(\.kind) == [.keyDown, .keyUp] && $0.events.allSatisfy { $0.key == "tab" } })
    }

    @Test func heldFlagsCarryToUnicodeChunksAndSpecialKeys() {
        let shift = Keys.modifierFlags["shift"] ?? 0
        let units = EventPlanner.typeUnits("A\n😀\tB", flags: shift)
        #expect(units.allSatisfy { $0.events.allSatisfy { $0.flags == shift } })
        #expect(units.map(\.text).joined() == "A\n😀\tB")
    }
}
