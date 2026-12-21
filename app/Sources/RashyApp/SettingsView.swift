import RashyClient
import RashyCore
import SwiftUI

/// Settings: 700 x 520, sidebar + grouped forms.
struct SettingsView: View {
    enum Pane: String, CaseIterable, Identifiable {
        case general = "General", voice = "Voice", models = "Models", safety = "Safety", shortcuts = "Shortcuts", privacy = "Privacy", about = "About"
        var id: String { rawValue }
        var icon: (symbol: String, fill: Color, ink: Color) {
            switch self {
            case .general: return ("gearshape.fill", P.ink2, P.surface)
            case .voice: return ("mic.fill", P.canopy, P.onAction)
            case .models: return ("cpu", P.canopy, P.onAction)
            case .safety: return ("shield.fill", P.hold, P.onAlert)
            case .shortcuts: return ("command", P.ink2, P.surface)
            case .privacy: return ("lock.fill", P.canopy, P.onAction)
            case .about: return ("info", P.ink2, P.surface)
            }
        }
    }

    @ObservedObject var state: AppState
    @ViewState var pane: Pane? = .general
    @StateObject var mic = MicrophonePermission()
    @StateObject var appNotes = AppNotesModel()
    @ViewState var noteApp = ""
    @ViewState var noteText = ""
    @ViewState var editingCustomEndpoint = false
    /// The app whose notes Remove is about to delete (asks first).
    @ViewState var removeNotesApp: String?
    @ViewState var showLicenses = false
    @ViewState var licenseText = ""

    var body: some View {
        NavigationSplitView {
            List(Pane.allCases, selection: $pane) { p in
                Label {
                    Text(p.rawValue).font(T.body)
                } icon: {
                    Image(systemName: p.icon.symbol).font(.system(size: 10, weight: .semibold)).foregroundStyle(p.icon.ink)
                        .frame(width: 20, height: 20)
                        .background(Rectangle().fill(p.icon.fill))
                }
                .tag(p)
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
            .background(P.surfaceSunken)
            .navigationSplitViewColumnWidth(170)
        } detail: {
            Group {
                switch pane ?? .general {
                case .general: general
                case .models: models
                case .safety: safety
                case .privacy: privacy
                case .shortcuts: shortcuts
                case .voice: voice
                case .about: about
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .background(P.surface)
            .toggleStyle(CanopySwitch())
            .safeAreaInset(edge: .top, spacing: 0) {
                Text((pane ?? .general).rawValue).font(T.title).foregroundStyle(P.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20).padding(.top, 14)
            }
        }
        .tint(P.canopy)
        .frame(width: 700, height: 520)
    }

    var general: some View {
        Form {
            Section(header: FormHeader("Behaviour")) {
                LabeledContent("Input mode") {
                    ModeSegments(mode: $state.mode, driveAllowed: state.driveConsent).frame(width: 320)
                }
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text("Speed").accessibilityHidden(true)
                        Spacer()
                        Text("Careful").font(T.caption).foregroundStyle(P.ink3)
                        Slider(value: $state.speed, in: 0...1, step: 0.5).frame(width: 150)
                            .accessibilityLabel("Speed")
                        Text("Fast").font(T.caption).foregroundStyle(P.ink3)
                    }
                    Text("Careful waits for the screen to settle after every step.").font(T.callout).foregroundStyle(P.ink2)
                }
                Toggle("Show the companion", isOn: $state.showBuddy)
                Toggle("Follow my cursor when idle", isOn: $state.followCursor)
                CompanionPicker(selected: $state.companionCharacter)
                Toggle("Show Rashy in the Dock", isOn: $state.showInDock)
            }
            Section(header: FormHeader("Drawing on screen")) {
                Toggle(isOn: $state.drawingOn) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Let Rashy draw on my screen")
                        Text("Boxes, arrows, numbered steps, notes and written answers. Esc clears them; click one to dismiss it.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                Toggle(isOn: $state.drawingsVisible) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Let the model see its drawings")
                        Text("On: the drawings are in the screenshots, so the model can check where it drew. Private mode never includes them.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                LabeledContent("Pointer speed") {
                    ShDropdown("Pointer speed", items: [.init(.slow, "Slow"), .init(.normal, "Normal"), .init(.fast, "Fast")],
                               selection: $state.cursorSpeed)
                        .frame(width: 142)
                }
            }
            startupSection
            safetySection
            brainSection
            Section(header: FormHeader("Setup")) {
                LabeledContent("Onboarding") {
                    Button("Run onboarding again") { state.runOnboarding() }
                        .accessibilityHint("Opens the first-run setup from the start. Your settings and consent stay.")
                }
            }
        }
    }

    var safetySection: some View {
        Section(header: FormHeader("Safety")) {
            Toggle(isOn: $state.confirmRisky) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Ask before sending, deleting, paying or entering a password")
                    Text("Off: Rashy asks only before quitting an app or closing a window or tab.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            Stepper(value: $state.countdown, in: 1...10) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack { Text("Countdown"); Spacer(); Text("\(state.countdown) s").font(T.mono.monospacedDigit()).foregroundStyle(P.ink2) }
                    Text("How long a confirmation waits. If you don't choose Now, Rashy does not do it.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            Toggle(isOn: $state.driveConsent) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Allow Drive mode")
                    Text("Drive uses your real mouse and keyboard. Press Esc twice to stop.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            if state.driveConsent && !state.postEventAccess {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Drive is waiting for \(ControlPermission.name()) for Rashy")
                        .font(T.callout).foregroundStyle(P.ink)
                    Text(PostEventAccess.refusal())
                        .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        Button("Open Settings") { state.openDriveAccessSettings() }
                        Button("Check Again") { state.refreshPostEventAccess() }
                    }
                }
                .accessibilityElement(children: .combine)
            }
            LabeledContent("Stop") { Text("Esc twice, always on").foregroundStyle(P.ink2) }
            VStack(alignment: .leading, spacing: 4) {
                LabeledContent("Pointer tolerance") {
                    ShDropdown("Pointer tolerance", items: PointerTolerance.allCases.map { .init($0, $0.title) },
                               selection: $state.pointerTolerance)
                        .frame(width: 142)
                }
                Text(state.pointerTolerance.note + " Used in Drive and Dry-run.").font(T.callout).foregroundStyle(P.ink2)
            }
        }
    }

    var brainSection: some View {
        Section(header: FormHeader("Brain")) {
            if settingsProvider != CustomEndpoint.providerName { brainConnectionFields }
            VStack(alignment: .leading, spacing: Theme.Space.s6) {
                HStack(alignment: .top, spacing: Theme.Space.s12) {
                    ShField("Provider") {
                        ShDropdown("Provider", items: BrainLaunch.providers.map { .init($0.name, $0.name) },
                                   selection: settingsProvider, placeholder: settingsProvider) { name in
                            editingCustomEndpoint = name == CustomEndpoint.providerName
                            if !editingCustomEndpoint && name != state.provider { state.selectSettingsProvider(name) }
                        }
                    }
                    .frame(width: settingsProvider == CustomEndpoint.providerName ? 185 : 142)
                    if settingsProvider != CustomEndpoint.providerName {
                        ShField("Model") {
                            HStack(spacing: Theme.Space.s8) {
                                ShInput("Model ID", text: $state.model, mono: true)
                                    .onSubmit { state.brainSettingsChanged() }
                                // Keep substring search for long, namespaced model IDs.
                                ShSelect("Model suggestions", choices: state.settingsModelChoices(), selection: nil,
                                         placeholder: "Browse", searchable: true) { model in
                                    state.model = model
                                    state.brainSettingsChanged()
                                }
                                .frame(width: 96)
                                .shTooltip("Browse models for \(state.provider)")
                            }
                        }
                    }
                }
                if settingsProvider != CustomEndpoint.providerName {
                    Text("Choose a suggestion or enter a model ID and press Return.").font(T.callout).foregroundStyle(P.ink2)
                }
            }
            if settingsProvider == CustomEndpoint.providerName {
                CustomEndpointFields(state: state, draftBaseURL: state.customEndpoint.baseURL, draftModel: state.customEndpoint.model)
                brainConnectionFields
            } else {
                ModelPicksNote(provider: state.provider, model: state.model)
                ChatGPTPlanRow(state: state)
            }
        }
    }

    var settingsProvider: String { editingCustomEndpoint ? CustomEndpoint.providerName : state.provider }

    @ViewBuilder var brainConnectionFields: some View {
        let invalid = BrainLaunch.sessionURL(state.brainURL) == nil
        ShField("Brain address", error: invalid ? "Enter a valid ws:// or wss:// address." : nil) {
            ShInputGroup("Brain address", text: $state.brainURL, icon: "link", mono: true, invalid: invalid) {
                statusDot
                if case .unreachable = state.status {
                    Button("Retry") { state.connect() }.buttonStyle(ShButtonStyle(.ghost, compact: true))
                }
            }
        }
        if let note = state.brainNote {
            Text(note).font(T.callout).foregroundStyle(P.ink2).textSelection(.enabled)
        }
        Toggle(isOn: $state.autoStartBrain) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Start the brain automatically")
                Text("When nothing answers at a local brain URL, Rashy starts one with your model and keys.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
        }
    }

    var statusDot: some View {
        let (text, color): (String, Color) = {
            switch state.status {
            case .connected: return ("Connected", P.landed)
            case .connecting: return ("Connecting", P.hold)
            case .unreachable: return ("Not reachable", P.cutaway)
            case .off: return ("Not connected", P.ink3)
            }
        }()
        return HStack(spacing: 5) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(T.caption).foregroundStyle(P.ink2)
        }
    }

    @ViewState var keyDraft = KeychainDraft()
    @ViewState var keyAccount = "OPENAI_API_KEY"

    var models: some View {
        Form {
            brainSection
            Section(header: FormHeader("API keys")) {
                LabeledContent("Key") {
                    ShDropdown("Key", items: BrainLaunch.keyAccounts.map { .init($0, $0) }, selection: $keyAccount, mono: true)
                }
                .onChange(of: keyAccount) { _, _ in
                    keyDraft = KeychainDraft()
                }
                ShField("API key",
                        description: "Keys stay in your login Keychain. Rashy hands the selected model's key (and the OpenAI key, for voice) only to the brain it starts on this Mac, as that process's environment: never over the network, never to files or logs. Saving a key or changing the model restarts that brain. A brain you start yourself, or a remote one, uses its own environment.",
                        error: keyDraft.saveFailed ? "Could not save to Keychain. Try again." : nil) {
                    if KeychainStore.has(account: keyAccount) && !keyDraft.replacing {
                        LabeledContent("Saved in Keychain") {
                            Button("Replace") { keyDraft.beginReplacement() }.buttonStyle(ShButtonStyle(.outline))
                        }
                    } else {
                        ShInputGroup("API key", text: $keyDraft.value, prompt: "Paste the key", icon: "key",
                                     secure: true, invalid: keyDraft.saveFailed) {
                            Button("Save") {
                                if keyDraft.save(using: { KeychainStore.save($0, account: keyAccount) }) {
                                    state.keySaved(account: keyAccount)
                                }
                            }
                            .buttonStyle(ShButtonStyle(compact: true))
                            .disabled(!keyDraft.canSave)
                        }
                    }
                }
            }
        }
    }

    var safety: some View { Form { safetySection } }

    var privacy: some View {
        Form {
            Section(header: FormHeader("What leaves your Mac")) {
                LabeledContent("Share") {
                    ShDropdown("Share", items: [.init(.screen, "Whole screen"), .init(.app, "Private mode: one app")],
                               selection: $state.captureMode)
                }
                if state.captureMode == .app {
                    LabeledContent("App to share") {
                        ShDropdown("App to share", items: Self.privateAppItems(Self.appChoices(state.privateApp)),
                                   selection: $state.privateApp, placeholder: "Pick an app")
                    }
                }
                Text(state.sendingText + ".").font(T.callout).foregroundStyle(P.ink2)
                Text(state.captureMode == .screen
                     ? "Every window on the display you are using streams to the model while Rashy runs, plus your voice and the text of the app you are using."
                     : "Only that app's windows are sent; everything else is blacked out, and Rashy reads and acts in that app only.")
                    .font(T.callout).foregroundStyle(P.ink2)
                if state.companion.memoryEnabled {
                    Text(state.shownRecipients.isEmpty ? Disclosure.memoryLocal : Disclosure.memorySent)
                        .font(T.callout).foregroundStyle(P.ink2)
                }
                if appNotes.answer.enabled, !appNotes.answer.apps.isEmpty {
                    Text(Disclosure.appNotesLine(recipient: state.notesRecipient))
                        .font(T.callout).foregroundStyle(P.ink2)
                }
                Text(Disclosure.pushToTalkScope)
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            }
            Section(header: FormHeader("External dictation")) {
                Text(state.companion.dictationEnabled
                     ? Disclosure.externalDictation(recipients: state.shownRecipients,
                                                    provider: state.companion.dictationProvider.displayName)
                     : Disclosure.externalDictationRow)
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                if state.companion.dictationEnabled {
                    Text(Disclosure.externalDictationRow)
                        .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                }
            }
            Section(header: FormHeader("What the model sees")) {
                Toggle("Let the model see Rashy", isOn: $state.letModelSeeRashy)
                Text("Off: the companion, pills and popover are hidden from screen capture.").font(T.callout).foregroundStyle(P.ink2)
            }
            memorySection
            appNotesSection
            Section(header: FormHeader("Permissions")) {
                let granted = state.currentPermissions()
                permissionRow("Screen Recording", granted.screenRecordingWorks) {
                    PermissionsModel.open("Privacy_ScreenCapture")
                }
                permissionRow(ControlPermission.name(), granted.accessibility) {
                    PermissionsModel.open("Privacy_Accessibility")
                }
                if let note = ControlPermission.note() {
                    Text(note).font(T.callout).foregroundStyle(P.ink2)
                }
                if let stale = InputReadiness.staleGrantNote(granted) {
                    Text(stale).font(T.callout).foregroundStyle(P.ink2)
                }
                if let issue = granted.captureIssue, issue != .screenRecording || granted.screenRecordingWorks {
                    Text(InputReadiness.problem(for: issue).full).font(T.callout).foregroundStyle(P.ink2)
                }
                permissionRow("Microphone", mic.status == .authorized,
                              button: mic.status == .notDetermined ? "Allow" : "Open") {
                    Task { await mic.resolve { PermissionsModel.open("Privacy_Microphone") } }
                }
                .disabled(mic.requesting)
                .onAppear { mic.refresh() }
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                    mic.refresh()
                }
            }
        }
    }

    /// Running apps for the Private mode picker, keeping the saved one listed.
    static func appChoices(_ saved: String) -> [String] {
        var apps = AppState.shareableApps()
        if !saved.isEmpty, !apps.contains(saved) { apps.insert(saved, at: 0) }
        return apps
    }

    static func privateAppItems(_ apps: [String]) -> [ShDropdownItem<String>] {
        [ShDropdownItem("", "Pick an app")] + apps.map { .init($0, $0) }
    }

    func permissionRow(_ name: String, _ ok: Bool, button: String = "Open", action: @escaping () -> Void) -> some View {
        LabeledContent(name) {
            HStack {
                Image(systemName: ok ? "checkmark.circle.fill" : "circle").foregroundStyle(ok ? P.landed : P.ink3)
                Button(button, action: action)
            }
        }
    }

    var shortcuts: some View {
        Form {
            Section(header: FormHeader("Keys")) {
                LabeledContent("Push to talk (hold)") {
                    talkShortcutRecorder
                }
                LabeledContent("Open the command box") {
                    ShortcutRecorder(current: state.companion.open,
                                     others: [state.companion.talk, state.companion.stop, state.companion.dictate],
                                     clearable: true) { s in
                        state.companion.open = s
                    }
                }
                if let note = state.openShortcutNote { Text(note).font(T.callout).foregroundStyle(P.ink) }
                LabeledContent("Dictate with Wispr Flow (hold)") {
                    ShortcutRecorder(current: state.companion.dictate,
                                     others: [state.companion.talk, state.companion.stop, state.companion.open],
                                     clearable: true) { s in
                        state.companion.dictate = s
                    }
                }
                if let note = state.dictateShortcutNote { Text(note).font(T.callout).foregroundStyle(P.ink) }
                if !state.companion.dictationEnabled {
                    Text("Turn on Dictate with Wispr Flow in Settings > Voice to use this key.")
                        .font(T.callout).foregroundStyle(P.ink2)
                }
                LabeledContent("Stop everything") { Keycap(text: "Esc Esc") }
                LabeledContent("Also stop with") {
                    ShortcutRecorder(current: state.companion.stop,
                                     others: [state.companion.talk, state.companion.open, state.companion.dictate],
                                     clearable: true) { s in
                        state.companion.stop = s
                    }
                }
                LabeledContent("Confirm / cancel") { HStack { Keycap(text: "Return"); Keycap(text: "Esc") } }
                if let note = state.shortcutNote { Text(note).font(T.callout).foregroundStyle(P.ink) }
                Text("Esc twice always stops everything and cannot be changed. Shortcuts macOS already uses (Spotlight, screenshots, app switching and others) are refused.")
                    .font(T.callout).foregroundStyle(P.ink2)
                if state.companion.talk != .defaultTalk {
                    Button("Restore ⌃Space") { state.companion.talk = .defaultTalk }.buttonStyle(LinkButton())
                }
            }
        }
    }

    @ViewState var microphoneList: [AudioInputDevice] = []

    var talkShortcutRecorder: some View {
        ShortcutRecorder(current: state.companion.talk,
                         others: [state.companion.stop, state.companion.open, state.companion.dictate],
                         clearable: false) { s in
            if let s { state.companion.talk = s }
        }
        .accessibilityLabel("Push-to-talk shortcut")
    }

    var voice: some View {
        Form {
            Section(header: FormHeader("Voice")) {
                Text(Disclosure.pushToTalkScope)
                    .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                LabeledContent("Push-to-talk shortcut") { talkShortcutRecorder }
                LabeledContent("Microphone") {
                    let uid = state.companion.microphoneUID ?? ""
                    let missing = uid.isEmpty || MicrophoneChoice.resolve(uid: uid, in: microphoneList) != nil
                        ? [] : [ShDropdownItem(uid, "Not connected (system default)")]
                    let items = [ShDropdownItem("", "System default")] + microphoneList.map { .init($0.uid, $0.name) } + missing
                    ShDropdown("Microphone", items: items, selection: uid) { uid in
                        state.companion.microphoneUID = uid.isEmpty ? nil : uid
                    }
                }
                LabeledContent("Format") { Text("24 kHz mono, 40 ms chunks").font(T.mono).foregroundStyle(P.ink2) }
                Text("The microphone opens while you hold the talk keys, and stays open while Live is on. A chosen microphone that is unplugged falls back to the system default.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
            Section(header: FormHeader("Speech to text")) {
                if state.appleOnlySpeech {
                    Text("Apple’s on-device speech is active when it’s available. Audio is not sent off this Mac.")
                        .font(T.callout).foregroundStyle(P.ink2)
                    Button("Use configured speech service") {
                        state.onboardingSpeechChoice = "cloud"
                        state.applyBrainSettings()
                    }
                    Text("A cloud speech service sends audio off this Mac.").font(T.callout).foregroundStyle(P.ink2)
                }
                Toggle(isOn: Binding(get: { state.voiceLocal }, set: { on in state.setVoiceLocal(on) })) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Voice stays on this Mac")
                        Text("Your speech is turned into text by a Whisper server on this Mac (\(BrainLaunch.Voice.localURL)), never sent to a cloud service. The text of your request still goes to the model you picked. Live mode stays off while this is on, because it streams your voice to its model. Set up the server once: the README section Voice that stays on your Mac.")
                            .font(T.callout).foregroundStyle(P.ink2)
                        if let m = LocalSpeechModel.named(state.speechModel) {
                            // The model wins over this switch, so off here does not mean Live can start.
                            Text("\(m.name) is picked below, in Speech recognition. Live mode stays off while it is, even with this switch off.")
                                .font(T.callout).foregroundStyle(P.ink2)
                        }
                    }
                }
                LabeledContent("Language") {
                    ShDropdown("Language", items: BrainLaunch.Voice.languages.map { .init($0.code, $0.name) }, selection: state.voiceLanguage) { code in
                        state.voiceLanguage = code
                        state.brainSettingsChanged()
                    }
                }
                Text("The language you speak. It goes to speech to text and tells the model how to read your request. Applies to the brain Rashy starts.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
            SpeechRecognitionSection(state: state)
            dictationSection
            Section(header: FormHeader("Spoken replies")) {
                Toggle(isOn: $state.voiceOn) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Speak replies")
                        Text("Off by default. Answers are always written on screen; this reads them out loud too.")
                            .font(T.callout).foregroundStyle(P.ink2)
                    }
                }
                LabeledContent("Voice engine") {
                    ShDropdown("Voice engine", items: [.init(.system, "On this Mac"), .init(.openai, "OpenAI (cloud)")],
                               selection: $state.voiceEngine)
                }
                .disabled(!state.voiceOn)
                .onChange(of: state.voiceEngine) { _, _ in state.voiceName = "" }
                LabeledContent("Voice") {
                    let voices: [ShDropdownItem<String>] = state.voiceEngine == .system
                        ? SystemSpeech.voices.map { .init($0.id, $0.name) }
                        : SpeechSettings.cloudVoices.map { .init($0, $0.capitalized) }
                    ShDropdown("Voice", items: [.init("", "Default")] + voices, selection: $state.voiceName, placeholder: "Default")
                }
                .disabled(!state.voiceOn)
                HStack {
                    Text("Rate").accessibilityHidden(true)
                    Spacer()
                    Text("Slow").font(T.caption).foregroundStyle(P.ink3)
                    Slider(value: $state.voiceRate, in: 0...1).frame(width: 150)
                        .accessibilityLabel("Speech rate")
                    Text("Fast").font(T.caption).foregroundStyle(P.ink3)
                }
                .disabled(!state.voiceOn)
                LabeledContent("Test") {
                    Button("Play a test reply") { state.playTestReply() }
                        .accessibilityHint("Speaks one sample line in the chosen voice. No microphone needed.")
                }
                .disabled(!state.voiceOn)
                Text(state.voiceEngine == .system
                     ? "Spoken on this Mac: no key, nothing leaves your computer. The talk keys or Esc stop it at once."
                     : (KeychainStore.has(account: "OPENAI_API_KEY")
                        ? "Each reply's text goes to OpenAI with your OpenAI key and plays as it streams. The talk keys or Esc stop it at once."
                        : "Needs an OpenAI key (Settings > Models). Until then replies are spoken on this Mac."))
                    .font(T.callout).foregroundStyle(P.ink2)
            }
        }
        .onAppear { microphoneList = state.microphones.inputDevices() }
    }

    private var dictationSection: some View {
        let kind = state.companion.dictationProvider
        let provider = state.dictationProvider
        let key = state.companion.dictate?.display ?? "the dictation key"
        return Section(header: FormHeader("Dictation with \(kind.displayName)")) {
            Text("Hold \(key) to talk to Rashy through \(kind.displayName). Rashy opens its capture box, triggers \(kind.displayName), and acts on the finished text as your spoken request. Off by default.")
                .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            Text(Disclosure.externalDictation(recipients: state.shownRecipients, provider: kind.displayName))
                .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Text(Disclosure.externalDictationRow)
                .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            Toggle(isOn: $state.companion.dictationEnabled) {
                Text("Use \(kind.displayName) dictation")
            }
            LabeledContent("Status") {
                HStack(spacing: 8) {
                    Image(systemName: provider.isInstalled ? (provider.isRunning ? "checkmark.circle.fill" : "circle") : "xmark.circle")
                        .foregroundStyle(provider.isInstalled ? (provider.isRunning ? P.landed : P.ink3) : P.cutaway)
                    Text(dictationStatusText(provider, kind: kind))
                        .font(T.callout).foregroundStyle(P.ink2)
                        .multilineTextAlignment(.trailing)
                    if provider.isInstalled {
                        Button("Open \(kind.displayName)") { state.openDictationApp() }
                    } else {
                        Button("Open download page") { state.openDictationDownloadPage() }
                    }
                }
            }
            Text(kind.triggerNote)
                .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
            LabeledContent("Hold key") {
                ShortcutRecorder(current: state.companion.dictate,
                                 others: [state.companion.talk, state.companion.stop, state.companion.open],
                                 clearable: true) { s in state.companion.dictate = s }
            }
            if let note = state.dictateShortcutNote { Text(note).font(T.callout).foregroundStyle(P.ink) }
            Text("Hold \(key) while you speak, then release. A tap shorter than half a second is ignored by \(kind.displayName). Esc or Stop cancels and sends nothing. Rashy never opens its own microphone for dictation; \(kind.displayName) needs Microphone, Accessibility and Input Monitoring permission.")
                .font(T.callout).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func dictationStatusText(_ provider: any DictationProvider, kind: DictationProviderKind) -> String {
        if !provider.isInstalled { return "\(kind.displayName) not found in /Applications." }
        if provider.isRunning { return "\(kind.displayName) is installed and running." }
        return "\(kind.displayName) is installed but not running. Rashy tries to open it when you first hold the key."
    }

    @ViewState var launchAtLogin = false
    @ViewState var launchNote: String?

    var startupSection: some View {
        Section(header: FormHeader("Startup")) {
            Toggle("Open Rashy at login", isOn: Binding(get: { launchAtLogin }, set: { on in
                state.loginItem.set(on)
                launchAtLogin = state.loginItem.isOn
                launchNote = state.loginItem.note
            }))
            if let launchNote { Text(launchNote).font(T.callout).foregroundStyle(P.ink2) }
            Toggle(isOn: $state.updateDaily) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Check for updates once a day")
                    Text("Asks GitHub for a newer signed release and only tells you; nothing downloads without your OK. Off: Rashy checks only when you pick Check for Updates in the menu-bar icon's right-click menu.")
                        .font(T.callout).foregroundStyle(P.ink2)
                }
            }
        }
        .onAppear {
            launchAtLogin = state.loginItem.isOn
            launchNote = state.loginItem.note
        }
    }

    @ViewState var memoryContents = MemoryStore.Contents()

    var memorySection: some View {
        Section(header: FormHeader("Memory")) {
            Toggle(isOn: $state.companion.memoryEnabled) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Remember my recent tasks and preferences")
                    Text("Kept only on this Mac in ~/.rashy/memory.json (readable by you alone). A short summary goes to the model you picked with each request, so it plans with your context. Nothing else leaves the Mac.")
                        .font(T.callout).foregroundStyle(P.ink2)
                }
            }
            if memoryContents.isEmpty {
                Text("Nothing remembered yet.").font(T.callout).foregroundStyle(P.ink3)
            } else {
                ForEach(memoryContents.preferences) { e in
                    LabeledContent("Preference") { Text(e.text).font(T.callout).lineLimit(2).textSelection(.enabled) }
                }
                ForEach(memoryContents.tasks) { e in
                    LabeledContent("Task") { Text(e.text).font(T.callout).lineLimit(1).truncationMode(.middle).textSelection(.enabled) }
                }
            }
            Button("Clear memory") {
                state.clearMemory()
                memoryContents = state.memory.load()
            }
            .disabled(memoryContents.isEmpty)
        }
        .onAppear { memoryContents = state.memory.load() }
    }

    /// Per-app notes (#143): the brain keeps them and sends an app's notes
    /// only while that app is the one Rashy works in or the one in front.
    var appNotesSection: some View {
        Section(header: FormHeader("Notes for one app")) {
            Text("Instructions the model follows in one app only, such as how to sign emails in your mail app. An app's notes are sent only with requests while that app is the one Rashy works in or the one in front, never for other apps. They never turn confirmations off.")
                .font(T.callout).foregroundStyle(P.ink2)
            Text(Disclosure.appNotesLine(recipient: state.notesRecipient)).font(T.callout).foregroundStyle(P.ink2)
            if !appNotes.answer.enabled {
                Text("Notes are off in the brain's config (app_notes = false), so none are sent.")
                    .font(T.callout).foregroundStyle(P.ink3)
            }
            ForEach(appNotes.answer.appNames, id: \.self) { app in
                LabeledContent(app) {
                    HStack(alignment: .top) {
                        VStack(alignment: .leading, spacing: 2) {
                            // Keyed by position, never by the text: two equal notes
                            // would make SwiftUI log a fault that quotes them.
                            ForEach(Array((appNotes.answer.apps[app] ?? []).enumerated()), id: \.offset) { _, line in
                                Text(line).font(T.callout).lineLimit(2).textSelection(.enabled)
                            }
                        }
                        Button("Remove") { removeNotesApp = app }
                            .disabled(appNotes.working)
                    }
                }
            }
            LabeledContent("App") {
                ShDropdown("App", items: [.init("", "Choose a running app")] + appNotes.choices.map { .init($0, $0) },
                           selection: $noteApp, placeholder: "Choose a running app")
            }
            ShField("Note", error: appNotes.error) {
                ShInput("Note", text: $noteText, prompt: "One line, up to 200 characters")
            }
            Button("Add note") {
                appNotes.add(app: noteApp, note: noteText) { ok in if ok { noteText = "" } }
            }
            .disabled(appNotes.working || noteApp.isEmpty || noteText.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        .shAlertDialog(
            "Remove all notes for \(removeNotesApp ?? "this app")?",
            description: "Every note for this app is deleted. This cannot be undone.",
            isPresented: Binding(get: { removeNotesApp != nil }, set: { if !$0 { removeNotesApp = nil } }),
            actionTitle: "Remove all notes"
        ) {
            if let app = removeNotesApp { appNotes.remove(app: app) }
        }
        .onAppear {
            appNotes.refreshChoices()
            appNotes.refresh()
        }
    }

    var about: some View {
        Form {
            Section {
                HStack(spacing: 12) {
                    DropMark(size: 36)
                    VStack(alignment: .leading) {
                        Text("Rashy").font(T.title)
                        Text("Version \(Rashy.version). Open source, model-agnostic.").font(T.callout).foregroundStyle(P.ink2)
                    }
                }
            }
            Section(header: FormHeader("License and attribution")) {
                Button("View license and notices") {
                    licenseText = Licenses.text()
                    showLicenses = true
                }
            }
            Section(header: FormHeader("Something not working?")) {
                Button("Copy a report") {
                    let copied = state.pasteboard.write(state.diagnosticReport())
                    state.toasts.show(ShToast(copied ? "Report copied" : "Could not copy the report",
                                              icon: copied ? "checkmark.circle" : "exclamationmark.circle"))
                }.buttonStyle(ShButtonStyle(.outline))
                Text(DiagnosticReport.contents).font(T.callout).foregroundStyle(P.ink2)
            }
        }
        .sheet(isPresented: $showLicenses) {
            VStack(alignment: .leading, spacing: 12) {
                Text("License and notices").font(T.title)
                ScrollView {
                    Text(licenseText.isEmpty ? "The license files are missing from this build." : licenseText)
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                HStack {
                    Spacer()
                    Button("Close") { showLicenses = false }
                }
            }
            .padding(20)
            .frame(width: 560, height: 440)
        }
    }
}

/// Settings > General: the companion character swatches (preview + name).
/// Lufy stays the default; the picked character drives every sprite.
struct CompanionPicker: View {
    @Binding var selected: CursorCharacter

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Companion").font(T.body).foregroundStyle(P.ink)
            HStack(spacing: 8) {
                ForEach(CursorCharacter.allCases) { character in
                    CompanionSwatch(character: character, selected: character == selected) {
                        selected = character
                    }
                }
            }
            Text(selected.blurb).font(T.callout).foregroundStyle(P.ink2)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Companion character")
    }
}

private struct CompanionSwatch: View {
    let character: CursorCharacter
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(spacing: 4) {
                CursorSpriteView(state: .idle, time: 0, reduceMotion: true, character: character)
                Text(character.name).font(T.caption).foregroundStyle(P.ink).lineLimit(1)
            }
            .frame(width: 68, height: 64)
            .background(selected ? P.canopySoft : P.elevated)
            .overlay(Rectangle().stroke(selected ? P.canopy : P.hairline, lineWidth: selected ? 2 : 1))
            .overlay(alignment: .topTrailing) {
                if selected {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 12, weight: .bold)).foregroundStyle(P.onAction)
                        .background(Circle().fill(P.canopy))
                        .padding(3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(character.blurb)
        .accessibilityLabel("\(character.name) companion")
        .accessibilityHint(character.blurb)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
