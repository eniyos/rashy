import Foundation
import RashyClient
import RashyCore
import Testing
@testable import RashyApp

/// Submitting an ask closes the command box so it cannot cover the app Rashy
/// acts on (a floating box on notched Macs sat over the target's fields and
/// took its clicks). The answer or problem opens it again once no task runs.
@MainActor
private func commandBoxState() -> (AppState, () -> Void) {
    KeychainStore.service = "\(Identity.bundleID).command-box-tests"
    let suite = "\(Identity.bundleID).command-box-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let memory = FileManager.default.temporaryDirectory
        .appendingPathComponent("rashy-command-box-\(UUID().uuidString)")
    let s = AppState(store: store, memory: MemoryStore(directory: memory))
    s.companion.memoryEnabled = false
    s.keyIsSaved = { _ in true }
    s.provider = "OpenAI"
    s.model = "gpt-6-luna"
    s.captureMode = .screen
    s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
    s.startAudioWatch = { _ in { } }
    s.readPermissions = { .init(screenRecording: true, accessibility: true, microphone: .allowed) }
    s.recordReadiness = { _ in }
    s.session = ClientSession(config: SessionConfig())
    s.status = .connected
    return (s, {
        store.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: memory)
    })
}

@MainActor
@Test func submittingFromTheBoxDismissesItAndClearsTheDraft() {
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    var dismissed = 0, reopened = 0
    s.dismissCommandBox = { dismissed += 1; return true }
    s.reopenCommandBox = { reopened += 1 }
    s.draft = "open SafeChat and message Amma"
    s.ask(s.draft)
    #expect(dismissed == 1)
    #expect(s.draft.isEmpty)
    #expect(reopened == 0)
}

@MainActor
@Test func aBlockedRequestKeepsTheBoxOpen() {
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    s.readPermissions = { .init(screenRecording: false, accessibility: true, microphone: .allowed) }
    var dismissed = 0
    s.dismissCommandBox = { dismissed += 1; return true }
    s.draft = "open the Downloads folder"
    s.ask(s.draft)
    #expect(dismissed == 0)
    #expect(s.draft == "open the Downloads folder", "the draft stays so it can be sent once fixed")
    #expect(s.answerIsProblem)
}

@MainActor
@Test func theAnswerReopensTheBoxOnlyAfterTheTaskEnds() {
    let before = HistoryStore.enabled
    HistoryStore.enabled = false
    defer { HistoryStore.enabled = before }
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    var reopened = 0
    s.dismissCommandBox = { true }
    s.reopenCommandBox = { reopened += 1 }
    s.ask("open SafeChat and message Amma")
    s.taskUpdated(TaskUpdated(taskID: "1", state: "active", title: "Message Amma", origin: "user"))
    s.showAnswer("Sent Amma the message and closed SafeChat.")
    #expect(reopened == 0, "the box stays clear while Rashy acts")
    s.taskUpdated(TaskUpdated(taskID: "1", state: "done", title: "Message Amma", origin: "user"))
    #expect(reopened == 1)
    // The box is open again: a later answer does not open it a second time.
    s.showAnswer("Another answer")
    #expect(reopened == 1)
}

@MainActor
@Test func aProblemReopensTheBoxWhenNoTaskIsRunning() {
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    var reopened = 0
    s.dismissCommandBox = { true }
    s.reopenCommandBox = { reopened += 1 }
    s.ask("open SafeChat")
    s.showProblem("SafeChat did not open.")
    #expect(s.answerIsProblem && s.answer == "SafeChat did not open.")
    #expect(reopened == 1)
}

@MainActor
@Test func aBoxOpenedManuallyIsNotReopenedByALaterAnswer() {
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    var reopened = 0
    s.dismissCommandBox = { true }
    s.reopenCommandBox = { reopened += 1 }
    s.ask("open SafeChat")
    s.commandBoxShown()  // the user opened the box again during the run
    s.showAnswer("Done.")
    #expect(reopened == 0)
}

@MainActor
@Test func aRequestThatDidNotCloseTheBoxNeverReopensIt() {
    let (s, cleanup) = commandBoxState()
    defer { cleanup() }
    var reopened = 0
    s.dismissCommandBox = { false }  // e.g. History's "Replay in Dry-run": no box was open
    s.reopenCommandBox = { reopened += 1 }
    s.ask("scroll down", replay: true)
    s.showAnswer("Scrolled.")
    #expect(reopened == 0)
}
