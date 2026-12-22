import ApplicationServices
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// Typing reliability: chunk sizes, special characters, read-back verification,
/// suffix retry, adaptive pacing, clipboard paste fallback and focus checks.
/// Only fake fields, a recording poster and a fake clipboard are used; no GUI
/// app is opened and nothing reaches the live event stream.
@Suite struct TypingReliabilityTests {
    func typedText(_ log: [(OSEvent, PostTarget)]) -> String {
        var out = ""
        for (e, _) in log {
            if e.kind == .unicode { out += e.text ?? "" }
            else if e.kind == .keyDown, e.key == "return" { out += "\n" }
            else if e.kind == .keyDown, e.key == "tab" { out += "\t" }
        }
        return out
    }

    @Test func longMixedTextIsExactInChunksAtMost20UTF16Units() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        wireTyping(ex, field: field)
        let text = "Hi eniyos 👋 — café 😀 👨‍👩‍👧‍👦!\nSecond line with \"quotes\", ‘curly’, ellipsis… and a tab\there.\n"
            + String(repeating: "abcdefghij", count: 12) + " 🌟"
        #expect(text.utf16.count > 120 && text.count > 120)
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && out.via == "pid-events")
        #expect(field.text == text)
        let poster = ex.poster as! RecordingPoster
        #expect(poster.log.allSatisfy { $0.1 == .process(42) })
        let unicode = poster.log.filter { $0.0.kind == .unicode }.compactMap { $0.0.text }
        #expect(!unicode.isEmpty)
        #expect(unicode.allSatisfy { !$0.isEmpty && $0.utf16.count <= 20 })
        #expect(unicode.allSatisfy { String(decoding: Array($0.utf16), as: UTF16.self) == $0 })
        #expect(!unicode.contains { $0.contains("\n") || $0.contains("\t") })
        #expect(typedText(poster.log) == text)
        let newlines = text.filter { $0 == "\n" }.count
        let returnDowns = poster.log.filter { $0.0.kind == .keyDown && $0.0.key == "return" }
        let returnUps = poster.log.filter { $0.0.kind == .keyUp && $0.0.key == "return" }
        #expect(returnDowns.count == newlines && returnUps.count == newlines)
        let tabDowns = poster.log.filter { $0.0.kind == .keyDown && $0.0.key == "tab" }
        #expect(tabDowns.count == 1)
    }

    @Test func fastDefaultPacingWithoutDrops() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        var sleeps: [useconds_t] = []
        wireTyping(ex, field: field, sleep: { sleeps.append($0) })
        let text = String(repeating: "a", count: 60)  // 3 units
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && field.text == text)
        #expect(sleeps == [4_000, 4_000])  // 4 ms fast default between units, no poll sleeps
    }

    @Test func keyPathRetriesOnlyTheMissingSuffixAndAdaptsPacing() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        var sleeps: [useconds_t] = []
        wireTyping(ex, field: field, sleep: { sleeps.append($0) })
        var dropped = false
        field.handler = { event in
            if event.kind == .unicode && !dropped {
                dropped = true
                return true  // drop the first chunk completely
            }
            return false
        }
        let text = String(repeating: "abcdefghij", count: 13)  // 130 chars
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && out.via == "pid-events")
        #expect(field.text == text)
        let poster = ex.poster as! RecordingPoster
        let unicode = poster.log.filter { $0.0.kind == .unicode }.compactMap { $0.0.text }
        let firstChunk = String(text.prefix(20))
        #expect(unicode.count == 8)
        #expect(unicode[0] == firstChunk && unicode[1] == firstChunk)  // retry re-posts only the missing chunk
        #expect(unicode.allSatisfy { $0.utf16.count <= 20 })
        #expect(sleeps.contains(10_000))  // pacing doubled from 4 ms to 10 ms after the drop
        #expect(sleeps.contains(5_000))   // and recovered after clean chunks
        #expect(!sleeps.contains(4_000))  // never went back below the drop-adjusted floor
    }

    @Test func partialChunkRetriesOnlyMissingCharactersWithoutDuplicating() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        wireTyping(ex, field: field)
        let text = String(repeating: "abcdefghij", count: 5)  // 50 chars
        let chars = Array(text)
        var partial = true
        field.handler = { event in
            if event.kind == .unicode, partial {
                partial = false
                field.text += String((event.text ?? "").prefix(7))
                return true
            }
            return false
        }
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && field.text == text)
        let poster = ex.poster as! RecordingPoster
        let unicode = poster.log.filter { $0.0.kind == .unicode }.compactMap { $0.0.text }
        #expect(unicode[0] == String(chars[0..<20]))
        #expect(unicode[1] == String(chars[7..<27]))  // resumes at the missing character, not the chunk start
        #expect(unicode.allSatisfy { $0.utf16.count <= 20 })
    }

    @Test func axInsertIsVerifiedAndRetriesOnlyTheMissingSuffix() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        field.axAttributes = [kAXSelectedTextAttribute]
        var calls = 0
        let text = "Message to Priya: café 😀 — line one\nline two with 👨‍👩‍👧‍👦 and "
            + String(repeating: "abcdefghij", count: 8) + "!"
        field.axWriter = { _, value in
            calls += 1
            if calls == 1 { field.text += String(value.prefix(10)) } else { field.text += value }
            return true
        }
        let clipboard = FakeClipboard()
        wireTyping(ex, field: field, clipboard: clipboard)
        ex.axTypeSettleTimeout = 0.02
        ex.axTypeSleep = { _ in }
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && out.via == "ax-insert")
        #expect(field.text == text)
        #expect(calls == 2)
        #expect(field.axSets.count == 2)
        #expect(field.axSets[0].1 == text)
        #expect(field.axSets[1].1 == String(text.dropFirst(10)))
        #expect((ex.poster as! RecordingPoster).log.isEmpty)  // no key fallback
        #expect(clipboard.events.isEmpty)  // no paste fallback
    }

    @Test func axValueInsertIsVerifiedAndRetriedOnce() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        field.axAttributes = [kAXValueAttribute]
        var calls = 0
        field.axWriter = { _, value in
            calls += 1
            field.text = calls == 1 ? String(value.prefix(20)) : value
            return true
        }
        wireTyping(ex, field: field)
        ex.axTypeSettleTimeout = 0.02
        ex.axTypeSleep = { _ in }
        let text = String(repeating: "word ", count: 30)
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && out.via == "ax-value")
        #expect(field.text == text && calls == 2)
        #expect(field.axSets.count == 2 && field.axSets[1].1 == text)
        #expect((ex.poster as! RecordingPoster).log.isEmpty)
    }

    @Test func clipboardPasteFallbackIsChosenOnlyAfterAxAndKeysFailAndRestoresClipboard() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        let clipboard = FakeClipboard(items: ["keep me"])
        var sleeps: [useconds_t] = []
        wireTyping(ex, field: field, clipboard: clipboard, sleep: { sleeps.append($0) })
        // AX insert reports success but changes nothing; the key path drops every
        // key: only then may the clipboard paste fallback run.
        field.axAttributes = [kAXSelectedTextAttribute, kAXValueAttribute]
        field.axWriter = { _, _ in true }
        ex.axTypeSettleTimeout = 0.02
        ex.axTypeSleep = { _ in }
        field.handler = { event in
            if event.kind == .unicode { return true }  // keys drop every chunk
            if event.kind == .keyDown || event.kind == .keyUp, event.key == "return" || event.key == "tab" { return true }
            return false
        }
        let text = "Dropped keys should still arrive: café 😀\nsecond line"
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(out.ok && out.via == "clipboard-paste")
        #expect(field.text == text)
        #expect(field.axSets.count == 2)  // AX was attempted first, both attributes
        #expect(clipboard.writes == [text])
        #expect(clipboard.restored.count == 1)
        #expect(clipboard.items == ["keep me"])
        #expect(clipboard.events.first == "snapshot")
        #expect(clipboard.events.last == "restore")
        #expect(sleeps.contains { $0 >= 10_000 })
        let poster = ex.poster as! RecordingPoster
        let lastUnicode = poster.log.lastIndex { $0.0.kind == .unicode }
        let pasteDown = poster.log.firstIndex { $0.0.kind == .keyDown && $0.0.key == "v" }
        #expect(lastUnicode != nil && pasteDown != nil && lastUnicode! < pasteDown!)
        #expect(poster.log.filter { $0.0.kind == .keyDown && $0.0.key == "v" }.count == 1)
        #expect(poster.log.contains { $0.0.kind == .keyDown && $0.0.key == "cmd" })
    }

    @Test func clipboardIsUntouchedWhenKeysSucceed() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        let clipboard = FakeClipboard()
        wireTyping(ex, field: field, clipboard: clipboard)
        let out = ex.execute(.type(text: "normal message 👋"), mapping: nil)
        #expect(out.ok && out.via == "pid-events")
        #expect(field.text == "normal message 👋")
        #expect(clipboard.events.isEmpty && clipboard.writes.isEmpty && clipboard.items == ["old clipboard"])
    }

    @Test func secureFieldIsNeverReadOrPasted() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        field.secure = true
        let clipboard = FakeClipboard()
        wireTyping(ex, field: field, clipboard: clipboard)
        field.handler = { event in
            if event.kind == .unicode { return true }
            if event.kind == .keyDown, event.key == "return" || event.key == "tab" || event.key == "v" { return true }
            return false
        }
        let out = ex.execute(.type(text: "hunter2\nnext"), mapping: nil)
        #expect(out.ok && out.via == "pid-events")
        #expect(field.text.isEmpty)  // every key was dropped by the fake app
        #expect(field.valueReads == 0 && field.selectedReads == 0)
        #expect(clipboard.events.isEmpty)
        let poster = ex.poster as! RecordingPoster
        #expect(poster.log.contains { $0.0.kind == .unicode && $0.0.text == "hunter2" })
        #expect(poster.log.contains { $0.0.kind == .keyDown && $0.0.key == "return" })
    }

    @Test func noTextFocusIsAClearErrorAndPostsNothing() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        field.present = false
        wireTyping(ex, field: field)
        let out = ex.execute(.type(text: "hello"), mapping: nil)
        #expect(!out.ok && out.error == Executor.noTextFocus && out.via == "none")
        #expect((ex.poster as! RecordingPoster).log.isEmpty)
        // A non-text focused element (a button) is not a text field either.
        field.present = true
        field.reportsTextRole = false
        let nonText = ex.execute(.type(text: "hello"), mapping: nil)
        #expect(!nonText.ok && nonText.error == Executor.noTextFocus)
        #expect((ex.poster as! RecordingPoster).log.isEmpty)
    }

    @Test func focusWaitIsBoundedAndCatchesADelayedElectronField() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        wireTyping(ex, field: field)
        var polls = 0
        ex.readFocus = { _ in
            polls += 1
            return polls > 3 ? field.reading() : nil
        }
        ex.typingFocusWait = 0.1
        ex.typingFocusPoll = 0.01
        let out = ex.execute(.type(text: "hi"), mapping: nil)
        #expect(out.ok && field.text == "hi")
        #expect(polls == 5)  // 4 focus polls, then the focus guard before the unit

        let never = privateDriveExecutor()
        let absent = FakeTypingField()
        wireTyping(never, field: absent)
        var absentPolls = 0
        never.readFocus = { _ in
            absentPolls += 1
            return nil
        }
        never.typingFocusWait = 0.05
        never.typingFocusPoll = 0.01
        let failed = never.execute(.type(text: "hi"), mapping: nil)
        #expect(!failed.ok && failed.error == Executor.noTextFocus)
        #expect(absentPolls == 6)  // bounded: 5 polls + the final attempt
        #expect((never.poster as! RecordingPoster).log.isEmpty)
    }

    @Test func focusMovingMidTypingStopsWithTargetChanged() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        wireTyping(ex, field: field)
        let text = String(repeating: "hello world ", count: 4)  // 48 chars
        var moved = false
        field.handler = { event in
            if event.kind == .unicode && !moved {
                moved = true
                field.focusID = "field-2"
            }
            return false
        }
        let out = ex.execute(.type(text: text), mapping: nil)
        #expect(!out.ok && out.error == Executor.focusLost)
        #expect(out.error?.hasPrefix("target_changed") == true)
        let poster = ex.poster as! RecordingPoster
        let unicode = poster.log.filter { $0.0.kind == .unicode }.compactMap { $0.0.text }
        #expect(unicode == [String(text.prefix(20))])
        #expect(field.text == String(text.prefix(20)))
    }

    @Test func axSelectedTextIsUsedForVerificationWhenAXValueIsUnavailable() {
        let ex = backgroundExecutor()
        let field = FakeTypingField(text: "draft")
        field.selectedTextOnly = true
        field.selectedText = "draft"
        wireTyping(ex, field: field)
        let out = ex.execute(.type(text: " new"), mapping: nil)
        #expect(out.ok && out.via == "pid-events")
        #expect(field.text == "draft new")
        #expect(field.valueReads > 0 && field.selectedReads > 0)
    }

    @Test func alteredTextIsAnExplicitUnverifiedErrorNeverASilentSuccess() {
        let ex = backgroundExecutor()
        let field = FakeTypingField()
        let clipboard = FakeClipboard()
        wireTyping(ex, field: field, clipboard: clipboard)
        field.handler = { event in
            if event.kind == .unicode, let t = event.text {
                field.text += t.replacingOccurrences(of: "\"", with: "“")
                return true
            }
            return false
        }
        let out = ex.execute(.type(text: "He said \"hi\""), mapping: nil)
        #expect(!out.ok && out.error?.hasPrefix("type_unverified") == true)
        #expect(field.text == "He said “hi“")
        #expect(clipboard.events.isEmpty)
    }

    @Test func modifiedTypeIsStillRefusedBeforeAnyFocusReadOrPaste() {
        let ex = privateDriveExecutor()
        let field = FakeTypingField()
        let clipboard = FakeClipboard()
        wireTyping(ex, field: field, clipboard: clipboard)
        ex.typeSleep = { _ in }
        #expect(ex.execute(.hold(key: "cmd"), mapping: nil).ok)
        let out = ex.execute(.type(text: "q"), mapping: nil)
        #expect(!out.ok && out.error == Executor.modifiedTypeRefused)
        let poster = ex.poster as! RecordingPoster
        #expect(!poster.log.contains { $0.0.kind == .unicode })
        #expect(field.text.isEmpty && clipboard.events.isEmpty)
    }

    @Test func checkTypedHandlesCaretMiddleSentinelsDuplicatesAndMismatches() {
        #expect(Executor.checkTyped("XY", before: "abcd", after: "abXYcd") == .complete)
        #expect(Executor.checkTyped("XYZ", before: "abcd", after: "abXYcd") == .missingSuffix("Z"))
        #expect(Executor.checkTyped("hello", before: "\n", after: "\nhello\n") == .complete)
        #expect(Executor.checkTyped("hello", before: "\n", after: "\nhel") == .missingSuffix("lo"))
        #expect(Executor.checkTyped("hello", before: "\n", after: "hello\n") == .complete)
        #expect(Executor.checkTyped("hello", before: "hello", after: "hellohello") == .complete)
        #expect(Executor.checkTyped("hello", before: "draft", after: "draft") == .missingSuffix("hello"))
        #expect(Executor.checkTyped("hello", before: "", after: "hello\u{00A0}world") == .mismatch)
        #expect(Executor.checkTyped("hello", before: "", after: "Hello") == .mismatch)
        #expect(Executor.checkTyped("hello", before: "hi ", after: "hi hello") == .complete)
    }
}
