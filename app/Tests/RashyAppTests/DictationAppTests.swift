import Foundation
import Testing
@testable import RashyApp
@testable import RashyClient
@testable import RashyCore

private final class DictationMic: MicrophoneStreaming {
    var onChunk: ((Data) -> Void)?
    var onLevel: ((Double) -> Void)?
    var deviceID: UInt32?
    private(set) var starts = 0
    private(set) var stops = 0
    func start() throws { starts += 1 }
    func stop() { stops += 1 }
}

private final class DictationFakePoster: DictationKeyPosting {
    var canPost = true
    var failDown = false
    private(set) var downs: [DictationTrigger] = []
    private(set) var ups: [DictationTrigger] = []
    func postDown(_ trigger: DictationTrigger) -> Bool {
        guard canPost, !failDown else { return false }
        downs.append(trigger)
        return true
    }
    func postUp(_ trigger: DictationTrigger) { ups.append(trigger) }
}

private final class DictationFakeProvider: DictationProvider {
    let kind: DictationProviderKind = .wisprFlow
    var name: String { kind.displayName }
    var isInstalled = true
    var isRunning = true
    var trigger: DictationTrigger = .modifier(58)
    var downloadPage: URL = URL(string: "https://wisprflow.ai/")!
    private(set) var openCalls = 0
    func open() -> Bool { openCalls += 1; return true }
}

private final class DictationFakeSurface: DictationCaptureSurface {
    var text = ""
    private(set) var shown = 0
    private(set) var hidden = 0
    private(set) var statuses: [String] = []
    private(set) var onCancel: (() -> Void)?
    var isVisible = false
    func show(status: String, onCancel: @escaping () -> Void) {
        shown += 1
        statuses.append(status)
        self.onCancel = onCancel
        isVisible = true
        text = ""
    }
    func update(status: String) { statuses.append(status) }
    func hide() { hidden += 1; isVisible = false }
}

private final class DictationClock { var now: Double = 100 }
private final class DictationBox {
    var activated: [pid_t] = []
    var opened: [URL] = []
}

@MainActor
private func dictationState() -> (state: AppState, poster: DictationFakePoster, surface: DictationFakeSurface,
                                  provider: DictationFakeProvider, clock: DictationClock, mic: DictationMic,
                                  box: DictationBox) {
    KeychainStore.service = "\(Identity.bundleID).appstate-dictation-tests"
    let suite = "\(Identity.bundleID).appstate-dictation-\(UUID().uuidString)"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let mic = DictationMic()
    let state = AppState(store: store, mic: mic)
    state.keyIsSaved = { _ in false }
    state.chatgptSignIn = .chatgpt
    state.agentAccounts = [.codex: .signedIn, .claude: .missing, .antigravity: .missing]
    state.speechModel = ""
    state.provider = "OpenAI"
    state.model = "gpt-6-luna"
    state.captureMode = .screen
    state.startAudioWatch = { _ in { } }
    state.readPermissions = { .init(screenRecording: true, accessibility: true, microphone: .allowed) }
    state.recordReadiness = { _ in }
    state.quietSessions = true
    state.consent = Disclosure.Consent(accepted: Set(state.recipients(includeLive: true)))
    let poster = DictationFakePoster()
    let surface = DictationFakeSurface()
    let provider = DictationFakeProvider()
    let clock = DictationClock()
    let box = DictationBox()
    state.dictationProvider = provider
    state.dictationKeyPoster = poster
    state.makeDictationSurface = { surface }
    state.startDictationWatch = { _ in { } }
    state.dictationClock = { clock.now }
    state.dictationFrontmost = { FrontmostInfo(name: "Safari", bundle: "com.apple.Safari", pid: 4242) }
    state.dictationActivateApp = { pid in box.activated.append(pid) }
    state.openExternalURL = { url in box.opened.append(url) }
    state.dictationKeyState = { shortcut in
        .init(keyDown: true, modifiers: TalkKeyWatch(shortcut: shortcut).requiredFlags)
    }
    state.companion.dictationEnabled = true
    return (state, poster, surface, provider, clock, mic, box)
}

@MainActor
private func connectedSession(_ state: AppState) -> (ClientSession, () -> [Envelope]) {
    var cfg = SessionConfig()
    cfg.mode = .dryRun
    cfg.inputTap = false
    cfg.captureEnabled = false
    let s = ClientSession(config: cfg)
    var sent: [Envelope] = []
    s.connection.sentTap = { sent.append($0) }
    state.session = s
    state.status = .connected
    return (s, { sent })
}

@MainActor
@Suite struct DictationAppTests {
    @Test func holdOpensCapturePanelAndTriggersWisprWithoutRashysMicrophone() {
        let env = dictationState()
        let (session, sent) = connectedSession(env.state)

        env.state.startDictation()

        // Rashy's own push-to-talk path is untouched: no microphone, not listening.
        #expect(env.mic.starts == 0)
        #expect(!env.state.listening)
        #expect(env.state.overlay.model.state != .listening)
        #expect(env.surface.shown == 1 && env.surface.isVisible)
        #expect(env.surface.statuses == [DictationCopy.listeningStatus])
        #expect(env.poster.downs == [.modifier(58)])
        #expect(env.poster.ups.isEmpty)
        #expect(env.state.dictation.phase == .listening)
        #expect(env.state.dictationPreviousFront?.pid == 4242)
        #expect(session.frontmostOverride?()?.name == "Safari")

        // While the panel is key, the brain sees the previous app, never Rashy.
        session.frontApp = { FrontmostInfo(name: "Rashy", bundle: Identity.bundleID, pid: 42) }
        session.publishState(force: true, readFocus: false)
        #expect(sent().last { $0.type == EventType.clientState }?.data["frontmost_app"]?.string == "Safari")
    }

    @Test func normalHoldSubmitsTheDictatedTextOnceAsSpokenAndRestoresFocus() throws {
        let env = dictationState()
        let (session, sent) = connectedSession(env.state)
        env.state.startDictation()

        env.clock.now = 102
        env.state.stopDictation()
        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.surface.statuses.last == DictationCopy.transcribingStatus)
        #expect(env.surface.isVisible)

        env.surface.text = "open Safari"
        env.clock.now = 102.1
        env.state.dictationTick()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })  // still settling

        env.clock.now = 102.5
        env.state.dictationTick()
        #expect(env.surface.hidden == 1 && !env.surface.isVisible)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.box.activated == [4242])
        #expect(session.frontmostOverride == nil)
        let appends = sent().filter { $0.type == EventType.inputTextAppend }
        #expect(appends.count == 1)
        let first = try #require(appends.first)
        let payload = try first.payload(InputTextAppend.self)
        #expect(payload == InputTextAppend(text: "open Safari", spoken: true))
        #expect(payload.replay == nil && payload.pointer == nil)
        #expect(env.mic.starts == 0 && !env.state.listening)

        // A late tick or late text never submits twice.
        env.clock.now = 103
        env.surface.text = "open Safari again"
        env.state.dictationTick()
        #expect(sent().filter { $0.type == EventType.inputTextAppend }.count == 1)
    }

    @Test func shortHoldReleasesTriggerHintsAndSendsNothing() {
        let env = dictationState()
        let (_, sent) = connectedSession(env.state)
        env.state.startDictation()
        env.clock.now = 100.2
        env.state.stopDictation()

        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.surface.hidden == 1 && !env.surface.isVisible)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.box.activated == [4242])
        #expect(env.state.overlay.model.labelText == "Hold the key while you speak")
        #expect(env.state.answer?.contains("shorter than half a second") == true)
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
    }

    @Test func timeoutReleasesTheTriggerAndShowsTheNotice() {
        let env = dictationState()
        let (_, sent) = connectedSession(env.state)

        // Held too long (max hold): the synthetic trigger is released.
        env.state.startDictation()
        env.clock.now = 100 + DictationController.maxHold
        env.state.dictationTick()
        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.surface.hidden == 1)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.state.overlay.model.labelText == "Wispr Flow didn't return text")

        // Released, but no text arrives within the wait window.
        env.clock.now = 200
        env.state.startDictation()
        env.clock.now = 202
        env.state.stopDictation()
        env.clock.now = 212.1
        env.state.dictationTick()
        #expect(env.poster.ups.count == 2)
        #expect(env.surface.hidden == 2)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.state.answer?.contains("Microphone, Accessibility and Input Monitoring") == true)
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
    }

    @Test func cancelByStopEscAndTerminateReleasesTriggerAndSendsNothing() {
        let env = dictationState()
        let (_, sent) = connectedSession(env.state)

        // Stop (also Esc twice / Stop button) while holding.
        env.state.startDictation()
        env.clock.now = 100.4
        env.state.stop()
        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.surface.hidden == 1)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.box.activated == [4242])
        env.surface.text = "late text"
        env.clock.now = 101
        env.state.dictationTick()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })

        // Esc in the capture panel (onCancel).
        env.clock.now = 200
        env.state.startDictation()
        env.surface.onCancel?()
        #expect(env.poster.ups.count == 2)
        #expect(env.surface.hidden == 2)
        #expect(env.state.dictation.phase == .idle)
        env.surface.text = "more late text"
        env.clock.now = 202
        env.state.dictationTick()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })

        // App termination while still holding.
        env.clock.now = 300
        env.state.startDictation()
        env.clock.now = 300.2
        env.state.terminateDictation()
        #expect(env.poster.ups.count == 3)
        #expect(env.poster.ups.count == env.poster.downs.count)
        #expect(env.surface.hidden == 3)
        #expect(env.state.dictation.phase == .idle)
        #expect(env.box.activated == [4242, 4242, 4242])
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
    }

    @Test func lostKeyUpIsRecoveredByTheWatch() {
        let env = dictationState()
        _ = connectedSession(env.state)
        env.state.dictationKeyState = { _ in .init(keyDown: false, modifiers: 0) }
        env.state.startDictation()
        #expect(env.state.dictation.phase == .listening)
        env.clock.now = 103  // well past min hold; the Carbon key-up never came
        env.state.dictationTick()
        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.state.dictation.phase == .waiting)
        #expect(env.surface.statuses.last == DictationCopy.transcribingStatus)
    }

    @Test func missingOrStoppedWisprShowsANoticeAndDoesNothingElse() {
        let env = dictationState()
        let (_, sent) = connectedSession(env.state)

        env.provider.isInstalled = false
        env.state.startDictation()
        #expect(env.surface.shown == 0 && env.poster.downs.isEmpty)
        #expect(env.state.overlay.model.labelText == "Wispr Flow not found")
        env.state.openDictationDownloadPage()
        #expect(env.box.opened.map(\.absoluteString) == ["https://wisprflow.ai/"])

        env.provider.isInstalled = true
        env.provider.isRunning = false
        env.state.startDictation()
        #expect(env.provider.openCalls == 1)
        #expect(env.surface.shown == 0 && env.poster.downs.isEmpty)
        #expect(env.state.answer?.contains("was not running") == true)
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
    }

    @Test func triggerPostFailureClosesThePanelWithoutAStuckTrigger() {
        let env = dictationState()
        let (_, sent) = connectedSession(env.state)
        env.poster.canPost = false
        env.state.startDictation()
        #expect(env.surface.shown == 1 && env.surface.hidden == 1)
        #expect(env.poster.downs.isEmpty && env.poster.ups.isEmpty)
        #expect(env.state.dictation.phase == .idle && !env.state.dictation.triggerHeld)
        #expect(env.box.activated == [4242])
        #expect(env.state.answer?.contains("could not press Wispr Flow's push-to-talk key") == true)

        env.poster.canPost = true
        env.poster.failDown = true
        env.state.startDictation()
        #expect(env.surface.shown == 2 && env.surface.hidden == 2)
        #expect(env.poster.downs.isEmpty && env.poster.ups.isEmpty)
        #expect(env.state.dictation.phase == .idle)
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
    }

    @Test func toggleOffAndShortcutChangesReRegisterAndCancel() {
        let env = dictationState()
        _ = connectedSession(env.state)
        var changes = 0
        env.state.shortcutsChanged = { changes += 1 }

        env.state.companion.dictate = Shortcut("option+cmd+j")!
        #expect(changes == 1)
        env.state.companion.dictationEnabled = false
        #expect(changes == 2)

        // Off: pressing the shortcut does nothing.
        env.state.startDictation()
        #expect(env.surface.shown == 0 && env.poster.downs.isEmpty)

        // On: one press triggers once; a second press while busy is ignored.
        env.state.companion.dictationEnabled = true
        #expect(changes == 3)
        env.state.startDictation()
        env.state.startDictation()
        #expect(env.poster.downs.count == 1 && env.surface.shown == 1)

        // Turning the feature off while holding cancels and releases the trigger.
        env.state.companion.dictationEnabled = false
        #expect(changes == 4)
        #expect(env.poster.ups == [.modifier(58)])
        #expect(env.surface.hidden == 1 && !env.surface.isVisible)
        #expect(env.state.dictation.phase == .idle)
    }

    @Test func disclosureTextAddsTheWisprDisclosureOnlyWhenEnabled() {
        let env = dictationState()
        env.state.companion.dictationEnabled = false
        #expect(!env.state.disclosureText.contains("Wispr"))
        env.state.companion.dictationEnabled = true
        let text = env.state.disclosureText
        #expect(text.contains("Dictation with Wispr Flow:"))
        #expect(text.contains("Rashy receives only the finished text"))
        #expect(text.contains("OpenAI"))
    }

    @Test func dictatedTextQueuesAsSpokenWhenTheBrainIsStillConnecting() {
        let env = dictationState()
        env.state.status = .connecting
        env.state.startDictation()
        env.clock.now = 102
        env.state.stopDictation()
        env.surface.text = "open Safari"
        env.clock.now = 102.1
        env.state.dictationTick()
        env.clock.now = 102.5
        env.state.dictationTick()
        #expect(env.state.pendingText == [PendingText(text: "open Safari", spoken: true)])
    }
}
