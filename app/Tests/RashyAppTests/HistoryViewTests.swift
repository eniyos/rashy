import AppKit
import RashyClient
import Testing
@testable import RashyApp

@MainActor
@Test func historyUsesTheNormalTitlebarAndFitsBothPanes() throws {
    _ = NSApplication.shared
    let window = AppWindows.make("history", state: onboardingState())
    window.isReleasedWhenClosed = false
    defer { window.close() }
    #expect(window.title == "History")
    #expect(window.titleVisibility == .visible)
    #expect(!window.styleMask.contains(.fullSizeContentView))
    #expect(!window.titlebarAppearsTransparent)
    let content = try #require(window.contentView)
    #expect(content.bounds.size == HistoryView.contentSize)
}

@MainActor
@Test func copyingHistoryLogShowsTheOutcome() throws {
    let state = onboardingState()
    let pasteboard = HistoryPasteboard()
    state.pasteboard = pasteboard
    let view = HistoryView(state: state)
    var task = TaskRecord(id: "1", title: "Draft notes", state: "done", started: .now, mode: "dryRun")
    task.steps = [Step(id: "s", line: "done", text: "Done", status: .done)]
    view.copyLog(task)
    #expect(pasteboard.text == "done\t0.00 s")
    let toast = try #require(state.toasts.current)
    #expect(toast.title == "Log copied")
    state.toasts.dismiss(toast.id)
    pasteboard.succeeds = false
    view.copyLog(task)
    #expect(state.toasts.current?.title == "Could not copy the log")
}

private final class HistoryPasteboard: PasteboardWriting {
    var text: String?
    var succeeds = true
    func write(_ text: String) -> Bool {
        self.text = text
        return succeeds
    }
}

@Test func historyDetailIgnoresASelectionHiddenBySearch() {
    let date = Date(timeIntervalSince1970: 0)
    let unrelated = TaskRecord(id: "1", title: "Shopping", state: "done", started: date, mode: "dryRun")
    let matching = TaskRecord(id: "2", title: "Draft notes", state: "done", started: date, mode: "dryRun")

    #expect(HistoryView.detailTask(from: [unrelated, matching], matching: "NOTES", selection: unrelated.id)?.id == matching.id)
    #expect(HistoryView.detailTask(from: [unrelated], matching: "notes", selection: unrelated.id) == nil)
    #expect(HistoryView.detailTask(from: [unrelated, matching], matching: "", selection: unrelated.id)?.id == unrelated.id)
}

@Test func historySearchIgnoresLeadingAndTrailingWhitespace() {
    let date = Date(timeIntervalSince1970: 0)
    let unrelated = TaskRecord(id: "1", title: "Shopping", state: "done", started: date, mode: "dryRun")
    let matching = TaskRecord(id: "2", title: "Draft notes", state: "done", started: date, mode: "dryRun")
    let tasks = [unrelated, matching]

    #expect(HistoryView.filter(tasks, matching: "  draft notes\n") == [matching])
    #expect(HistoryView.detailTask(from: tasks, matching: "\t \n", selection: unrelated.id)?.id == unrelated.id)
    #expect(HistoryView.filter(tasks, matching: "draft  notes").isEmpty)
}
