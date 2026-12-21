import Foundation
import Testing
@testable import RashyApp
@testable import RashyClient
@testable import RashyCore

private struct SpeechSeamMicFailure: Error {}

private final class SpeechSeamMic: MicrophoneStreaming {
    var onChunk: ((Data) -> Void)?
    var onLevel: ((Double) -> Void)?
    var deviceID: UInt32?
    var startError: Error?
    private(set) var starts = 0
    private(set) var stops = 0

    func start() throws {
        starts += 1
        if let startError { throw startError }
    }

    func stop() { stops += 1 }

    func emit(_ data: Data = Data([0, 0])) { onChunk?(data) }
}

private final class SpeechSeamStream: OnDeviceRecognition {
    var appended: [Data] = []
    var cancelled = false
    var finishes = 0

    func append(_ pcm: Data) { appended.append(pcm) }
    func finish() async throws -> String {
        finishes += 1
        return "open safari"
    }
    func cancel() { cancelled = true }
}

private final class SpeechSeamRecognizer: StreamingOnDeviceRecognizer {
    var streams: [SpeechSeamStream] = []
    var beginCalls = 0

    func supportsOnDevice(_ locale: Locale) -> Bool { true }
    func authorize() async -> Bool { true }
    func transcribe(_ pcm: Data, locale: Locale) async throws -> String { "from batch" }
    func beginStreaming(locale: Locale, onPartial: @escaping (String) -> Void) -> OnDeviceRecognition? {
        beginCalls += 1
        let stream = SpeechSeamStream()
        streams.append(stream)
        return stream
    }
}

@MainActor
private func seamState(mic: SpeechSeamMic = SpeechSeamMic(), choice: String = "apple") -> AppState {
    KeychainStore.service = "\(Identity.bundleID).appstate-speech-tests"
    let suite = "\(Identity.bundleID).appstate-speech-\(UUID().uuidString)"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store, mic: mic)
    s.keyIsSaved = { _ in false }
    s.chatgptSignIn = .chatgpt
    s.agentAccounts = [.codex: .signedIn, .claude: .missing, .antigravity: .missing]
    s.speechModel = ""
    s.provider = "OpenAI"
    s.model = "gpt-6-luna"
    s.captureMode = .screen
    s.voiceOn = true
    s.startAudioWatch = { _ in { } }
    s.readPermissions = { .init(screenRecording: true, accessibility: true, microphone: .allowed) }
    s.recordReadiness = { _ in }
    s.onboardingSpeechChoice = choice
    s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
    s.talkKeyState = { shortcut in
        .init(keyDown: true, modifiers: TalkKeyWatch(shortcut: shortcut).requiredFlags)
    }
    s.audioClock = { 100 }
    return s
}

@MainActor
private func seamSession(_ state: AppState, _ recognizer: SpeechSeamRecognizer = SpeechSeamRecognizer(),
                         appleOnly: Bool = true) -> ClientSession {
    var cfg = SessionConfig()
    cfg.transcribeBeforeSendingAudio = appleOnly
    cfg.onDeviceSpeech = recognizer
    cfg.inputTap = false
    cfg.captureEnabled = false
    let s = ClientSession(config: cfg, overlay: state.overlay)
    state.session = s
    state.status = .connected
    return s
}

// MARK: - Failed microphone start

@MainActor @Test func failedMicStartCancelsTheTalkItBegan() {
    let mic = SpeechSeamMic()
    mic.startError = SpeechSeamMicFailure()
    let state = seamState(mic: mic)
    let rec = SpeechSeamRecognizer()
    let session = seamSession(state, rec)

    state.startListening()

    #expect(mic.starts == 1)
    #expect(!state.listening)
    #expect(rec.beginCalls == 1)
    #expect(rec.streams.first?.cancelled == true, "the streaming recognition began by beginTalk is cancelled")
    #expect(session.talkGeneration == 2, "beginTalk then cancelTalk")
    #expect(state.overlay.model.state == .error)
    #expect(state.overlay.model.labelText == "Microphone unavailable")

    // A later release is ignored; the error stays.
    state.stopListening()
    #expect(state.overlay.model.labelText == "Microphone unavailable")
}

@MainActor @Test func failedMicStartLeavesAStoppedSessionStopped() {
    let mic = SpeechSeamMic()
    mic.startError = SpeechSeamMicFailure()
    let state = seamState(mic: mic)
    let session = seamSession(state, SpeechSeamRecognizer())
    session.userStop()
    #expect(session.stopped)

    state.startListening()

    #expect(!state.listening)
    #expect(session.stopped, "a microphone that failed to open never resumes a stopped session")
}

// MARK: - No session while the brain starts

@MainActor @Test func talkDoesNotOpenTheMicWhileTheBrainIsStillStarting() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    state.autoStartBrain = true
    state.brainURL = "ws://127.0.0.1:8765/v1/session"
    var finish: ((BrainProcess.Outcome) -> Void)?
    state.ensureBrain = { _, done in finish = done }
    state.session = nil
    state.status = .off

    state.startListening()

    #expect(finish != nil, "pressing talk starts the local brain")
    #expect(state.session == nil)
    #expect(mic.starts == 0, "no microphone while there is no session to receive its chunks")
    #expect(!state.listening)
    #expect(state.overlay.model.state == .error)
    #expect(state.overlay.model.labelText == "Starting the brain")
    #expect(state.overlay.model.labelText.count <= CompanionNotice.limit)

    finish?(.failed("The brain could not start."))
    #expect(mic.starts == 0 && !state.listening)
}

// MARK: - Lost key-up

@MainActor @Test func aLostTalkKeyReleaseStopsListening() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    _ = seamSession(state, SpeechSeamRecognizer(), appleOnly: false)
    var now: TimeInterval = 10
    state.audioClock = { now }
    var keys = TalkKeyWatch.State(keyDown: true,
                                  modifiers: TalkKeyWatch(shortcut: state.companion.talk).requiredFlags)
    state.talkKeyState = { _ in keys }

    state.startListening()
    #expect(state.listening && mic.starts == 1)

    // Before the first watch interval the key state is not read.
    now += 0.1
    keys = .init(keyDown: false, modifiers: 0)
    state.checkMicrophoneAudio()
    #expect(state.listening)

    now += 0.15
    state.checkMicrophoneAudio()
    #expect(!state.listening && mic.stops == 1)
    #expect(state.overlay.model.state == .thinking)
}

@MainActor @Test func aLostModifierReleaseStopsListening() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    _ = seamSession(state, SpeechSeamRecognizer(), appleOnly: false)
    var now: TimeInterval = 10
    state.audioClock = { now }
    var keys = TalkKeyWatch.State(keyDown: true,
                                  modifiers: TalkKeyWatch(shortcut: state.companion.talk).requiredFlags)
    state.talkKeyState = { _ in keys }

    state.startListening()
    now += 0.25
    keys = .init(keyDown: true, modifiers: 0)  // key still down, its modifier gone
    state.checkMicrophoneAudio()
    #expect(!state.listening && mic.stops == 1)
}

// MARK: - Cancelling a hold (shortcut rebinding / Stop)

@MainActor @Test func cancellingAHoldOnShortcutChangeStopsTheMicAndSendsNothing() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    let rec = SpeechSeamRecognizer()
    _ = seamSession(state, rec)

    state.startListening()
    #expect(state.listening && mic.starts == 1 && rec.streams.count == 1)

    state.cancelListening()
    #expect(!state.listening && mic.stops == 1)
    #expect(rec.streams.first?.cancelled == true)
    #expect(rec.streams.first?.finishes == 0, "a cancelled hold is never finalized or sent")
    #expect(state.overlay.model.state == .idle)

    // The key-up that was lost does nothing more.
    state.stopListening()
    #expect(mic.stops == 1)

    // The audio watchdog was stopped too.
    var now: TimeInterval = 100
    state.audioClock = { now }
    now += 20
    state.checkMicrophoneAudio()
    #expect(state.overlay.model.state == .idle)
}

@MainActor @Test func stopWhileHoldingTalkClosesTheMicAndCancelsTheTalk() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    let rec = SpeechSeamRecognizer()
    let session = seamSession(state, rec)

    state.startListening()
    #expect(state.listening && rec.streams.count == 1)

    state.stop()
    #expect(!state.listening && mic.stops == 1)
    #expect(rec.streams.first?.cancelled == true)
    #expect(session.stopped)
    #expect(state.overlay.model.state == .idle)
}

@MainActor @Test func reconnectingClosesAnActiveHoldInsteadOfStrandingTheMic() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic)
    _ = seamSession(state, SpeechSeamRecognizer())
    state.startListening()
    #expect(state.listening)

    state.autoStartBrain = true
    state.brainURL = "ws://127.0.0.1:8765/v1/session"
    state.ensureBrain = { _, _ in }  // the brain is starting
    state.connect()

    #expect(!state.listening && mic.stops == 1)
}

// MARK: - Apple-only speech and Live

@MainActor @Test func appleOnlySpeechSaysVoiceStaysOnThisMacBeforeTheBrainReports() {
    let state = seamState(choice: "apple")
    state.brainReportsVoiceLocal = nil
    #expect(state.appleOnlySpeech)

    let before = state.sendingText
    #expect(before.contains("your voice stays on this Mac"))
    #expect(!before.contains("voice and app text"))

    // Same wording once the brain confirms it over session.created.
    state.brainReportsVoiceLocal = true
    #expect(state.sendingText.contains("your voice stays on this Mac"))

    // Cloud speech keeps naming the voice as sent.
    state.onboardingSpeechChoice = "cloud"
    state.brainReportsVoiceLocal = false
    #expect(!state.appleOnlySpeech)
    let cloud = state.sendingText
    #expect(cloud.contains("voice and app text"))
    #expect(!cloud.contains("your voice stays on this Mac"))
}

@MainActor @Test func reconnectDoesNotStartLiveWhenSpeechIsAppleOnly() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic, choice: "apple")
    state.brainReportsVoiceLocal = false
    state.live = true
    state.consent = Disclosure.Consent(accepted: Set(state.recipients(includeLive: true)))
    let s = ClientSession(config: SessionConfig())
    state.session = s
    state.status = .connecting
    state.wire(s)

    s.events.connected(SessionCreated(session: "s-reconnect"))

    #expect(!state.live, "Apple-only speech never opens Live's microphone on reconnect")
    #expect(mic.stops == 1)
    #expect(state.overlay.model.state == .idle)
}

@MainActor @Test func reconnectKeepsLiveForCloudSpeech() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic, choice: "cloud")
    state.brainReportsVoiceLocal = false
    state.live = true
    state.consent = Disclosure.Consent(accepted: Set(state.recipients(includeLive: true)))
    let s = ClientSession(config: SessionConfig())
    state.session = s
    state.status = .connecting
    state.wire(s)

    s.events.connected(SessionCreated(session: "s-reconnect"))

    #expect(state.live)
    #expect(mic.stops == 0)
}

@MainActor @Test func choosingAppleOnlySpeechWhileLiveEndsLive() {
    let mic = SpeechSeamMic()
    let state = seamState(mic: mic, choice: "cloud")
    state.brainReportsVoiceLocal = false
    state.live = true
    state.consent = Disclosure.Consent(accepted: Set(state.recipients(includeLive: true)))

    state.onboardingSpeechChoice = "apple"

    #expect(!state.live)
    #expect(mic.stops == 1)
    #expect(state.overlay.model.state == .idle)
}

@MainActor @Test func appleOnlySpeechStartsTheBrainWithoutItsOwnSpeechToText() {
    let state = seamState(choice: "apple")
    state.voiceLanguage = "es"
    #expect(state.brainArguments == ["--stt", "off"])

    state.onboardingSpeechChoice = "cloud"
    #expect(state.brainArguments == ["--stt-language", "es"])
    state.voiceLanguage = ""
    #expect(state.brainArguments.isEmpty)
}
