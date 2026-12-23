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
    let log = try #require(pasteboard.text)
    #expect(log.contains("Draft notes"))
    #expect(log.contains("Done"))
    #expect(log.contains("done\t0.00 s"))
    #expect(pasteboard.writes == [log])
    let toast = try #require(state.toasts.current)
    #expect(toast.title == "Log copied")
    state.toasts.dismiss(toast.id)
    pasteboard.succeeds = false
    view.copyLog(task)
    #expect(state.toasts.current?.title == "Could not copy the log")
}

@Test func historyLogTextForZeroActionTaskCarriesHeaderAndNote() {
    let start = Date(timeIntervalSince1970: 1_000)
    let task = TaskRecord(id: "2", title: "WhatsApp and send a hi message to Amma", state: "stopped",
                          started: start, ended: start.addingTimeInterval(18.5), mode: "drive",
                          notes: ["Task stopped: the action was not confirmed"])
    let log = HistoryView.logText(for: task)
    #expect(!log.isEmpty)
    #expect(log.contains("WhatsApp and send a hi message to Amma"))
    #expect(log.contains("Stopped"))
    #expect(log.contains("Drive"))
    #expect(log.contains("18.5 s"))
    #expect(log.contains("Task stopped: the action was not confirmed"))
    #expect(log.contains("No actions ran."))
}

@MainActor
@Test func copyingZeroActionHistoryLogWritesTheHeaderAndNotes() throws {
    let state = onboardingState()
    let pasteboard = HistoryPasteboard()
    state.pasteboard = pasteboard
    let view = HistoryView(state: state)
    let start = Date(timeIntervalSince1970: 1_000)
    let task = TaskRecord(id: "3", title: "WhatsApp and send a hi message to Amma", state: "stopped",
                          started: start, ended: start.addingTimeInterval(18.5), mode: "drive",
                          notes: ["Task stopped: the action was not confirmed"])
    view.copyLog(task)
    let log = try #require(pasteboard.text)
    #expect(!log.isEmpty)
    #expect(pasteboard.writes == [log])
    #expect(log.contains("WhatsApp and send a hi message to Amma"))
    #expect(log.contains("Task stopped: the action was not confirmed"))
    #expect(log.contains("No actions ran."))
    #expect(state.toasts.current?.title == "Log copied")
}

private final class HistoryPasteboard: PasteboardWriting {
    var text: String?
    var writes: [String] = []
    var succeeds = true
    func write(_ text: String) -> Bool {
        self.text = text
        writes.append(text)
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
