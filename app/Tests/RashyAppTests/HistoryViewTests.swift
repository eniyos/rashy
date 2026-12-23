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
    var task = TaskRecord(id: "1", title: "Draft notes", state: "done", started: .now, mode: "drive")
    task.steps = [Step(id: "s", line: "done", text: "Done", status: .done)]
    view.copyLog(task)
    let log = try #require(pasteboard.text)
    #expect(log.contains("Draft notes"))
    #expect(log.contains("Done · Drive · 1 actions · 0.0 s"))
    #expect(log.contains("done\t0.00 s"))
    #expect(pasteboard.writes == [log])
    let toast = try #require(state.toasts.current)
    #expect(toast.title == "Log copied")
    state.toasts.dismiss(toast.id)
    pasteboard.succeeds = false
    view.copyLog(task)
    #expect(state.toasts.current?.title == "Could not copy the log")
}

@Test func historyDryRunWithStepsReadsAsDryRunAndKeepsNotesAndRows() {
    let start = Date(timeIntervalSince1970: 1_000)
    var task = TaskRecord(id: "4", title: "Find the Kitehouse invoice in Mail", state: "stopped",
                          started: start, ended: start.addingTimeInterval(35.4), mode: "dry-run",
                          notes: ["Dry-run: nothing was clicked or typed."])
    task.steps = (1...5).map { i in
        Step(id: "s\(i)", line: "click 100 \(i * 10)", text: "Clicked", status: .done,
             see: 120, send: 30, think: 900, act: 200, app: 40, check: 60)
    }
    let log = HistoryView.logText(for: task)
    let lines = log.components(separatedBy: "\n")
    #expect(lines[0] == "Find the Kitehouse invoice in Mail")
    #expect(lines[1] == "Dry run · 5 actions · 35.4 s")
    #expect(log.contains("Dry-run: nothing was clicked or typed."))
    #expect(log.contains("click 100 10\t1.35 s"))
    #expect(!log.contains("Stopped"))
}

@Test func historyDryRunWithNoActionsReadsAsDryRunNotAFailure() {
    let start = Date(timeIntervalSince1970: 1_000)
    let task = TaskRecord(id: "5", title: "Scroll down", state: "stopped",
                          started: start, ended: start.addingTimeInterval(18.5), mode: "dry-run",
                          notes: ["Dry-run: nothing was clicked or typed."])
    let log = HistoryView.logText(for: task)
    #expect(log.contains("Dry run · 0 actions · 18.5 s"))
    #expect(log.contains("Dry-run: nothing was clicked or typed."))
    #expect(log.contains("No actions ran."))
    #expect(!log.contains("Stopped"))
    #expect(!log.contains("Failed"))
}

@Test func historyDryRunBadgeAndStateLabelIgnoreTheTaskState() {
    let start = Date(timeIntervalSince1970: 1_000)
    for state in ["done", "stopped", "failed", "error", "active", "queued"] {
        let task = TaskRecord(id: state, title: "Scroll down", state: state, started: start,
                              ended: start.addingTimeInterval(18.5), mode: "dry-run")
        #expect(HistoryView.stateLabel(task) == "Dry run", "\(state)")
        let badge = HistoryView.badge(for: task)
        #expect(badge.title == "Dry run" && badge.variant == .outline, "\(state)")
    }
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
    let unrelated = TaskRecord(id: "1", title: "Shopping", state: "done", started: date, mode: "dry-run")
    let matching = TaskRecord(id: "2", title: "Draft notes", state: "done", started: date, mode: "dry-run")

    #expect(HistoryView.detailTask(from: [unrelated, matching], matching: "NOTES", selection: unrelated.id)?.id == matching.id)
    #expect(HistoryView.detailTask(from: [unrelated], matching: "notes", selection: unrelated.id) == nil)
    #expect(HistoryView.detailTask(from: [unrelated, matching], matching: "", selection: unrelated.id)?.id == unrelated.id)
}

@Test func historySearchIgnoresLeadingAndTrailingWhitespace() {
    let date = Date(timeIntervalSince1970: 0)
    let unrelated = TaskRecord(id: "1", title: "Shopping", state: "done", started: date, mode: "dry-run")
    let matching = TaskRecord(id: "2", title: "Draft notes", state: "done", started: date, mode: "dry-run")
    let tasks = [unrelated, matching]

    #expect(HistoryView.filter(tasks, matching: "  draft notes\n") == [matching])
    #expect(HistoryView.detailTask(from: tasks, matching: "\t \n", selection: unrelated.id)?.id == unrelated.id)
    #expect(HistoryView.filter(tasks, matching: "draft  notes").isEmpty)
}
