import AppKit
import RashyClient
import RashyCore
import SwiftUI

/// `RashyApp --render-onboarding DIR`: every onboarding screen to PNG with
/// SwiftUI's ImageRenderer, light and dark, at 2x. Needs no visible screen,
/// no window server capture, no brain, no microphone. A throwaway Keychain
/// service is used so no real key is read, and settings live in a throwaway suite.
@MainActor
enum OnboardingRender {
    struct Shot {
        let name: String
        let step: OnboardingStep
        var guide: GuidePhase = .idle
        /// Accessibility, Screen Recording, Microphone; nil = this Mac's real state.
        var grants: [Bool]? = [true, false, false]
        /// The speech installer as shown (no brain is asked).
        var speech: SpeechInstall = OnboardingRender.speech()
        var keyCheck: KeyCheckPhase = .idle
        var manualOpen: Bool?
        var speechAvailable = true
        var setup: (AppState) -> Void = { _ in }
    }

    /// `--shot onboarding-<name>`; the old seven-page names still work.
    nonisolated static func step(named n: String) -> OnboardingStep {
        switch n {
        case "share": return .share
        case "permissions": return .permissions
        case "voice": return .voice
        case "modes", "try", "practice": return .practice
        default: return .agent  // "", "agent", "model"
        }
    }

    /// Fake accounts for the agent page: no CLI runs while rendering.
    static func accounts(_ signedIn: [AgentCLI]) -> [AgentCLI: AgentAccount] {
        Dictionary(uniqueKeysWithValues: AgentCLI.allCases.map { ($0, signedIn.contains($0) ? .signedIn : .missing) })
    }

    /// A fake installer state: `ready` installed, `downloading` at `progress`.
    nonisolated static func speech(ready: [String] = [], downloading: String? = nil, progress: Double = 0) -> SpeechInstall {
        var s = SpeechInstall()
        for m in LocalSpeechModel.all { s.status(line: "\(m.id) \(ready.contains(m.id) ? "ready" : "missing")") }
        if let downloading, s.begin(downloading) { s.install(line: "progress \(progress)") }
        return s
    }

    static let shots: [Shot] = [
        Shot(name: "1-agent-needs-key", step: .agent) { s in
            s.agentAccounts = accounts([.claude])
        },
        Shot(name: "1-agent-usable", step: .agent) { s in
            s.agentAccounts = accounts([.codex, .claude])
            s.chatgptSignIn = .chatgpt
            s.provider = ChatGPTPlan.providerName
            s.model = "default"
        },
        Shot(name: "1-agent-manual", step: .agent, keyCheck: .done(.refused)) { s in
            s.agentAccounts = accounts([])
            s.provider = "Anthropic"
            s.model = BrainLaunch.provider(named: "Anthropic").defaultModel
        },
        Shot(name: "1-agent-checking", step: .agent) { s in
            s.agentAccounts = Dictionary(uniqueKeysWithValues: AgentCLI.allCases.map { ($0, AgentAccount.checking) })
        },
        Shot(name: "2-privacy-whole-screen", step: .share) { s in
            s.applyCustomEndpoint(CustomEndpoint(baseURL: "https://api.gmi-serving.com/v1", model: "vision-model"))
        },
        Shot(name: "1-share-private", step: .share) { s in s.captureMode = .app; s.privateApp = "Safari" },
        Shot(name: "2-permissions", step: .permissions),
        Shot(name: "2-permissions-none", step: .permissions, grants: [false, false, false]),
        Shot(name: "2-permissions-all", step: .permissions, grants: [true, true, true]),
        Shot(name: "3-voice-no-selection", step: .voice),
        Shot(name: "3-voice-downloading", step: .voice,
             speech: speech(ready: ["whisper:small"], downloading: LocalSpeechModel.defaultID, progress: 0.68)) { s in
            s.onboardingSpeechChoice = LocalSpeechModel.defaultID
        },
        Shot(name: "3-voice-python-missing", step: .voice, speechAvailable: false),
        Shot(name: "3-voice-cloud-selected", step: .voice) { s in s.onboardingSpeechChoice = "cloud" },
        Shot(name: "3-voice-ready", step: .voice, speech: speech(ready: [LocalSpeechModel.defaultID])) { s in
            s.speechModel = LocalSpeechModel.defaultID
            s.onboardingSpeechChoice = LocalSpeechModel.defaultID
            s.voiceOn = true
        },
        Shot(name: "4-practice", step: .practice),
        Shot(name: "4-practice-asked", step: .practice, guide: .asked),
        Shot(name: "4-practice-clickfield", step: .practice, guide: .clickField),
        Shot(name: "4-practice-typing", step: .practice, guide: .typing),
        Shot(name: "4-practice-presssearch", step: .practice, guide: .pressSearch),
        Shot(name: "4-practice-done", step: .practice, guide: .done),
    ]

    /// A fresh state shaped like a first launch: OpenAI picked, no key, Live
    /// off, consent given (so the later steps show their normal state).
    static func reset(_ s: AppState) {
        s.keyIsSaved = { _ in false }  // a first launch: no key saved, no Keychain read
        s.provider = "OpenAI"
        s.model = "gpt-6-luna"
        s.chatgptSignIn = .missing
        s.agentAccounts = accounts([])
        s.speechModel = ""
        s.onboardingSpeechChoice = nil
        s.captureMode = .screen
        s.privateApp = ""
        s.mode = .background
        s.voiceOn = false
        s.voiceEngine = .system
        s.voiceLocal = false
        s.confirmRisky = true
        s.demo = .idle
        s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: false)))
    }

    static func run(to dir: String) -> Bool {
        KeychainStore.service = "\(Identity.bundleID).onboarding-render"
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        // Settings in a throwaway suite, removed afterwards: the user's own are never read or written.
        guard let store = UserDefaults(suiteName: suite) else { return false }
        store.removePersistentDomain(forName: suite)
        AppState.store = store
        HistoryStore.enabled = false
        defer { store.removePersistentDomain(forName: suite) }
        let state = AppState.shared
        var ok = true
        for shot in shots {
            for scheme in [ColorScheme.dark] {
                reset(state)
                shot.setup(state)
                let appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                app.appearance = appearance
                let view = OnboardingView(state: state, flow: .walked(to: shot.step), guide: shot.guide,
                                          previewGrants: shot.grants, speechPreview: shot.speech,
                                          keyCheck: shot.keyCheck, manualOpen: shot.manualOpen, speechAvailable: shot.speechAvailable)
                    .frame(width: OnboardingView.size.width, height: OnboardingView.size.height)
                    .environment(\.onboardingStatic, true)
                    .environment(\.colorScheme, scheme)
                let r = ImageRenderer(content: view)
                r.scale = 2
                var image: CGImage?
                (appearance ?? NSAppearance.currentDrawing()).performAsCurrentDrawingAppearance { image = r.cgImage }
                let file = out.appendingPathComponent("\(shot.name)-\(scheme == .dark ? "dark" : "light").png")
                guard let image, let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]),
                      (try? png.write(to: file)) != nil else {
                    print("failed \(file.path)")
                    ok = false
                    continue
                }
                print(file.path)
            }
        }
        return ok
    }

    static let suite = "\(Identity.bundleID).onboarding-render"
}
