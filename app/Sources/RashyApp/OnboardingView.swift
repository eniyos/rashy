import AppKit
import RashyClient
import RashyCore
import SwiftUI

/// First run: three steps (Agent, Permissions, Voice), then an optional
/// practice run. RashyCore `OnboardingFlow` holds the order and the gates.
/// 720 x 700, hidden title bar. The agent page and the voice page live in
/// OnboardingAgentStep.swift and OnboardingVoiceStep.swift.
///
/// Gates kept from before: nothing is captured or sent before the disclosure
/// is accepted for everyone who would receive data (`AppState.connect()`
/// still refuses on its own), Skip never passes the disclosure or the
/// permissions page, and the only thing that can send (a dry run on your own
/// screen) needs the consent at that moment. A first run that is closed or
/// relaunched resumes on the page it left (`OnboardingFlow.resume`).
struct OnboardingView: View {
    @ObservedObject var state: AppState
    @StateObject var perms = PermissionsModel()
    @StateObject var mic = MicrophonePermission()
    @StateObject var speech: SpeechModels
    @StateObject var micTest = OnboardingMicTest()
    @ViewState var flow: OnboardingFlow
    @ViewState var keyDraft = KeychainDraft()
    @ViewState var keyCheck: KeyCheckPhase = .idle
    @ViewState var manualOpen: Bool?
    @ViewState var setupProvider: String?
    @ViewState var agentSelection: String?
    @ViewState var ollamaModels: [String] = []
    @FocusState var agentFocus: String?
    @FocusState var shareFocus: CaptureMode?
    @FocusState var speechFocus: String?
    @ViewState var fullStatementOpen = false
    var showFullStatementInPreview = false
    @ViewState var apps: [String] = []
    @ViewState var guide: GuidePhase
    @ViewState var guideTask: Task<Void, Never>?
    @ViewState var launchAtLogin = false
    @ViewState var launchNote: String?
    @ViewState var setupComplete = false
    @ViewState var showTalkShortcut = false
    @Environment(\.accessibilityReduceMotion) var reduceMotion
    @Environment(\.onboardingStatic) var isStatic
    @ScaledMetric(relativeTo: .largeTitle) var titleSize: CGFloat = 40
    @ScaledMetric(relativeTo: .title3) var subtitleSize: CGFloat = 18
    @AccessibilityFocusState var headingFocused: Bool
    /// Screenshots only: Accessibility, Screen Recording, Microphone as shown.
    var previewGrants: [Bool]?
    var finish: () -> Void

    static let size = CGSize(width: 800, height: 848)
    /// The practice stage's height (PracticeStage coordinates).
    static let practiceHeight: CGFloat = 168

    init(state: AppState, flow: OnboardingFlow = OnboardingFlow(), guide: GuidePhase = .idle,
         previewGrants: [Bool]? = nil, speechPreview: SpeechInstall? = nil, keyCheck: KeyCheckPhase = .idle,
         manualOpen: Bool? = nil, speechAvailable: Bool = true, showFullStatementInPreview: Bool = false, finish: @escaping () -> Void = {}) {
        self.state = state
        _flow = State(initialValue: flow)
        _guide = State(initialValue: guide)
        _speech = StateObject(wrappedValue: speechPreview == nil ? state.onboardingSpeechModels : SpeechModels(preview: speechPreview, available: speechAvailable))
        _keyCheck = State(initialValue: keyCheck)
        _manualOpen = State(initialValue: manualOpen)
        _agentSelection = State(initialValue: flow.step != .agent || !state.providerPickedForMe ? state.provider : nil)
        _setupProvider = State(initialValue: keyCheck == .idle && manualOpen != true ? nil : state.provider)
        self.previewGrants = previewGrants
        self.showFullStatementInPreview = showFullStatementInPreview
        self.finish = finish
    }

    var facts: OnboardingFlow.Facts {
        OnboardingFlow.Facts(consentCovered: state.disclosureAccepted, permissionsGranted: grantedCount == 3)
    }

    var body: some View {
        ZStack {
            OB.surface
            if setupComplete { successPage.transition(pageTransition) }
            else { stepPage.id(flow.step).transition(pageTransition) }
        }
        .frame(idealWidth: Self.size.width, idealHeight: Self.size.height)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .environment(\.colorScheme, .dark)
        .tint(OB.action)
        .ignoresSafeArea()
        .onAppear {
            perms.poll()
            mic.refresh()
            apps = SettingsView.appChoices(state.privateApp)
            launchAtLogin = state.loginItem.isOn
            launchNote = state.loginItem.note
            if !isStatic {
                state.onboardingVisible = true
                remember(flow.step)
            }
        }
        .onDisappear {
            if !isStatic { state.onboardingVisible = false }
            perms.stopPolling()
            guideTask?.cancel()
            state.testVoice?.stop()
            stopMicTest()
        }
        .onChange(of: flow.step) { _, step in
            if step != .voice { stopMicTest() }
            if !isStatic {
                remember(step)
                Task { @MainActor in
                    await Task.yield()
                    headingFocused = true
                }
            }
        }
        // Back from System Settings: pick up a switch turned on there.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            mic.refresh()
            perms.refresh()
            apps = SettingsView.appChoices(state.privateApp)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            stopMicTest()
        }
    }

    /// A first run resumes here after a relaunch (Run onboarding again starts over).
    func remember(_ step: OnboardingStep) {
        if !state.onboarded { state.onboardingResumeStep = step.key }
    }

    var pageTransition: AnyTransition {
        reduceMotion ? .identity : .opacity
    }

    var pageAnimation: Animation? {
        reduceMotion ? nil : .easeOut(duration: 0.18)
    }

    // MARK: - Moves

    func move(_ change: (inout OnboardingFlow) -> Bool) {
        var f = flow
        guard change(&f) else { return }
        if f.finished { complete(); return }
        withAnimation(pageAnimation) { flow = f }
    }

    func primary() {
        guard primaryEnabled else { return }
        if flow.step == .share {
            let scope = state.captureMode
            state.captureMode = scope
            state.acceptDisclosure()
        }
        if flow.step == .voice { showSuccess(); return }
        move { $0.next(facts) }
    }

    func showSuccess() {
        guard flow.canFinish(facts) else { return }
        stopMicTest()
        withAnimation(pageAnimation) { setupComplete = true }
        AccessibilityNotification.Announcement("Setup complete").post()
    }

    func complete() {
        guideTask?.cancel()
        state.testVoice?.stop()
        state.onboarded = true
        state.onboardingResumeStep = nil
        finish()
    }

    var primaryTitle: String {
        switch flow.step {
        case .share: return state.captureMode == .app ? "I understand: share one app" : "I understand: share whole screen"
        case .voice: return "Finish setup"
        case .practice: return "Done"
        default: return "Continue"
        }
    }

    var primaryEnabled: Bool {
        switch flow.step {
        case .agent: return agentCanContinue
        case .share: return !(state.captureMode == .app && state.sharedApp == nil)
        case .voice: return state.onboardingSpeechChoice != nil && flow.canFinish(facts)
        case .practice: return flow.canFinish(facts)
        default: return true
        }
    }

    var primaryHint: String {
        switch flow.step {
        case .share: return "Agrees to what is sent and to whom, then goes on. Nothing is sent before this."
        case .practice: return "Finishes setup. You can change all of this in Settings."
        case .permissions: return "Goes to Voice"
        case .voice: return "Finishes setup and shows your talk shortcut"
        default:
            var f = flow
            return f.next(facts) ? "Goes to \(f.step.name)" : "Goes to the next step"
        }
    }

    // MARK: - Layout

    /// The sky band with art; the agent and voice pages carry the most and have none.
    var heroHeight: CGFloat {
        switch flow.step {
        case .agent, .voice: return 0
        case .share, .permissions: return 0
        case .practice: return Self.practiceHeight
        }
    }

    var stepPage: some View {
        VStack(spacing: 0) {
            topBar.padding(.leading, 104).padding(.trailing, 40).padding(.top, 8).padding(.bottom, 16)
            scrolling {
                VStack(alignment: .leading, spacing: 16) {
                    header
                    if heroHeight > 0 {
                        hero.frame(height: heroHeight).clipped().accessibilityHidden(true)
                    }
                    stepBody
                }
                .padding(.horizontal, 40)
                .padding(.top, 16)
                .padding(.bottom, 16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            ShSeparator()
            footer.padding(.horizontal, 40).padding(.vertical, 16).background(OB.surface)
        }
    }

    /// A ScrollView in the app (large text never clips); plain in the PNG
    /// renderer, which cannot draw AppKit-backed views.
    @ViewBuilder func scrolling<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        if isStatic {
            content().frame(minHeight: 0, maxHeight: .infinity, alignment: .top).clipped()
        } else {
            ScrollView { content() }.frame(maxHeight: .infinity)
        }
    }

    /// "Rashy" and the three steps, as pills. The step in progress is
    /// filled; finished ones carry a check (never colour alone).
    var topBar: some View {
        HStack(spacing: 16) {
            Text("Rashy").font(OB.display(21)).foregroundStyle(OB.ink)
                .accessibilityHidden(true)
            Spacer()
            HStack(spacing: 0) {
                ForEach(OnboardingTab.allCases, id: \.self) { tab in tabPill(tab) }
            }
            .background(Rectangle().fill(OB.card))
            .overlay(Rectangle().stroke(OB.line, lineWidth: 1))
            .frame(width: 320)
            .accessibilityElement(children: .contain)
            .obLabel(progressLabel)
        }
    }

    @ViewBuilder func tabPill(_ tab: OnboardingTab) -> some View {
        let current = flow.step.tab == tab
        let done = flow.step.tab.map { tab.rawValue < $0.rawValue } ?? true
        let content = HStack(spacing: 8) {
            if done && !current {
                Image(systemName: "checkmark").font(.system(size: 9, weight: .bold))
            } else {
                Text("\(tab.number)").font(OB.mono(11, weight: .semibold)).monospacedDigit()
            }
            Text(tab.name).font(.system(size: 12.5, weight: current ? .semibold : .regular)).tracking(0.02)
        }
        .foregroundStyle(current ? OB.actionText : OB.ink2)
        .frame(maxWidth: .infinity, minHeight: 32)
        .background(Rectangle().fill(current ? OB.action : Color.clear))
        if done {
            Button { move { $0.goBack(to: tab) } } label: { content }
                .buttonStyle(OBFocusButton())
                .obControl(tab.name, hint: "Go back to \(tab.name)", value: "Completed")
        } else {
            content.accessibilityElement(children: .ignore).obLabel(tab.name)
                .accessibilityValue(current ? "Current step" : "Upcoming, not available")
                .accessibilityAddTraits(current ? .isSelected : [])
        }
    }

    var progressLabel: String {
        guard let tab = flow.step.tab else { return "All three steps done. Practice, optional." }
        return "Step \(tab.number) of \(OnboardingFlow.tabCount): \(tab.name)"
    }

    var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(copy.title)
                .font(OB.display(titleSize)).tracking(-0.6)
                .foregroundStyle(OB.ink)
                .fixedSize(horizontal: false, vertical: true)
                .obLabel(copy.title)
                .accessibilityAddTraits(.isHeader)
                .accessibilitySortPriority(10)
                .accessibilityFocused($headingFocused)
            Text(copy.subtitle)
                .font(.system(size: subtitleSize))
                .lineSpacing(4)
                .foregroundStyle(OB.ink2)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    var footer: some View {
        HStack(spacing: 14) {
            if flow.canGoBack {
                Button { move { $0.back() } } label: {
                    Label("Back", systemImage: "chevron.left").labelStyle(.titleAndIcon)
                }
                .buttonStyle(OBTextButton())
                .keyboardShortcut(.cancelAction)
                .obControl("Back", hint: "Goes to the previous step. Esc also goes back.")
            }
            Spacer()
            if let note = footerNote {
                Text(note).font(.system(.callout, weight: .medium)).foregroundStyle(OB.ink2)
            }
            if flow.canSkip {
                Button(skipTitle) { skipStep() }
                    .buttonStyle(OBTextButton())
                    .help(skipHint)
                    .obControl(skipTitle, hint: skipHint)
            }
            Button(primaryTitle) { primary() }
                .buttonStyle(OBPrimaryButton())
                .keyboardShortcut(.defaultAction)
                .disabled(!primaryEnabled)
                .obControl(primaryTitle, hint: primaryHint + ". Return also does this.")
        }
    }

    var skipHint: String {
        if flow.step == .agent { return "Use Demo for now. Set up another agent later in Settings." }
        if flow.step == .voice { return "Skip voice for now. Set up a speech model later in Settings > Voice." }
        if let target = flow.skipTarget(facts) { return "Keeps the defaults and goes to \(target.name)" }
        return "Keeps the defaults and finishes setup"
    }

    var skipTitle: String { flow.step == .agent ? "Skip agent setup" : "Skip voice for now" }

    func skipStep() {
        if flow.step == .agent, !agentCanContinue { pick("Demo") }
        if flow.step == .voice, flow.canFinish(facts) {
            if speech.working != nil { speech.cancel() }
            if !state.onboarded || state.onboardingSpeechChoice != nil { selectAppleSpeech() }
            showSuccess()
            return
        }
        move { $0.skip(facts) }
    }

    var footerNote: String? {
        switch flow.step {
        case .agent where !agentCanContinue: return "Pick an agent or try the Demo model to continue."
        case .share where !primaryEnabled: return "Choose an app to share to continue."
        case .voice where !flow.canFinish(facts): return "Review Privacy before finishing setup."
        case .voice where !primaryEnabled: return "Choose a speech option or skip voice."
        case .permissions: return "\(grantedCount) of 3 allowed"
        case .practice where !flow.canFinish(facts): return "Agree to what is sent first"
        default: return nil
        }
    }

    // MARK: - Copy

    struct Copy { let title, subtitle: String }

    var copy: Copy {
        switch flow.step {
        case .agent: return Copy(title: "Pick your agent", subtitle: "Rashy plans every step. Choose the AI it should use.")
        case .share: return Copy(title: "Your privacy, in plain terms", subtitle: "Choose what Rashy can share before continuing.")
        case .permissions:
            return grantedCount == 3
                ? Copy(title: "Privacy: Mac permissions", subtitle: "Rashy has the Mac permissions it needs.")
                : Copy(title: "Privacy: Mac permissions", subtitle: "Allow Rashy to see your screen, hear push-to-talk, and act for you.")
        case .voice: return Copy(title: "Talk to it", subtitle: "Choose how Rashy turns your voice into text. On-device keeps audio on this Mac.")
        case .practice: return Copy(title: "Try it safely", subtitle: "Optional. A practice app, right here; nothing on your Mac is touched.")
        }
    }

    @ViewBuilder var stepBody: some View {
        switch flow.step {
        case .agent: agentStep
        case .share: shareStep
        case .permissions: permissionsStep
        case .voice: voiceStep
        case .practice: practiceStep
        }
    }

    // MARK: - 1b. What is sent

    var shareStep: some View {
        let recipients = state.shownRecipients
        let host = plannerEndpoint.flatMap { URLComponents(string: $0)?.host }
        let shareDetail = state.captureMode == .app ? "the windows and text of the selected app" : "your screen and the text of the app you’re using"
        return VStack(alignment: .leading, spacing: 12) {
            OB.Eyebrow("What is sent, and to whom").obLabel("What is sent, and to whom").accessibilityAddTraits(.isHeader)
            ShareArt(recipient: host ?? (recipients.first ?? "This Mac"), endpoint: plannerEndpoint,
                     privateApp: state.captureMode == .app ? (state.sharedApp ?? "One app") : nil)
            VStack(alignment: .leading, spacing: 8) {
                privacyItem("arrow.up.right", recipients.isEmpty ? "Processed on this Mac" : "Sent to \(Disclosure.list(recipients))",
                            "Rashy uses \(shareDetail) while it’s running.")
                privacyItem("internaldrive", "Stays on this Mac", localPrivacyLine)
                privacyItem("lock.shield", "Never sent during agent detection", "Rashy doesn’t open other tools’ sign-in files to check your account.")
            }
            DisclosureGroup("Read the full statement", isExpanded: Binding(get: { fullStatementOpen || isStatic && showFullStatementInPreview }, set: { fullStatementOpen = $0 })) {
                Text(state.disclosureText)
                    .font(.system(size: 15)).lineSpacing(4).foregroundStyle(OB.ink)
                    .fixedSize(horizontal: false, vertical: true).textSelection(.enabled).obLabel(state.disclosureText)
                    .padding(.top, 8)
            }
            .obControl("Read the full statement", hint: "Shows the complete data-sharing disclosure.")
            Text(onboardingSpeechDisclosure).font(.system(size: 13)).foregroundStyle(OB.ink2)
                .fixedSize(horizontal: false, vertical: true)
            if let new = state.disclosureNewLine {
                Label(new, systemImage: "exclamationmark.circle.fill")
                    .font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.warning)
            }
            OB.Eyebrow("Share").accessibilityAddTraits(.isHeader)
            HStack(alignment: .top, spacing: 8) {
                shareOption(.app, "Private mode: one app", "Share only the app you choose. Everything else is blacked out.")
                shareOption(.screen, "Whole screen", "Share the entire screen, including other visible apps.")
            }
            .accessibilityElement(children: .contain).accessibilityLabel("Choose what to share")
            if state.captureMode == .app { privateAppRow }
            else { Text(Disclosure.privateModeHint).font(.system(size: 13)).foregroundStyle(OB.ink2) }
        }
    }

    var plannerEndpoint: String? {
        let vendor = BrainLaunch.provider(named: state.provider).vendor
        guard let raw = state.brainBaseURL(vendor: vendor), let url = URLComponents(string: raw),
              url.host != nil, url.user == nil, url.password == nil, url.query == nil, url.fragment == nil else { return nil }
        return url.string
    }

    var localPrivacyLine: String {
        var lines = ["On-device speech keeps audio here. The transcript goes with your request."]
        if state.companion.memoryEnabled {
            lines.append(state.shownRecipients.isEmpty
                ? "Memory keeps recent tasks and preferences in ~/.rashy."
                : "Memory is stored in ~/.rashy; a short summary of recent tasks and preferences goes with requests.")
        }
        return lines.joined(separator: " ")
    }

    var onboardingSpeechDisclosure: String {
        if state.onboardingVoiceMode == .cloud { return "Cloud speech can send audio to your configured speech service. If it can’t transcribe your speech, Rashy can fall back to Apple’s on-device recognition." }
        if state.onboardingVoiceMode == .none || state.appleOnlySpeech { return "If no speech model is set up, Rashy uses Apple’s on-device speech recognition when available, unless you choose Cloud. No audio is sent for that." }
        return "If Rashy can’t transcribe speech with your chosen service, it can fall back to Apple’s on-device speech recognition. That fallback doesn’t send audio."
    }


    func privacyItem(_ icon: String, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Image(systemName: icon).font(.system(size: 14)).foregroundStyle(OB.ok).frame(width: 20).accessibilityHidden(true)
            (Text(title + ": ").fontWeight(.semibold).foregroundColor(OB.ink) + Text(detail).foregroundColor(OB.ink2))
                .font(.system(size: 15)).lineSpacing(3).fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    func shareOption(_ scope: CaptureMode, _ title: String, _ detail: String) -> some View {
        let selected = state.captureMode == scope
        return Button { state.captureMode = scope } label: {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: selected ? "largecircle.fill.circle" : "circle").foregroundStyle(selected ? OB.ok : OB.ink2)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).font(.system(size: 15, weight: .semibold)).foregroundStyle(OB.ink)
                    Text(detail).font(.system(size: 13)).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? OB.cardOn : OB.card)
            .overlay(Rectangle().strokeBorder(selected ? OB.focus : OB.ink2.opacity(0.62)))
        }
        .buttonStyle(OBFocusButton())
        .focused($shareFocus, equals: scope)
        .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { _ in
            let other: CaptureMode = scope == .app ? .screen : .app
            state.captureMode = other
            shareFocus = other
            return .handled
        }
        .obControl("Share: \(title)", hint: detail, value: selected ? "Selected" : "Not selected")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    var privateAppRow: some View {
        HStack(spacing: 10) {
            OB.Eyebrow("App to share")
            Group {
                if isStatic {
                    OBFieldLook(text: state.privateApp.isEmpty ? "Pick an app" : state.privateApp, placeholder: state.privateApp.isEmpty,
                                menu: true).frame(width: 220)
                } else {
                    ShDropdown("App to share in Private mode", items: SettingsView.privateAppItems(apps),
                               selection: $state.privateApp, placeholder: "Pick an app")
                        .frame(width: 220)
                }
            }
            .obControl("App to share in Private mode", hint: "Only this app's windows are sent. The rest is blacked out.")
        }
    }

    // MARK: - 2. Permissions

    var axGranted: Bool { previewGrants?[0] ?? perms.accessibility }
    var screenGranted: Bool { previewGrants?[1] ?? perms.screen }
    var micGranted: Bool { previewGrants?[2] ?? (mic.status == .authorized) }
    var grants: [Bool] { [axGranted, screenGranted, micGranted] }
    var grantedCount: Int { grants.filter { $0 }.count }

    struct PermissionInfo {
        let icon, name, why, pane: String
    }

    static let permissionInfo = [
        PermissionInfo(icon: "hand.tap.fill", name: ControlPermission.name(),
                       why: "Press buttons and type for you. Stops the moment you touch the mouse.", pane: "Privacy_Accessibility"),
        PermissionInfo(icon: "rectangle.dashed.badge.record", name: "Screen Recording",
                       why: "See your screen, so it knows where to click.", pane: "Privacy_ScreenCapture"),
        PermissionInfo(icon: "mic.fill", name: "Microphone",
                       why: "Hear you while you hold the talk keys.", pane: "Privacy_Microphone"),
    ]

    @ViewBuilder var permissionsStep: some View {
        let focus = PermissionFocus.rows(grants)
        VStack(spacing: 10) {
            ForEach(0..<3, id: \.self) { i in
                if focus[i] == .done {
                    permissionDone(Self.permissionInfo[i])
                } else {
                    permissionRow(i, current: focus[i] == .current)
                }
            }
        }
        if grantedCount < 3 {
            Text("Not now? Continue, and turn them on later in Settings > Privacy. If macOS asks to quit and reopen, setup comes back here.")
                .font(.callout).foregroundStyle(OB.ink2).padding(.top, 12).fixedSize(horizontal: false, vertical: true)
        }
    }

    /// An allowed permission, folded to one line.
    func permissionDone(_ p: PermissionInfo) -> some View {
        HStack(spacing: 12) {
            Image(systemName: p.icon).font(.system(size: 14, weight: .semibold)).foregroundStyle(OB.ink2)
                .frame(width: 28).accessibilityHidden(true)
            Text(p.name).font(.system(.body, weight: .semibold)).foregroundStyle(OB.ink)
            Spacer()
            OBStatusTag(on: true, onText: "Granted")
        }
        .padding(.horizontal, 14).padding(.vertical, 8)
        .background(Rectangle().fill(OB.card))
        .overlay(Rectangle().stroke(OB.ok, lineWidth: 1.5))
        .accessibilityElement(children: .ignore)
        .obLabel("\(p.name): granted")
    }

    func permissionRow(_ i: Int, current: Bool) -> some View {
        let p = Self.permissionInfo[i]
        let isMic = i == 2
        let button = "Grant"
        return HStack(spacing: 14) {
            Image(systemName: p.icon).font(.system(size: 17, weight: .semibold)).foregroundStyle(OB.ink)
                .frame(width: 40, height: 40)
                .background(Rectangle().fill(OB.surface))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(p.name).font(OB.display(20)).foregroundStyle(OB.ink)
                Text(p.why).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                if isMic, let note = micNote { Text(note).font(.system(.callout, weight: .semibold)).foregroundStyle(OB.ink) }
                if i == 0, let note = ControlPermission.note() {
                    Text(note).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            OBStatusTag(on: false, offText: "Not granted")
                .accessibilityElement(children: .ignore)
                .obLabel("\(p.name): not allowed yet")
            Button(button) {
                if isMic {
                    Task { await mic.resolve { PermissionsModel.open(p.pane) } }
                } else {
                    PermissionsModel.open(p.pane)
                }
            }
            .buttonStyle(OBSecondaryButton())
            .disabled(isMic && mic.requesting)
            .obControl("Grant \(p.name)",
                       hint: isMic && mic.status == .notDetermined ? "macOS asks you once" : "Opens Privacy & Security > \(p.name). Turn on Rashy there.")
        }
        .padding(14)
        .background(Rectangle().fill(current ? OB.cardOn : OB.card))
        .overlay(Rectangle().stroke(current ? OB.action : OB.line, lineWidth: current ? 2 : 1))
    }

    var micNote: String? {
        switch mic.status {
        case .denied: return "Turn on Rashy in Privacy & Security > Microphone."
        case .restricted: return "Your Mac restricts microphone access."
        default: return nil
        }
    }

    // MARK: - Practice (optional)

    @ViewBuilder var practiceStep: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                Button { runGuide() } label: {
                    Label(guide == .idle ? "Show me" : "Run again", systemImage: "play.fill").labelStyle(.titleAndIcon)
                }
                .buttonStyle(OBSecondaryButton())
                .disabled(guide.running)
                .obControl(guide == .idle ? "Show me" : "Run again",
                           hint: "Rashy searches a practice directory in the picture above. Nothing on your Mac is touched.")
                Text(guide.caption).font(.system(.body, weight: .medium)).foregroundStyle(OB.ink2)
                    .obLabel("Practice: \(guide.caption)")
            }
            HStack(spacing: 10) {
                Button(hasKey ? "Or try a dry run on your own screen" : "Or try \u{201C}\(AppState.instantDemoText)\u{201D} on your screen") {
                    hasKey ? state.runDemo() : state.runInstantDemo()
                }
                .buttonStyle(OBTextButton(accent: true))
                .disabled(!flow.maySend(facts) || state.demo == .running)
                .obControl(hasKey ? "Try a dry run on your own screen" : "Try \(AppState.instantDemoText) on your screen",
                           hint: "Dry run: Rashy looks and plans on your real screen, and clicks nothing. Uses the model you picked.")
                if let line = demoLine { Text(line).font(.callout).foregroundStyle(OB.ink2).lineLimit(2) }
            }
            HStack(spacing: 12) {
                OB.Eyebrow("Mode")
                OBSegments(label: "Mode", options: [(InputMode.background, "Background: acts for you"),
                                                    (.guide, "Guide: points, you click")],
                           selection: $state.mode)
            }
            VStack(alignment: .leading, spacing: 6) {
                safetyRow(lead: HStack(spacing: 4) { OBKeycap(text: "esc", small: true); OBKeycap(text: "esc", small: true) },
                          text: "Press Esc twice to stop everything, any time.",
                          spoken: "Press Escape twice to stop everything, any time.")
                safetyRow(lead: Image(systemName: "hand.raised.fill").font(.system(size: 16, weight: .semibold)).foregroundStyle(OB.ink),
                          text: state.confirmRisky
                            ? "It asks first before sends, deletes, purchases, payments and passwords."
                            : "Asking first is off. Turn it on in Settings > Safety.")
            }
            VStack(spacing: 10) {
                OBSwitch(title: "Open Rashy at login", detail: launchNote,
                         isOn: Binding(get: { launchAtLogin }, set: { on in
                             state.loginItem.set(on)
                             launchAtLogin = state.loginItem.isOn
                             launchNote = state.loginItem.note
                         }), hint: "Starts Rashy when you log in")
                OBSwitch(title: "Remember my recent tasks", detail: "Kept on this Mac. A short summary goes with each request.",
                         isOn: $state.companion.memoryEnabled, hint: "Memory of your recent tasks and stated preferences")
            }
            .padding(12)
            .background(Rectangle().fill(OB.card))
            openLine
        }
    }

    func safetyRow<Lead: View>(lead: Lead, text: String, spoken: String? = nil) -> some View {
        HStack(spacing: 12) {
            lead.frame(width: 78, alignment: .leading).accessibilityHidden(true)
            Text(text).font(.system(.body, weight: .semibold)).foregroundStyle(OB.ink)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .ignore)
        .obLabel(spoken ?? text)
    }

    /// How to open the command box later, also when the menu-bar icon hides behind the notch.
    /// Only a shortcut that works on this Mac is offered; a clash is said plainly.
    var openLine: some View {
        let open = state.workingOpenShortcut
        let fallback = "Open Rashy any time from its menu-bar icon, or open the app again from Finder."
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                if let open { OBKeycap(text: open.display) }
                Text(open == nil ? fallback : "opens Rashy from any app, even when its menu-bar icon is hidden.")
                    .font(.system(.body, weight: .semibold)).foregroundStyle(OB.ink)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let note = state.openShortcutNote {
                Label(note, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout).foregroundStyle(OB.ink)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .ignore)
        .obLabel((open.map { "Press \($0.words) to open Rashy from any app, even when its menu-bar icon is hidden." }
                  ?? fallback) + (state.openShortcutNote.map { " " + $0 } ?? ""))
    }

    var demoLine: String? {
        switch state.demo {
        case .idle: return nil
        case .running: return state.brainNote ?? "Planning on your screen"
        case .done(let n, _): return state.demoInstant ? "Ran instantly. Dry run, nothing moved." : "Planned \(n) step\(n == 1 ? "" : "s"). Nothing was clicked."
        case .failed(let why): return why
        }
    }

    func runGuide() {
        guideTask?.cancel()
        guideTask = Task { @MainActor in
            for phase in GuidePhase.script {
                withAnimation(reduceMotion ? nil : .spring(response: 0.6, dampingFraction: 0.8)) { guide = phase }
                AccessibilityNotification.Announcement(phase.caption).post()
                do { try await Task.sleep(for: .milliseconds(reduceMotion ? 700 : 1100)) } catch { return }
            }
            if state.voiceOn { state.playTestReply("Found one result: Jev Lindqvist.") }
        }
    }

    // MARK: - Hero art

    @ViewBuilder var hero: some View {
        ZStack {
            OB.sky
            switch flow.step {
            case .agent, .voice: EmptyView()
            case .share: EmptyView()
            case .permissions: PermissionsArt(granted: grants)
            case .practice: PracticeStage(phase: guide, character: state.companionCharacter)
            }
        }
    }
}

/// A button style chosen at run time (the current permission is the primary one).
struct AnyButtonStyle: ButtonStyle {
    private let make: (Configuration) -> AnyView
    init<S: ButtonStyle>(_ style: S) { make = { AnyView(style.makeBody(configuration: $0)) } }
    func makeBody(configuration: Configuration) -> some View { make(configuration) }
}

// MARK: - The practice run

/// The scripted first try: Background mode on a practice directory drawn in
/// the window. No model, no capture, no event is posted.
enum GuidePhase: Int, CaseIterable {
    case idle, asked, clickField, typing, pressSearch, done

    static let script: [GuidePhase] = [.asked, .clickField, .typing, .pressSearch, .done]

    var running: Bool { self != .idle && self != .done }

    var caption: String {
        switch self {
        case .idle: return "Watch it search a practice app."
        case .asked: return "You said: search the directory for Jev."
        case .clickField: return "Clicking the search field"
        case .typing: return "Typing Jev"
        case .pressSearch: return "Pressing Search"
        case .done: return "Done. Your pointer never moved."
        }
    }
}

// MARK: - Environment

private struct OnboardingStaticKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    /// True while rendering onboarding to PNG: AppKit-backed controls are
    /// drawn as lookalikes, which ImageRenderer can draw.
    var onboardingStatic: Bool {
        get { self[OnboardingStaticKey.self] }
        set { self[OnboardingStaticKey.self] = newValue }
    }
}

/// A text field or menu drawn in SwiftUI (PNG renderer only).
struct OBFieldLook: View {
    let text: String
    var placeholder = false
    var mono = false
    var menu = false
    var body: some View {
        HStack {
            Text(text).font(mono ? .system(.body, design: .monospaced) : .body)
                .foregroundStyle(placeholder ? OB.ink2 : OB.ink).lineLimit(1)
            Spacer(minLength: 4)
            if menu { Image(systemName: "chevron.up.chevron.down").font(.system(size: 10, weight: .semibold)).foregroundStyle(OB.ink2) }
        }
        .padding(.horizontal, 8).frame(height: 26)
        .background(Rectangle().fill(OB.surface))
        .overlay(Rectangle().stroke(OB.line, lineWidth: 1))
    }
}
