import Foundation
import RashyClient
import RashyCore
import Testing
@testable import RashyApp

/// The app side of the Custom endpoint: prefs, brain launch settings,
/// disclosure naming, readiness and the invalid-endpoint and unreadable-key
/// guards. No Keychain item is touched: `keyIsSaved` and `brainKeys` are stubs.
@MainActor
@Suite struct CustomEndpointSettingsTests {
    static let remote = CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "org/vision:8b")
    static let normalizedRemote = CustomEndpoint(baseURL: "https://gpu.example/v1", model: "org/vision:8b")

    final class Harness {
        let state: AppState
        let defaults: UserDefaults
        let suite: String
        var readiness: [InputReadiness.Status] = []

        init(state: AppState, defaults: UserDefaults, suite: String) {
            self.state = state
            self.defaults = defaults
            self.suite = suite
        }
    }

    func makeState(provider: String = "OpenAI", model: String? = nil) -> Harness {
        let suite = "\(Identity.bundleID).custom-endpoint-tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defaults.removePersistentDomain(forName: suite)
        defaults.set(provider, forKey: "provider")
        defaults.set(model ?? (provider == "OpenAI" ? "gpt-6-luna" : ""), forKey: "model")
        let state = AppState(store: defaults)
        state.keyIsSaved = { _ in false }
        state.brainKeys = { _ in [:] }
        state.readPermissions = { InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed) }
        state.showDisclosure = {}
        state.ensureBrain = { _, _ in }
        state.autoStartBrain = true
        state.brainURL = "ws://127.0.0.1:8765/v1/session"
        state.quietSessions = true
        return Harness(state: state, defaults: defaults, suite: suite)
    }

    @Test func applyPersistsNormalizesAndRestartsOnlyOnChange() throws {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        var applied = 0
        h.state.applyBrainSettings = { applied += 1 }

        h.state.applyCustomEndpoint(CustomEndpoint(baseURL: "", model: "not-ready"))
        #expect(applied == 0)
        #expect(h.state.provider == "OpenAI")
        #expect(h.state.selectedCustomEndpoint == nil)

        // The Custom provider with no valid endpoint: guarded, no key needed.
        h.state.provider = "Custom endpoint"
        h.state.model = ""
        #expect(h.state.customEndpointProblem == "Enter a valid base URL and model ID in Settings > Models.")
        #expect(h.state.missingKey == "Enter a valid base URL and model ID in Settings > Models.")
        #expect(h.state.modelKeyStatus == "not-needed")

        let endpoint = Self.remote
        h.state.applyCustomEndpoint(endpoint)
        #expect(applied == 1)
        #expect(h.state.provider == "Custom endpoint")
        #expect(h.state.model == "org/vision:8b")
        #expect(h.state.customEndpoint == Self.normalizedRemote)
        #expect(h.state.selectedCustomEndpoint == Self.normalizedRemote)
        #expect(h.state.brainProviderSpec == "openai-compatible:org/vision:8b")
        #expect(h.state.missingKey == nil)
        #expect(h.state.customEndpointProblem == nil)
        #expect(h.state.modelKeyStatus == "not-needed")
        let stored = try #require(h.defaults.dictionary(forKey: "customEndpoint"))
        #expect(stored["baseURL"] as? String == "https://gpu.example/v1")
        #expect(stored["model"] as? String == "org/vision:8b")
        #expect(h.defaults.string(forKey: "provider") == "Custom endpoint")
        #expect(h.defaults.string(forKey: "model") == "org/vision:8b")

        // The key is optional, but a saved key is reported as saved.
        h.state.keyIsSaved = { $0 == Self.normalizedRemote.keychainAccount }
        #expect(h.state.modelKeyStatus == "saved")
        h.state.keyIsSaved = { _ in false }
        #expect(h.state.modelKeyStatus == "not-needed")

        // Applying the same normalized endpoint again changes nothing and restarts nothing.
        h.state.applyCustomEndpoint(CustomEndpoint(baseURL: "https://gpu.example/v1///", model: " org/vision:8b "))
        #expect(applied == 1)
        h.state.applyCustomEndpoint(CustomEndpoint(baseURL: "https://gpu.example/v2/", model: "org/vision:8b"))
        #expect(applied == 2)
        #expect(h.state.brainProviderSpec == "openai-compatible:org/vision:8b")
    }

    @Test func reloadRestoresTheCustomProviderAndSettingsSelection() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        h.state.applyCustomEndpoint(Self.remote)
        #expect(h.state.provider == "Custom endpoint")

        let reloaded = AppState(store: h.defaults)
        reloaded.applyBrainSettings = {}
        reloaded.keyIsSaved = { _ in false }
        #expect(reloaded.provider == "Custom endpoint")
        #expect(reloaded.model == "org/vision:8b")
        #expect(reloaded.customEndpoint == Self.normalizedRemote)
        #expect(reloaded.selectedCustomEndpoint == Self.normalizedRemote)
        #expect(reloaded.brainProviderSpec == "openai-compatible:org/vision:8b")

        var applied = 0
        reloaded.applyBrainSettings = { applied += 1 }
        reloaded.selectSettingsProvider("Demo")
        #expect(reloaded.provider == "Demo" && reloaded.model == "demo")
        reloaded.selectSettingsProvider(CustomEndpoint.providerName)
        #expect(reloaded.provider == "Custom endpoint")
        #expect(reloaded.model == "org/vision:8b")
        #expect(reloaded.brainProviderSpec == "openai-compatible:org/vision:8b")
        #expect(applied == 1)
        // Selecting it again while it is already selected does not restart.
        reloaded.selectSettingsProvider(CustomEndpoint.providerName)
        #expect(applied == 1)
    }

    @Test func reloadKeepsTheSavedModelWhenOnlyTheModelFieldWasStored() {
        let suite = "\(Identity.bundleID).custom-endpoint-tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("Custom endpoint", forKey: "provider")
        defaults.set("saved/model", forKey: "model")
        defaults.set(["baseURL": "https://gpu.example/v1", "model": ""], forKey: "customEndpoint")
        let state = AppState(store: defaults)
        #expect(state.model == "saved/model")
        #expect(state.customEndpoint == CustomEndpoint(baseURL: "https://gpu.example/v1", model: "saved/model"))
        #expect(state.selectedCustomEndpoint == CustomEndpoint(baseURL: "https://gpu.example/v1", model: "saved/model"))
        #expect(state.brainProviderSpec == "openai-compatible:saved/model")
    }

    @Test func selectingCustomWithAnEmptySavedEndpointShowsTheFieldsWithoutRestarting() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        var applied = 0
        h.state.applyBrainSettings = { applied += 1 }
        #expect(h.state.customEndpoint == CustomEndpoint())
        h.state.selectSettingsProvider(CustomEndpoint.providerName)
        #expect(h.state.provider == "Custom endpoint")
        #expect(h.state.model == "")
        #expect(applied == 0)
        #expect(h.state.selectedCustomEndpoint == nil)
        #expect(h.state.customEndpointProblem != nil)
    }

    @Test func recipientsAndNotesNameTheEndpointHostAndDeduplicate() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        h.state.applyCustomEndpoint(Self.remote)
        let host = "the custom endpoint at https://gpu.example/v1"
        #expect(h.state.recipients(includeLive: false).filter { $0.contains("custom endpoint") } == [host])
        #expect(h.state.notesRecipient == host)
        h.state.brainReportsSpecs = ["openai-compatible:org/vision:8b"]
        #expect(h.state.recipients(includeLive: false).filter { $0 == host }.count == 1)
        #expect(h.state.externalBrainNote.contains("It uses its own endpoint, model, and key."))

        // A loopback endpoint stays on this Mac: not named anywhere.
        h.state.applyCustomEndpoint(CustomEndpoint(baseURL: "http://127.0.0.1:8000/v1", model: "local/model"))
        h.state.brainReportsSpecs = []
        #expect(h.state.recipients(includeLive: false).allSatisfy { !$0.contains("custom endpoint") })
        #expect(h.state.notesRecipient == nil)
    }

    @Test func brainAccountsIncludeTheCustomKeyOnlyForTheCustomProvider() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        #expect(!h.state.keyAccountsForBrain.contains(Self.normalizedRemote.keychainAccount))
        h.state.applyCustomEndpoint(Self.remote)
        #expect(h.state.keyAccountsForBrain.contains(Self.normalizedRemote.keychainAccount))
        #expect(h.state.keyAccountsForBrain.contains("OPENAI_API_KEY"))
        h.state.provider = "OpenAI"
        h.state.model = "gpt-6-luna"
        #expect(!h.state.keyAccountsForBrain.contains(Self.normalizedRemote.keychainAccount))
    }

    @Test func readinessAndReportUseTheCustomKeyStatus() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        let permissions = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed)
        h.state.recordReadiness = { h.readiness.append($0) }
        h.state.applyCustomEndpoint(Self.remote)

        h.state.keyIsSaved = { _ in false }
        h.state.recordStatus(permissions)
        #expect(h.readiness.last?.modelKey == "not-needed")
        #expect(h.readiness.last?.provider == "Custom endpoint")
        #expect(h.state.reportFacts().modelKey == "not-needed")

        h.state.keyIsSaved = { $0 == Self.normalizedRemote.keychainAccount }
        h.state.brainKeys = { accounts in
            accounts.contains(Self.normalizedRemote.keychainAccount) ? [Self.normalizedRemote.keychainAccount: "secret"] : [:]
        }
        h.state.recordStatus(permissions)
        #expect(h.readiness.last?.modelKey == "saved")
        #expect(h.state.reportFacts().modelKey == "saved")
        #expect(h.state.customKeyState == .readable)
        #expect(h.state.customKeyUnreadableNote == nil)

        // Invalid endpoint: no key can be scoped to it, and doctor sees no missing key.
        h.state.provider = "Custom endpoint"
        h.state.customEndpoint = CustomEndpoint()
        h.state.recordStatus(permissions)
        #expect(h.readiness.last?.modelKey == "not-needed")
        #expect(h.state.reportFacts().modelKey == "not-needed")
        #expect(h.state.customEndpointProblem != nil)
    }

    @Test func connectRefusesAnInvalidCustomEndpointWithoutStartingTheBrain() {
        let h = makeState(provider: "Custom endpoint", model: "")
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        var started = 0
        h.state.ensureBrain = { _, _ in started += 1 }
        h.state.consent = Disclosure.Consent(accepted: Set(h.state.shownRecipients))
        #expect(h.state.disclosureAccepted)
        h.state.pendingText = ["open Notes"]
        h.state.connect()
        let why = "Enter a valid base URL and model ID in Settings > Models."
        #expect(h.state.brainNote == why)
        #expect(h.state.status == .unreachable(why))
        #expect(h.state.pendingText.isEmpty)
        #expect(h.state.session == nil)
        #expect(started == 0)
    }

    @Test func unreadableSavedKeyIsFlaggedAndBecomesTheStartedBrainNote() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        h.state.applyCustomEndpoint(Self.remote)
        let account = Self.normalizedRemote.keychainAccount
        h.state.keyIsSaved = { $0 == account }
        h.state.brainKeys = { _ in [:] }
        #expect(h.state.customKeyState == .unreadable)
        #expect(h.state.customKeyUnreadableNote == CustomEndpoint.unreadableKeyNote)
        #expect(h.state.startedBrainNote(moved: nil) == CustomEndpoint.unreadableKeyNote)
        // A moved-port note wins over the key warning.
        #expect(h.state.startedBrainNote(moved: "Port 8765 is used") == "Port 8765 is used")

        h.state.brainKeys = { _ in [account: "secret"] }
        #expect(h.state.customKeyState == .readable)
        #expect(h.state.customKeyUnreadableNote == nil)
        #expect(h.state.startedBrainNote(moved: nil) == nil)

        // Not saved at all: no warning.
        h.state.keyIsSaved = { _ in false }
        #expect(h.state.customKeyState == .missing)
        #expect(h.state.customKeyUnreadableNote == nil)
    }

    @Test func onboardingNamesTheCustomHostAndAllowsContinue() {
        let h = makeState()
        defer { h.defaults.removePersistentDomain(forName: h.suite) }
        h.state.applyCustomEndpoint(Self.remote)
        let view = OnboardingView(state: h.state)
        #expect(view.configuredEndpoint == Self.normalizedRemote)
        #expect(view.agentCanContinue)
        #expect(view.dataLine(CustomEndpoint.providerName) == "Data goes to the custom endpoint at https://gpu.example/v1")

        h.state.applyCustomEndpoint(CustomEndpoint(baseURL: "http://127.0.0.1:8000/v1", model: "local/model"))
        let local = OnboardingView(state: h.state)
        #expect(local.dataLine(CustomEndpoint.providerName) == "Data stays on this Mac")
    }
}
