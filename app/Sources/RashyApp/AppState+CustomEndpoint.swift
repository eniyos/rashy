import Foundation
import RashyClient
import RashyCore

extension AppState {
    var customCleartextAllowed: Bool { ProcessInfo.processInfo.environment["RASHY_ALLOW_CLEARTEXT_BASE_URL"] == "1" }

    /// The configured custom endpoint, normalized, only while it is the
    /// selected provider.
    var selectedCustomEndpoint: CustomEndpoint? {
        guard provider == CustomEndpoint.providerName else { return nil }
        return customEndpoint.normalized(allowCleartext: customCleartextAllowed)
    }

    func applyCustomEndpoint(_ endpoint: CustomEndpoint) {
        guard let endpoint = endpoint.normalized(allowCleartext: customCleartextAllowed) else { return }
        let changed = provider != CustomEndpoint.providerName || customEndpoint != endpoint || model != endpoint.model
        customEndpoint = endpoint
        provider = CustomEndpoint.providerName
        model = endpoint.model
        if changed { applyBrainSettings() }
    }

    /// What readiness (`model_key`) and the diagnostic report say about the
    /// selected model's key.
    var modelKeyStatus: String {
        if provider == CustomEndpoint.providerName {
            guard let endpoint = selectedCustomEndpoint else { return "not-needed" }
            return keyIsSaved(endpoint.keychainAccount) ? "saved" : "not-needed"
        }
        let account = BrainLaunch.provider(named: provider).keyAccount
        return account.map { keyIsSaved($0) ? "saved" : "missing" } ?? "not-needed"
    }

    /// Saved and readable, saved but unreadable by this build, or not saved.
    var customKeyState: CustomEndpoint.KeyState {
        guard provider == CustomEndpoint.providerName, let endpoint = selectedCustomEndpoint else { return .missing }
        return CustomEndpoint.keyState(account: endpoint.keychainAccount, saved: keyIsSaved, read: brainKeys)
    }

    /// Shown after the brain starts when a key is saved for the endpoint but
    /// this build cannot read its value (so the brain got no key).
    var customKeyUnreadableNote: String? {
        guard customKeyState == .unreadable else { return nil }
        return CustomEndpoint.unreadableKeyNote
    }

    /// The note after the app's brain started: the port note when the brain
    /// moved, else the unreadable-key warning for a custom endpoint.
    func startedBrainNote(moved: String?) -> String? {
        moved ?? customKeyUnreadableNote
    }

    /// Why a custom endpoint cannot connect, or nil when it is valid.
    var customEndpointProblem: String? {
        guard provider == CustomEndpoint.providerName, selectedCustomEndpoint == nil else { return nil }
        return "Enter a valid base URL and model ID in Settings > Models."
    }

    /// Settings > Models picked "Custom endpoint": use the saved endpoint
    /// when it is valid (restarting the brain if the selection changed),
    /// otherwise show its fields without restarting anything.
    func selectCustomEndpointFromSettings() {
        if customEndpoint.normalized(allowCleartext: customCleartextAllowed) != nil {
            applyCustomEndpoint(customEndpoint)
        } else if provider != CustomEndpoint.providerName || model != "" {
            provider = CustomEndpoint.providerName
            model = ""
        }
    }
}
