import Foundation
import RashyClient
import RashyCore
import Testing
@testable import RashyApp

/// Turning Drive on is the one moment the app asks macOS for post-event
/// access. A grant already in place is not prompted again.
@MainActor @Test func turningDriveOnAsksOnceAndKeepsTheStatus() {
    let suite = "\(Identity.bundleID).drive-post-event-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store)
    var allowed = false
    var requests = 0
    s.canPostEvents = { allowed }
    s.requestPostEvents = { requests += 1; allowed = true; return true }
    s.refreshPostEventAccess()
    #expect(!s.postEventAccess)

    s.driveConsent = true
    #expect(requests == 1)
    #expect(s.postEventAccess)

    s.driveConsent = false
    s.driveConsent = true
    #expect(requests == 1, "a grant already in place is not prompted again")
}

/// A refused prompt leaves Drive switched on but waiting: Settings shows the
/// page and the relaunch, and turning it on again asks once more.
@MainActor @Test func aRefusedRequestLeavesDriveWaitingForTheGrant() {
    let suite = "\(Identity.bundleID).drive-post-event-refused-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store)
    var requests = 0
    s.canPostEvents = { false }
    s.requestPostEvents = { requests += 1; return false }
    s.refreshPostEventAccess()

    s.driveConsent = true
    #expect(requests == 1 && !s.postEventAccess && s.driveConsent)

    s.driveConsent = false
    s.driveConsent = true
    #expect(requests == 2)
}

/// A session refused before it opened does not retry, so the popover shows
/// the refusal instead of a stale "Starting the brain" note.
@MainActor @Test func aRefusedDriveSessionShowsTheReasonInThePopover() {
    let suite = "\(Identity.bundleID).drive-post-event-popover-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store)
    let session = ClientSession(config: SessionConfig())
    s.brainNote = "Starting the brain"
    s.session = session
    s.wire(session)

    let why = PostEventAccess.refusal()
    session.events.disconnected(why)
    #expect(s.status == .unreachable(why))
    #expect(s.brainNote == why)
}
