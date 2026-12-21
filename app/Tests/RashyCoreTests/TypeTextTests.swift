import Testing
@testable import RashyCore

/// Typed text keeps the user's punctuation exactly: curly apostrophes and
/// quotes inside the text stay, while a wrapping pair of smart quotes is
/// delimiter syntax (and still types without the quotes, as before).
@Suite struct TypeTextTests {
    func cmd(_ s: String) -> Command? { CommandParser.parse(s)?.command }

    @Test func curlyPunctuationInsideTypedTextIsPreserved() {
        #expect(cmd(#"type "don’t stop""#) == .type(text: "don’t stop"))
        #expect(cmd("type don’t stop") == .type(text: "don’t stop"))
        #expect(cmd("type: don’t") == .type(text: "don’t"))
        #expect(cmd("write “don’t stop”") == .type(text: "don’t stop"))
        #expect(cmd("type “She said “hi””") == .type(text: "She said “hi”"))
        #expect(cmd("type “Tamil பாடல்கள் 🎵 — don’t!”") == .type(text: "Tamil பாடல்கள் 🎵 — don’t!"))
        #expect(cmd("type ’tis the season") == .type(text: "’tis the season"))
    }

    @Test func smartQuoteDelimitersStillWork() {
        #expect(cmd("type “smart quotes”") == .type(text: "smart quotes"))
        #expect(cmd("type ‘smart quotes’") == .type(text: "smart quotes"))
        #expect(cmd("type “”") == nil)
        #expect(cmd(#"say “hi”"#) == .say(text: "hi"))
    }

    @Test func escapedCharactersAndElementTypingKeepTheirText() {
        #expect(cmd(#"type "a\nb""#) == .type(text: "a\nb"))
        #expect(cmd(#"type "a\\b \"quoted\"""#) == .type(text: "a\\b \"quoted\""))
        #expect(cmd("type #1 “don’t”") == .typeElement(n: 1, text: "don’t"))
        #expect(cmd(#"type #2: "Tamil 🎵""#) == .typeElement(n: 2, text: "Tamil 🎵"))
        #expect(cmd("type #3 “smart quotes”") == .typeElement(n: 3, text: "smart quotes"))
    }
}
