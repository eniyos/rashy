import RashyClient
import RashyCore
import SwiftUI

enum OnboardingVoiceMode { case none, onDevice, cloud }

extension OnboardingView {
    var voiceStep: some View {
        VStack(alignment: .leading, spacing: 16) {
            speechModelList
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    talkKeycaps
                    Spacer(minLength: 8)
                    Button("Change") { showTalkShortcut = true }.buttonStyle(OBTextButton(accent: true))
                        .obControl("Change talk shortcut", hint: "Edit the push-to-talk shortcut in Voice settings.")
                }
                .sheet(isPresented: $showTalkShortcut) {
                    VStack(alignment: .leading, spacing: 16) {
                        Text("Voice shortcut").font(OB.display(24)).accessibilityAddTraits(.isHeader)
                        SettingsView(state: state).talkShortcutRecorder
                        Button("Done") { showTalkShortcut = false }.buttonStyle(OBPrimaryButton()).keyboardShortcut(.cancelAction)
                    }.padding(24).frame(width: 460).background(OB.surface)
                }
                micTestRow
            }
            replySwitch
            if state.voiceOn {
                HStack(spacing: 12) {
                    OBSegments(label: "Reply voice", options: [(SpeechSettings.Engine.system, "On this Mac"), (.openai, "OpenAI")],
                               selection: Binding(get: { state.voiceEngine }, set: { e in
                                   state.voiceEngine = e
                                   state.voiceName = ""
                               }))
                    Button { state.playTestReply() } label: {
                        Label("Play a test reply", systemImage: "speaker.wave.2.fill").labelStyle(.titleAndIcon)
                    }
                    .buttonStyle(OBSecondaryButton())
                    .obControl("Play a test reply", hint: "Speaks one sample line in the chosen voice. No microphone needed.")
                }
                Text(voiceNote).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .onAppear { if !isStatic, speech.working == nil { speech.refresh() } }
    }

    @ViewBuilder var replySwitch: some View {
        let detail = "Off by default. Answers are always written on screen."
        if isStatic {
            OBSwitch(title: "Also speak replies", detail: detail, isOn: $state.voiceOn,
                     hint: "Reads answers aloud as well as showing them on screen.")
        } else {
            Toggle(isOn: $state.voiceOn) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Also speak replies").font(.system(size: 15, weight: .semibold))
                    Text(detail).font(.system(size: 13)).foregroundStyle(OB.ink2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
                .onTapGesture { state.voiceOn.toggle() }
            }
            .toggleStyle(.switch)
            .obControl("Also speak replies", hint: "Reads answers aloud as well as showing them on screen.", value: state.voiceOn ? "On" : "Off")
        }
    }

    var talkKeycaps: some View {
        HStack(spacing: 8) {
            Text("Hold").font(.system(size: 15))
            if state.companion.talk == .defaultTalk {
                OBKeycap(text: "⌃ control", small: true)
                Text("+")
                OBKeycap(text: "space", small: true)
            } else { OBKeycap(text: state.companion.talk.display, small: true) }
            Text("to talk, in any app.").font(.system(size: 15))
        }
        .accessibilityElement(children: .ignore)
        .obLabel("Hold \(state.companion.talk.words) to talk, in any app.")
    }

    var successPage: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label("Setup complete", systemImage: "checkmark.circle.fill")
                .font(OB.display(titleSize)).foregroundStyle(OB.ok).accessibilityAddTraits(.isHeader)
            talkKeycaps
            Text("Open Rashy to type a task, or use the talk shortcut when you’re ready.")
                .font(.system(size: 15)).foregroundStyle(OB.ink2)
            Spacer()
            HStack {
                Button("Practice first") {
                    setupComplete = false
                    move { $0.next(facts) }
                }
                .buttonStyle(OBTextButton()).obControl("Practice first", hint: "Opens the optional practice page.")
                Spacer()
                Button("Open Rashy") { complete() }.buttonStyle(OBPrimaryButton()).keyboardShortcut(.defaultAction)
                    .obControl("Open Rashy", hint: "Closes setup and opens the Rashy command box.")
            }
        }
        .padding(40).padding(.top, 16)
    }

    var micTestRow: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Button(micTest.armed ? "End test" : "Try it") {
                    if micTest.armed { stopMicTest() }
                    else {
                        micTest.arm(device: state.chosenMicrophone, locale: SpeechFallback.locale(voiceLanguage: state.voiceLanguage))
                        state.onboardingMicTest = micTest
                    }
                }
                .buttonStyle(OBSecondaryButton())
                .obControl(micTest.armed ? "End microphone test" : "Try your microphone", hint: "Hold your talk shortcut to record. This test stays on this Mac and won’t run a task.")
                if micTest.armed {
                    ShProgress("Microphone level", value: micTest.level, height: 6).frame(maxWidth: 180)
                }
            }
            Text(micTest.note ?? "Test your microphone and shortcut without sending audio or running a task.")
                .font(.system(size: 13)).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
            if let transcript = micTest.transcript {
                Text(transcript).font(.system(size: 15)).textSelection(.enabled).accessibilityLabel("Heard: \(transcript)")
            }
        }
    }

    func stopMicTest() {
        micTest.stop()
        if state.onboardingMicTest === micTest { state.onboardingMicTest = nil }
    }

    var voiceNote: String {
        if state.voiceEngine == .system { return "Spoken on this Mac. Nothing leaves it." }
        return state.keyIsSaved("OPENAI_API_KEY")
            ? "Each reply's text goes to OpenAI." : "Needs an OpenAI key. Until then it speaks on this Mac."
    }

    var recommendedModel: String {
        #if arch(arm64)
        LocalSpeechModel.defaultID
        #else
        "whisper:small"
        #endif
    }

    var speechModelList: some View {
        VStack(alignment: .leading, spacing: 8) {
            OB.Eyebrow("Speech to text").obLabel("Speech to text").accessibilityAddTraits(.isHeader)
            if !speech.available || speech.needsRuntime {
                VStack(alignment: .leading, spacing: 8) {
                    Text(!speech.available
                         ? "On-device speech models aren’t available yet because Rashy’s engine needs Python 3.12 or 3.13."
                         : "This installation doesn’t include on-device speech models. The Rashy installer includes them.")
                        .font(.system(size: 13)).foregroundStyle(OB.warning).fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        Link("Fix this", destination: URL(string: "https://github.com/eniyos/rashy/blob/main/docs/onboarding.md")!)
                            .obControl("Fix on-device speech", hint: "Opens Rashy’s setup instructions in your browser.")
                        Button("Use cloud for now") { chooseCloudSpeech() }.buttonStyle(OBTextButton(accent: true))
                            .obControl("Use cloud for now", hint: "Voice audio can leave this Mac for the configured speech service.")
                    }
                }
            }
            VStack(spacing: 0) {
                ForEach(LocalSpeechModel.all) { model in
                    speechRow(model)
                    Rectangle().fill(OB.line).frame(height: 1)
                }
                cloudRow
            }
            .background(OB.card).overlay(Rectangle().strokeBorder(OB.line))
            .accessibilityElement(children: .contain).accessibilityLabel("Choose one speech option")
            Text(speechNote)
                .font(.system(size: 13)).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
        }
    }

    var speechNote: String {
        if speech.working != nil { return "Download continues in the background. Until it’s ready, Rashy uses Apple’s on-device speech where available." }
        if state.voiceKeptLocal { return "Live mode stays off. The text of what you say still goes with your request." }
        return "Nothing downloads until you pick a model. You can set up a model later in Settings > Voice."
    }

    func speechRow(_ model: LocalSpeechModel) -> some View {
        let status = speech.state(model.id)
        let selected = state.onboardingSpeechChoice == model.id
        let usable = speech.available && !speech.needsRuntime
        let detail = model.note.replacingOccurrences(of: "Recommended. ", with: "")
        let action: String = switch status {
        case .ready: selected ? "In use" : "Ready"
        case .missing: "Download"
        case .failed: "Retry"
        case .checking: usable ? "Checking…" : "Unavailable"
        case .unavailable: "Unavailable"
        case .downloading: "Downloading"
        }
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Button { selectSpeechModel(model) } label: {
                    HStack(spacing: 8) {
                        radio(selected)
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                Text(model.name).font(.system(size: 15, weight: .semibold)).foregroundStyle(OB.ink)
                                Text(model.size).font(OB.mono(12)).foregroundStyle(OB.ink2)
                                if model.id == recommendedModel {
                                    Text("Recommended").font(.system(size: 12, weight: .medium)).foregroundStyle(OB.ok)
                                        .padding(.horizontal, 6).padding(.vertical, 2).background(OB.cardOn)
                                }
                            }
                            Text(detail).font(.system(size: 13)).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 0)
                        Text(usable ? action : "Unavailable").font(.system(size: 13, weight: .semibold)).foregroundStyle(usable ? OB.ok : OB.ink2)
                    }
                    .padding(.vertical, 4).contentShape(Rectangle())
                }
                .buttonStyle(OBFocusButton())
                .disabled(!usable || status == .checking || status == .unavailable || (speech.working != nil && !selected && status != .ready))
                .focused($speechFocus, equals: model.id)
                .onKeyPress(keys: [.upArrow, .downArrow]) { key in moveSpeechFocus(from: model.id, forward: key.key == .downArrow) }
                .obControl((status == .missing ? "Download " : "") + model.name, hint: "\(model.size). \(detail)", value: selected ? "Selected, \(action)" : action)
                .accessibilityAddTraits(selected ? .isSelected : [])
                if case .downloading = status {
                    Button("Cancel") {
                        speech.cancel()
                        if selected { selectAppleSpeech() }
                    }.buttonStyle(OBTextButton())
                        .obControl("Cancel \(model.name) download", hint: "Stops the download and keeps audio on this Mac.")
                }
            }
            if case .downloading(let progress) = status {
                HStack(spacing: 8) {
                    ShProgress("Download progress", value: progress, height: 6).frame(width: 140)
                    Text(speech.downloadDetail(progress)).font(OB.mono(12)).foregroundStyle(OB.ink2)
                }.padding(.leading, 24)
            } else if case .failed(let reason) = status {
                Text(reason).font(.system(size: 13)).foregroundStyle(OB.warning).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(selected ? OB.cardOn : Color.clear)
    }

    var cloudRow: some View {
        let selected = state.onboardingVoiceMode == .cloud
        return Button { chooseCloudSpeech() } label: {
            HStack(spacing: 8) {
                radio(selected)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Cloud").font(.system(size: 15, weight: .semibold)).foregroundStyle(OB.ink)
                    Text("No download. Audio goes to the configured speech service when it’s available.")
                        .font(.system(size: 13)).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                Label("Sends your voice to the cloud", systemImage: "exclamationmark.triangle")
                    .font(.system(size: 12, weight: .semibold)).foregroundStyle(OB.warning)
            }.padding(.horizontal, 12).padding(.vertical, 10)
        }
        .buttonStyle(OBFocusButton())
        .background(selected ? OB.cardOn : Color.clear)
        .focused($speechFocus, equals: "cloud")
        .onKeyPress(keys: [.upArrow, .downArrow]) { key in moveSpeechFocus(from: "cloud", forward: key.key == .downArrow) }
        .obControl("Cloud speech to text", hint: "Sends your voice to the cloud. No download.", value: selected ? "Selected" : "Not selected")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    func radio(_ selected: Bool) -> some View {
        Image(systemName: selected ? "largecircle.fill.circle" : "circle")
            .foregroundStyle(selected ? OB.ok : OB.ink2).accessibilityHidden(true)
    }

    func moveSpeechFocus(from id: String, forward: Bool) -> KeyPress.Result {
        let ids = (speech.available && !speech.needsRuntime ? LocalSpeechModel.all.filter {
            let status = speech.state($0.id)
            return status != .checking && status != .unavailable && (speech.working == nil || status == .ready || speech.working == $0.id)
        }.map(\.id) : []) + ["cloud"]
        guard let index = ids.firstIndex(of: id) else { return .ignored }
        speechFocus = ids[(index + ids.count + (forward ? 1 : -1)) % ids.count]
        return .handled
    }

    func chooseCloudSpeech() {
        state.onboardingSpeechChoice = "cloud"
        state.speechModel = ""
        if state.voiceLocal { state.setVoiceLocal(false) }
        state.applyBrainSettings()
    }

    func selectAppleSpeech() {
        state.onboardingSpeechChoice = "apple"
        state.speechModel = ""
        if state.voiceLocal { state.setVoiceLocal(false) }
        state.applyBrainSettings()
    }

    func selectSpeechModel(_ model: LocalSpeechModel) {
        switch speech.state(model.id) {
        case .ready:
            state.onboardingSpeechChoice = model.id
            state.speechModel = model.id
            state.applyBrainSettings()
        case .missing, .failed:
            guard speech.working == nil else { return }
            state.onboardingSpeechChoice = model.id
            state.speechModel = ""
            if state.voiceLocal { state.setVoiceLocal(false) }
            state.applyBrainSettings()
            speech.install(model.id) { [weak state] in
                guard let state, state.onboardingSpeechChoice == model.id else { return }
                state.speechModel = model.id
            }
        default: break
        }
    }
}
