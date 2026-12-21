import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// RASH-41 D1: an app launched while the Mac is locked or asleep failed to
/// start capture and never retried after unlock, leaving zero frames, an
/// empty readiness `problems` list and a misleading Screen Recording error.
/// These tests drive the real capture recovery paths without ScreenCaptureKit.
@MainActor
@Suite(.serialized) struct CaptureUnlockTests {
    final class Box: @unchecked Sendable {
        private let lock = NSLock()
        private var _locked: Bool
        private var _asleep = false
        private var _hasDisplay = true
        private var _canRecord = true
        private var _failStarts: Bool
        private var _failCode: Int
        private var _attempts = 0
        private var _started: [ScreenCapturer] = []
        private var _delay: UInt64 = 0

        init(locked: Bool = true, failStarts: Bool = true, failCode: Int = 1) {
            _locked = locked
            _failStarts = failStarts
            _failCode = failCode
        }

        func setLocked(_ v: Bool) { lock.withLock { _locked = v } }
        func setAsleep(_ v: Bool) { lock.withLock { _asleep = v } }
        func setFailStarts(_ v: Bool) { lock.withLock { _failStarts = v } }
        func setDelay(_ ns: UInt64) { lock.withLock { _delay = ns } }
        var attempts: Int { lock.withLock { _attempts } }
        var started: [ScreenCapturer] { lock.withLock { _started } }

        func screenState() -> InputReadiness.ScreenState {
            lock.withLock {
                InputReadiness.ScreenState(isLocked: _locked, isAsleep: _asleep, hasDisplay: _hasDisplay, canRecord: _canRecord)
            }
        }

        func attempt(_ c: ScreenCapturer) async throws {
            let (fail, code, delay) = lock.withLock { () -> (Bool, Int, UInt64) in
                _attempts += 1
                _started.append(c)
                return (_failStarts, _failCode, _delay)
            }
            if delay > 0 { try? await Task.sleep(nanoseconds: delay) }
            if fail { throw NSError(domain: "Rashy", code: code, userInfo: [NSLocalizedDescriptionKey: "no display to capture"]) }
        }
    }

    static let area = DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 100, heightPt: 50, scale: 1)

    func makeFrame(seq: UInt32 = 1) -> CapturedFrame {
        CapturedFrame(jpeg: Data([0xFF, 0xD8, 0xFF, 0xD9]), seq: seq, ts: 0, width: 100, height: 50,
                      display: Self.area, changedRect: [0, 0, 100, 50])
    }

    func makeSession(_ box: Box) -> ClientSession {
        var cfg = SessionConfig()
        cfg.inputTap = false
        let s = ClientSession(config: cfg)
        s.screenState = { box.screenState() }
        s.captureStarter = { try await box.attempt($0) }
        return s
    }

    func waitUntil(_ timeout: TimeInterval = 10, _ condition: @escaping () -> Bool) async -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if condition() { return true }
            try? await Task.sleep(nanoseconds: 10_000_000)
        }
        return condition()
    }

    @Test func lockedLaunchRetriesOnUnlockAndFramesFlow() async {
        let box = Box(locked: true)
        let s = makeSession(box)
        var errors: [ErrorEvent] = []
        s.events.error = { errors.append($0) }
        s.startCapture()
        #expect(s.capturing && s.capturer != nil)
        #expect(await waitUntil { !s.capturing && s.captureStartFailure && box.attempts == 1 })
        #expect(s.captureIssue() == .screenLocked)
        #expect(errors.isEmpty, "no misleading reconnect card while the screen is simply locked")
        #expect(!s.captureWorkspaceObservers.isEmpty && !s.captureDistributedObservers.isEmpty)
        let first = s.capturer!

        // No screen pixels are accepted or sent while locked.
        first.onFrame(makeFrame())
        try? await Task.sleep(nanoseconds: 40_000_000)
        #expect(s.lastScreenFrameAt == nil)

        // A wake event while still locked does not start capture.
        s.captureSystemRecovered(reason: "wake")
        try? await Task.sleep(nanoseconds: 40_000_000)
        #expect(box.attempts == 1 && !s.capturing)

        // Unlock: the notification starts capture again without a relaunch.
        box.setLocked(false)
        box.setFailStarts(false)
        s.captureSystemRecovered(reason: "unlock")
        #expect(await waitUntil { box.attempts == 2 && s.capturing && !s.captureStarting && !s.captureStartFailure })
        #expect(first.stopped)
        #expect(s.capturer != nil && s.capturer !== first)
        #expect(s.captureIssue() == nil)

        // A real frame from the recovered capture reaches the brain.
        let task = s.connection.session.webSocketTask(with: s.config.brainURL)
        s.connection.urlSession(s.connection.session, webSocketTask: task, didOpenWithProtocol: nil)
        var sent: [Envelope] = []
        s.connection.sentTap = { sent.append($0) }
        s.capturer?.onFrame(makeFrame(seq: 7))
        #expect(await waitUntil { s.lastScreenFrameAt != nil })
        #expect(await waitUntil { s.connection.sentFrames == 1 && sent.contains { $0.type == EventType.mediaFrameMeta } })
        #expect(s.captureIssue() == nil)
        task.cancel(with: .goingAway, reason: nil)
        s.close()
    }

    @Test func pollRecoversAfterUnlockEvenWithoutANotification() async {
        let box = Box(locked: true)
        let s = makeSession(box)
        s.startCapture()
        #expect(await waitUntil { !s.capturing && box.attempts == 1 })
        s.captureRecoveryTick()
        try? await Task.sleep(nanoseconds: 40_000_000)
        #expect(box.attempts == 1 && !s.capturing, "still locked: the poll must not start capture")
        box.setLocked(false)
        box.setFailStarts(false)
        s.captureRecoveryTick()
        #expect(await waitUntil { box.attempts == 2 && s.capturing && !s.captureStarting })
        #expect(s.captureIssue() == nil)
        s.close()
    }

    @Test func pollRestartsARunningCaptureThatStalledThroughSleep() async {
        let box = Box(locked: true, failStarts: false)
        let s = makeSession(box)
        s.startCapture()
        #expect(await waitUntil { s.capturing && !s.captureStarting && box.attempts == 1 })
        let first = s.capturer!
        s.captureStartedAt = Date().addingTimeInterval(-10)  // started long before the Mac slept
        box.setLocked(false)
        s.captureRecoveryTick()
        #expect(await waitUntil { box.attempts == 2 && s.capturer !== first && s.capturing })
        #expect(first.stopped)
        #expect(s.captureIssue() == nil)
        s.close()
    }

    @Test func wakeGraceRestartsAStalledStreamOnceAndIsIdempotent() async {
        let box = Box(locked: true, failStarts: false)
        let s = makeSession(box)
        s.captureResumeDelay = 0.05
        s.startCapture()
        #expect(await waitUntil { s.capturing && !s.captureStarting && box.attempts == 1 })
        let first = s.capturer!
        box.setLocked(false)
        s.captureSystemRecovered(reason: "unlock")
        s.captureSystemRecovered(reason: "unlock")  // coalesces with the pending check
        #expect(await waitUntil { box.attempts == 2 && s.capturer !== first })
        #expect(first.stopped)
        try? await Task.sleep(nanoseconds: 150_000_000)
        #expect(box.attempts == 2, "no duplicate stream is started")
        #expect(s.captureIssue() == nil)
        s.close()
    }

    @Test func captureStartFailureIsReportedAndRetriedOnWake() async {
        let box = Box(locked: false, failStarts: true, failCode: 9)
        let s = makeSession(box)
        var errors: [ErrorEvent] = []
        s.events.error = { errors.append($0) }
        var issues: [InputReadiness.CaptureIssue?] = []
        s.events.capture = { issues.append($0) }
        var sent: [Envelope] = []
        s.connection.sentTap = { sent.append($0) }
        s.startCapture()
        #expect(await waitUntil { !s.capturing && s.captureStartFailure && box.attempts == 1 })
        #expect(s.captureIssue() == .captureStartFailed)
        #expect(errors.map(\.code) == ["capture_start"])
        s.publishState(force: true)
        #expect(issues == [.captureStartFailed])
        let failedState = sent.last { $0.type == EventType.clientState }
        guard case .object(let o) = failedState?.data else { Issue.record("no client.state"); return }
        #expect(o["frames_unavailable"] == .string("capture_start_failed"))

        box.setFailStarts(false)
        s.captureSystemRecovered(reason: "wake")
        #expect(await waitUntil { box.attempts == 2 && s.capturing && !s.captureStartFailure && !s.captureStarting })
        #expect(s.captureIssue() == nil)
        s.publishState(force: true)
        #expect(issues == [.captureStartFailed, nil])
        let flowing = sent.last { $0.type == EventType.clientState }
        guard case .object(let after) = flowing?.data else { Issue.record("no client.state"); return }
        #expect(after["frames_unavailable"] == nil)
        s.close()
    }

    @Test func closeCancelsRetryWatchObserversAndLateNotifications() async {
        let box = Box(locked: true)
        let s = makeSession(box)
        s.startCapture()
        #expect(await waitUntil { !s.capturing && s.captureRetryTimer != nil })
        #expect(!s.captureWorkspaceObservers.isEmpty && !s.captureDistributedObservers.isEmpty)
        let first = s.capturer!
        s.close()
        #expect(s.captureRetryTimer == nil)
        #expect(s.captureWorkspaceObservers.isEmpty && s.captureDistributedObservers.isEmpty)
        #expect(first.stopped)
        box.setLocked(false)
        box.setFailStarts(false)
        s.captureSystemRecovered(reason: "unlock")
        try? await Task.sleep(nanoseconds: 40_000_000)
        #expect(box.attempts == 1, "a closed session never starts capture again")
    }
}
