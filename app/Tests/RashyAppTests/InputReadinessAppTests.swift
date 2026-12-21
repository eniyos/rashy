import Foundation
@testable import RashyClient
import RashyCore
import Testing
@testable import RashyApp

/// A request made while Rashy.app lacks a grant is not queued or sent: the
/// answer card names the missing grant, and the status for `rashy-client doctor` is
/// recorded either way.
private final class CountingMic: MicrophoneStreaming {
    var onChunk: ((Data) -> Void)?
    var onLevel: ((Double) -> Void)?
    var deviceID: UInt32?
    private(set) var starts = 0
    func start() throws { starts += 1 }
    func stop() {}
}

@MainActor
private func readinessState(_ p: InputReadiness.Permissions, mic: CountingMic = CountingMic())
    -> (AppState, () -> [InputReadiness.Status]) {
    KeychainStore.service = "\(Identity.bundleID).input-readiness-tests"
    let suite = "\(Identity.bundleID).input-readiness-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store, mic: mic)
    s.keyIsSaved = { _ in false }
    s.provider = "OpenAI"
    s.model = "gpt-6-luna"
    s.captureMode = .screen
    s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
    s.startAudioWatch = { _ in { } }
    s.readPermissions = { p }
    var recorded: [InputReadiness.Status] = []
    s.recordReadiness = { recorded.append($0) }
    s.session = ClientSession(config: SessionConfig())
    s.status = .connected
    return (s, { recorded })
}

@MainActor @Test func typedRequestWithoutScreenRecordingIsNotSentAndSaysWhatToTurnOn() {
    let (s, recorded) = readinessState(.init(screenRecording: false, accessibility: true, microphone: .allowed))
    s.draft = "open the Downloads folder"
    s.ask("open the Downloads folder")
    #expect(s.pendingText.isEmpty)
    #expect(s.answerIsProblem)
    #expect(s.answer?.contains("Screen Recording is off for Rashy") == true)
    #expect(s.draft == "open the Downloads folder", "the request can be sent again once it is fixed")
    let status = recorded().last
    #expect(status?.problems == ["screen-recording", "model-key"])
    #expect(status?.provider == "OpenAI")
}

/// The preflight said no, but this session's capture delivered a frame a
/// moment ago: Screen Recording works, so the request goes out.
@MainActor @Test func aPreflightFalseNegativeDoesNotStopARequestWhileFramesArrive() {
    let (s, recorded) = readinessState(.init(screenRecording: false, accessibility: true, microphone: .allowed))
    s.session?.noteScreenFrame()
    s.draft = "scroll down"
    s.ask("scroll down")
    #expect(!s.answerIsProblem)
    #expect(s.answer == nil)
    #expect(s.draft.isEmpty, "sent at once")
    let status = recorded().last
    #expect(status?.screenRecording == false)
    #expect(status?.screenFramesSeen == true)
    #expect(status?.problems == ["model-key"])
}

@MainActor @Test func anOldFrameIsNoProofOfScreenRecording() {
    let (s, _) = readinessState(.init(screenRecording: false, accessibility: true, microphone: .allowed))
    s.session?.noteScreenFrame(at: Date().addingTimeInterval(-60))
    s.ask("scroll down")
    #expect(s.pendingText.isEmpty)
    #expect(s.answer?.contains("Screen Recording is off for Rashy") == true)
}

@MainActor @Test func typedRequestWithoutAccessibilityIsNotSent() {
    let (s, _) = readinessState(.init(screenRecording: true, accessibility: false, microphone: .denied))
    s.ask("scroll down")
    #expect(s.pendingText.isEmpty)
    #expect(s.answer?.contains("is off for Rashy, so no screen is sent") == true)
}

@MainActor @Test func talkShortcutWithTheMicrophoneOffDoesNotShowListening() {
    let mic = CountingMic()
    let (s, recorded) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .denied), mic: mic)
    s.startListening()
    #expect(mic.starts == 0)
    #expect(!s.listening)
    #expect(s.answer?.contains("the microphone is off for Rashy") == true)
    #expect(recorded().last?.microphone == .denied)
}

@MainActor @Test func typingStillWorksWithTheMicrophoneOff() {
    let (s, _) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .denied))
    s.draft = "scroll down"
    s.ask("scroll down")  // the session is up: sent at once
    #expect(s.draft.isEmpty)
    #expect(!s.answerIsProblem)
    #expect(s.answer == nil)
}

@MainActor @Test func selfTestSessionsAreNeverStopped() {
    let (s, recorded) = readinessState(.init(screenRecording: false, accessibility: false, microphone: .denied))
    s.quietSessions = true
    #expect(s.checkReadiness(for: .typed) == nil)
    #expect(recorded().count == 1)
}

@MainActor @Test func lockedScreenBlocksRequestsAndReadinessRecoversWithFrames() {
    let (s, recorded) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .allowed))
    let session = s.session!
    // Capture started and is delivering nothing because the Mac is locked.
    session.captureStartedAt = Date().addingTimeInterval(-10)
    session.screenState = { InputReadiness.ScreenState(isLocked: true) }
    s.refreshReadiness()
    let locked = recorded().last
    #expect(locked?.screenRecording == true)
    #expect(locked?.screenFramesSeen == false)
    #expect(locked?.captureIssue == .screenLocked)
    #expect(locked?.problems == ["screen-locked", "model-key"])
    #expect(locked?.screenRecording == true, "the Screen Recording grant is still granted")

    // A typed request while locked is not sent; the answer names the lock screen.
    s.draft = "scroll down"
    s.ask("scroll down")
    #expect(s.pendingText.isEmpty)
    #expect(s.answerIsProblem)
    #expect(s.answer?.contains("your Mac's screen is locked") == true)
    #expect(s.answer?.contains("Screen Recording is off") != true)

    // Unlock and deliver a frame: the problem clears and capture is live again.
    session.screenState = { InputReadiness.ScreenState() }
    session.noteScreenFrame()
    s.refreshReadiness()
    let flowing = recorded().last
    #expect(flowing?.captureIssue == nil)
    #expect(flowing?.screenFramesSeen == true)
    #expect(flowing?.problems == ["model-key"])

    // Frames stop again with the screen awake: no-screen-frames guidance.
    session.noteScreenFrame(at: Date().addingTimeInterval(-60))
    s.refreshReadiness()
    let stalled = recorded().last
    #expect(stalled?.captureIssue == .framesMissing)
    #expect(stalled?.screenFramesSeen == false)
    #expect(stalled?.problems == ["no-screen-frames", "model-key"])
}

@MainActor @Test func readinessRefreshWritesOnlyOnChangeOrEveryThirtySeconds() {
    let (s, recorded) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .allowed))
    let t0 = Date()
    s.refreshReadiness(now: t0)
    #expect(recorded().count == 1)
    s.refreshReadiness(now: t0.addingTimeInterval(5))
    #expect(recorded().count == 1)  // identical facts: no write
    s.refreshReadiness(now: t0.addingTimeInterval(31))
    #expect(recorded().count == 2)  // heartbeat keeps checked_at fresh
    #expect(recorded().last?.checkedAt == ISO8601DateFormatter().string(from: t0.addingTimeInterval(31)))
}

@MainActor @Test func aCaptureStartFailureIsReportedInsteadOfAllClear() {
    let (s, recorded) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .allowed))
    let session = s.session!
    session.captureStartedAt = Date().addingTimeInterval(-10)
    session.screenState = { InputReadiness.ScreenState() }
    session.captureStartFailure = true
    s.refreshReadiness()
    let failed = recorded().last
    #expect(failed?.screenRecording == true)
    #expect(failed?.screenFramesSeen == false)
    #expect(failed?.captureIssue == .captureStartFailed)
    #expect(failed?.problems == ["capture-start-failed", "model-key"])

    // The failure clears when a real frame finally arrives.
    session.noteScreenFrame()
    s.refreshReadiness()
    let flowing = recorded().last
    #expect(flowing?.captureIssue == nil)
    #expect(flowing?.screenFramesSeen == true)
    #expect(flowing?.problems == ["model-key"])
}

@MainActor @Test func captureHealthChangesRefreshReadinessThroughTheSessionEvents() {
    let (s, recorded) = readinessState(.init(screenRecording: true, accessibility: true, microphone: .allowed))
    let session = s.session!
    s.readinessWatchActive = true
    s.wire(session)
    session.captureStartedAt = Date().addingTimeInterval(-10)
    session.screenState = { InputReadiness.ScreenState(isLocked: true) }
    session.publishState(force: true)
    #expect(recorded().last?.captureIssue == .screenLocked)
    #expect(recorded().last?.problems == ["screen-locked", "model-key"])

    session.screenState = { InputReadiness.ScreenState() }
    session.noteScreenFrame()
    session.publishState(force: true)
    #expect(recorded().last?.captureIssue == nil)
    #expect(recorded().last?.screenFramesSeen == true)
}
