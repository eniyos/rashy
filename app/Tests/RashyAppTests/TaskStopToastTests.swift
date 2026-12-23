import Foundation
import RashyCore
import Testing
@testable import RashyApp

@MainActor
private func stopToastState() -> (AppState, () -> Void) {
    let before = HistoryStore.enabled
    HistoryStore.enabled = false
    let state = onboardingState()
    state.tasks = []
    state.brainSession = "s_stop"
    return (state, { HistoryStore.enabled = before })
}

@MainActor
@Test func aStoppedTaskShowsItsNoteAsAToast() {
    let (s, cleanup) = stopToastState()
    defer { cleanup() }
    s.taskUpdated(TaskUpdated(taskID: "1", state: "active", title: "Message Amma", origin: "user"))
    #expect(s.toasts.current == nil)
    s.taskUpdated(TaskUpdated(taskID: "1", state: "stopped", title: "Message Amma",
                              notes: ["Stopped: you used the mouse or keyboard."], origin: "user"))
    #expect(s.toasts.current?.title == "Stopped: you used the mouse or keyboard.")
}

@MainActor
@Test func aFailedTaskShowsItsNoteAsAToast() {
    let (s, cleanup) = stopToastState()
    defer { cleanup() }
    s.taskUpdated(TaskUpdated(taskID: "1", state: "failed", title: "Message Amma",
                              notes: ["Task failed: the model timed out"], origin: "user"))
    #expect(s.toasts.current?.title == "Task failed: the model timed out")
}

@MainActor
@Test func aTaskStoppedWithNoNoteDoesNotToast() {
    let (s, cleanup) = stopToastState()
    defer { cleanup() }
    s.taskUpdated(TaskUpdated(taskID: "1", state: "stopped", title: "Message Amma", origin: "user"))
    #expect(s.toasts.current == nil)
}

@MainActor
@Test func theSameStoppedTaskNoteIsNotToastedTwice() {
    let (s, cleanup) = stopToastState()
    defer { cleanup() }
    let stopped = TaskUpdated(taskID: "1", state: "stopped", title: "Message Amma",
                              notes: ["Task stopped: the action was not confirmed"], origin: "user")
    s.taskUpdated(stopped)
    let first = s.toasts.current
    #expect(first?.title == "Task stopped: the action was not confirmed")
    if let first { s.toasts.dismiss(first.id) }
    s.taskUpdated(stopped)
    #expect(s.toasts.current == nil)
}

@MainActor
@Test func aDoneTaskNoteIsNotToastedButALaterStopNoteIs() {
    let (s, cleanup) = stopToastState()
    defer { cleanup() }
    s.taskUpdated(TaskUpdated(taskID: "1", state: "done", title: "Scroll down",
                              notes: ["Dry-run: nothing was clicked or typed."], origin: "user"))
    #expect(s.toasts.current == nil)
    s.taskUpdated(TaskUpdated(taskID: "2", state: "stopped", title: "Scroll down", origin: "user"))
    #expect(s.toasts.current == nil)
    s.taskUpdated(TaskUpdated(taskID: "2", state: "stopped", title: "Scroll down",
                              notes: ["Dry-run: nothing was clicked or typed."], origin: "user"))
    #expect(s.toasts.current?.title == "Dry-run: nothing was clicked or typed.")
}
