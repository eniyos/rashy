import CoreVideo
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// The app detects why it has no screen frames (locked screen, sleeping
/// display, no display, Screen Recording off, capture stalled), reports it to
/// the brain and never sends screen content while the Mac is locked.
@Suite struct LockedScreenTests {
    static let area = SecureFieldMaskTests.area

    final class Box: @unchecked Sendable {
        var frames: [CapturedFrame] = []
        var asked = 0
    }

    func session(locked: Bool = false, asleep: Bool = false, display: Bool = true, permitted: Bool = true,
                 startedAgo: TimeInterval = 0) -> ClientSession {
        var cfg = SessionConfig()
        cfg.inputTap = false
        let s = ClientSession(config: cfg)
        s.captureStartedAt = Date().addingTimeInterval(-startedAgo)
        s.screenState = {
            InputReadiness.ScreenState(isLocked: locked, isAsleep: asleep, hasDisplay: display, canRecord: permitted)
        }
        return s
    }

    @Test func lockedScreenIsNamedEvenAfterFramesOrAFieldHold() {
        let s = session(locked: true, startedAgo: 10)
        s.noteScreenFrame()
        #expect(s.captureIssue() == .screenLocked)
        s.framesHeld = (.noBounds, 1.0)
        #expect(s.captureIssue() == .screenLocked)
    }

    @Test func displayAndPermissionIssuesAreNamed() {
        #expect(session(asleep: true, startedAgo: 10).captureIssue() == .displayAsleep)
        #expect(session(display: false, startedAgo: 10).captureIssue() == .noDisplay)
        #expect(session(permitted: false, startedAgo: 10).captureIssue() == .screenRecording)
        // A frame proves capture works even when the preflight says no.
        let falseNegative = session(permitted: false, startedAgo: 10)
        falseNegative.noteScreenFrame()
        #expect(falseNegative.captureIssue() == nil)
    }

    @Test func stalledCaptureIsReportedAfterTheGraceNotWhileFramesFlow() {
        #expect(session(startedAgo: 10).captureIssue() == .framesMissing)
        #expect(session(startedAgo: 1).captureIssue() == nil)
        let flowing = session(startedAgo: 10)
        flowing.noteScreenFrame()
        #expect(flowing.captureIssue() == nil)
        let stopped = session(startedAgo: 10)
        stopped.noteScreenFrame(at: Date().addingTimeInterval(-10))
        #expect(stopped.captureIssue() == .framesMissing)
    }

    @Test func captureNotExpectedOrAFailedStartHasNoGenericIssue() {
        var noCapture = SessionConfig()
        noCapture.captureEnabled = false
        let off = ClientSession(config: noCapture)
        off.captureStartedAt = Date().addingTimeInterval(-10)
        off.screenState = { InputReadiness.ScreenState(isLocked: true) }
        #expect(off.captureIssue() == nil)

        let neverStarted = session(locked: true)
        neverStarted.captureStartedAt = nil
        #expect(neverStarted.captureIssue() == nil)

        let failed = session(startedAgo: 10)
        failed.captureStartFailure = true
        // A capture that failed to start is reported, never swallowed as all-clear.
        #expect(failed.captureIssue() == .captureStartFailed)
        failed.screenState = { InputReadiness.ScreenState(isLocked: true) }
        #expect(failed.captureIssue() == .screenLocked)  // the lock still explains it

        let denied = session(startedAgo: 10)
        denied.captureDenied = true
        #expect(denied.captureIssue() == .screenRecording)
    }

    @Test func publishStateSendsAndClearsFramesUnavailable() {
        let s = session(locked: true, startedAgo: 10)
        var sent: [Envelope] = []
        s.connection.sentTap = { sent.append($0) }
        var issues: [InputReadiness.CaptureIssue?] = []
        s.events.capture = { issues.append($0) }
        s.publishState(force: true)
        let locked = sent.last { $0.type == EventType.clientState }
        guard case .object(let lockedData) = locked?.data else { Issue.record("no client.state"); return }
        #expect(lockedData["frames_unavailable"] == .string("screen_locked"))
        #expect(issues == [.screenLocked])

        // Unlock and deliver a frame: the reason clears in client.state.
        s.screenState = { InputReadiness.ScreenState() }
        s.noteScreenFrame()
        s.publishState(force: true)
        let flowing = sent.last { $0.type == EventType.clientState }
        guard case .object(let flowingData) = flowing?.data else { Issue.record("no client.state"); return }
        #expect(flowingData["frames_unavailable"] == nil)
        #expect(issues == [.screenLocked, nil])
    }

    @Test func lockSuppressesAPasswordFieldHoldFromBeforeTheLock() {
        let s = session(locked: true, startedAgo: 10)
        s.framesHeld = (.noBounds, 1.0)
        var sent: [Envelope] = []
        s.connection.sentTap = { sent.append($0) }
        s.publishState(force: true)
        let state = sent.last { $0.type == EventType.clientState }
        guard case .object(let o) = state?.data else { Issue.record("no client.state"); return }
        #expect(o["frames_unavailable"] == .string("screen_locked"))
        #expect(o["frames_held"] == nil)
        #expect(o["frames_held_since"] == nil)
    }

    @Test func capturerDropsFramesAndSnapshotsWhileLocked() throws {
        let box = Box()
        let capture = ScreenCapturer(options: CaptureOptions(), clock: SessionClock()) { box.frames.append($0) }
        capture.display = Self.area
        capture.fullDisplay = Self.area
        capture.secureFields = { _ in .mask([]) }
        capture.isLocked = { true }
        let pb = try SecureFieldMaskTests.white()
        let now = capture.clock.now()
        capture.lastCallback = now - 1.5
        capture.lastSent = now - 1.5
        capture.snapshot = { _, done in box.asked += 1; done(pb) }
        capture.emit(pb, width: 160, height: 120, changed: [], area: Self.area)
        capture.quietTick()
        capture.queue.sync {}
        #expect(box.frames.isEmpty && box.asked == 0)

        capture.isLocked = { false }
        capture.quietTick()
        capture.queue.sync {}
        #expect(box.asked == 1 && box.frames.count == 1)
    }

    @Test func newCapturerUsesTheSessionScreenState() {
        let locked = session(locked: true, startedAgo: 1)
        #expect(locked.newCapturer().isLocked())
        let open = session(locked: false, startedAgo: 1)
        #expect(!open.newCapturer().isLocked())
    }

    @Test func systemProbeReadsTheLockFlag() {
        #expect(InputReadiness.ScreenState.sessionLocked(NSNumber(value: 1)))
        #expect(!InputReadiness.ScreenState.sessionLocked(NSNumber(value: 0)))
        #expect(InputReadiness.ScreenState.sessionLocked(true))
        #expect(!InputReadiness.ScreenState.sessionLocked(nil))
    }
}
