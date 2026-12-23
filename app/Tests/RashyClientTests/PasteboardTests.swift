import AppKit
import Foundation
import Testing
@testable import RashyClient

private final class RecordingPasteboard: PasteboardWriting {
    var writes: [String] = []
    func write(_ text: String) -> Bool {
        writes.append(text)
        return true
    }
}

@Test func writeTextSkipsEmptyAndBlankTextWithoutCallingWrite() {
    let board = RecordingPasteboard()
    #expect(!board.writeText(""))
    #expect(!board.writeText(" \n\t "))
    #expect(board.writes.isEmpty)
    #expect(board.writeText("hello"))
    #expect(board.writes == ["hello"])
}

@Test func answerCopyNeverWritesBlankText() {
    let board = RecordingPasteboard()
    #expect(!AnswerActions.copy("  \n ", to: board))
    #expect(board.writes.isEmpty)
    #expect(AnswerActions.copy(" hi ", to: board))
    #expect(board.writes == ["hi"])
}

@MainActor
@Test func systemPasteboardRefusesEmptyTextAndLeavesTheBoardAlone() {
    let board = NSPasteboard.withUniqueName()
    defer { board.releaseGlobally() }
    board.clearContents()
    board.setString("keep me", forType: .string)
    let pasteboard = SystemPasteboard(board: board)

    #expect(!pasteboard.write(""))
    #expect(!pasteboard.write(" \n\t"))
    #expect(board.string(forType: .string) == "keep me")

    #expect(pasteboard.write("hello"))
    #expect(board.string(forType: .string) == "hello")

    #expect(!pasteboard.write(""))
    #expect(board.string(forType: .string) == "hello")
}
