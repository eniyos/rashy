import RashyClient
import RashyCore
import SwiftUI

/// Settings > Models > API keys: one key per company, saved in the login
/// Keychain. A new key is checked with the company first (one free request,
/// the same check as onboarding); a refused key is not saved. A saved key can
/// be replaced or removed, and a key the brain reported refused is shown here
/// until it is replaced, removed, or the brain restarts.
extension SettingsView {
    var apiKeysSection: some View {
        Section(header: FormHeader("API keys")) {
            LabeledContent("Key") {
                ShDropdown("Key", items: BrainLaunch.keyAccounts.map { .init($0, $0) }, selection: $keyAccount, mono: true)
            }
            .onChange(of: keyAccount) { _, _ in
                keyDraft = KeychainDraft()
                keyCheck = .idle
                keyRemoveFailed = false
            }
            if let problem = state.keyProblem {
                Label(problem, systemImage: "exclamationmark.triangle.fill")
                    .font(T.callout).foregroundStyle(P.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel(problem)
            }
            ShField("API key",
                    description: "Keys stay in your login Keychain. Rashy hands the selected model's key (and the OpenAI key, for voice) only to the brain it starts on this Mac, as that process's environment: never over the network, never to files or logs. Saving a key or changing the model restarts that brain. A brain you start yourself, or a remote one, uses its own environment.",
                    error: keyFieldError) {
                if state.keyIsSaved(keyAccount) && !keyDraft.replacing {
                    LabeledContent("Saved in Keychain") {
                        HStack(spacing: Theme.Space.s8) {
                            Button("Replace") {
                                keyDraft.beginReplacement()
                                keyCheck = .idle
                            }
                            .buttonStyle(ShButtonStyle(.outline))
                            Button("Remove") { removeKey() }
                                .buttonStyle(ShButtonStyle(.ghost, compact: true))
                                .accessibilityHint("Deletes this key from the login Keychain and restarts the brain.")
                        }
                    }
                } else {
                    ShInputGroup("API key", text: $keyDraft.value, prompt: "Paste the key", icon: "key",
                                 secure: true, invalid: keyFieldError != nil) {
                        Button(keyCheck == .checking ? "Testing…" : "Save") { checkAndSaveKey() }
                            .buttonStyle(ShButtonStyle(compact: true))
                            .disabled(!keyDraft.canSave || keyCheck == .checking)
                    }
                    .onChange(of: keyDraft.value) { _, _ in
                        if keyCheck == .checking { keyCheck = .idle }  // an answer for the old text is stale
                        keyRemoveFailed = false
                    }
                }
            }
            if case .done(let verdict) = keyCheck {
                HStack(spacing: Theme.Space.s8) {
                    Label(verdict.message, systemImage: verdict.saves ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                        .font(T.callout).foregroundStyle(verdict.saves ? P.landed : P.ink)
                        .fixedSize(horizontal: false, vertical: true)
                    if !verdict.saves && keyDraft.canSave {
                        Button("Save without checking") {
                            if saveKey(account: keyAccount) { keyCheck = .done(.notVerified) }
                        }
                        .buttonStyle(LinkButton())
                        .accessibilityHint("Saves the key to the login Keychain without asking the company.")
                    }
                }
            }
        }
    }

    var keyFieldError: String? {
        if keyDraft.saveFailed { return "Could not save to Keychain. Try again." }
        if keyRemoveFailed { return "Could not remove the key from Keychain. Try again." }
        return nil
    }

    /// Asks the company whether the pasted key works (one free request, no
    /// screenshot), then saves it. A refused key is not saved; with no answer
    /// the user may save it anyway.
    func checkAndSaveKey() {
        guard let provider = BrainLaunch.providers.first(where: { $0.keyAccount == keyAccount }),
              keyDraft.canSave, keyCheck != .checking else { return }
        let name = provider.name, account = keyAccount, key = keyDraft.value
        keyCheck = .checking
        keyRemoveFailed = false
        Task { @MainActor in
            let base = KeyCheck.vendor(provider: name).flatMap { state.brainBaseURL(vendor: $0) }
            let cleartext = ProcessInfo.processInfo.environment["RASHY_ALLOW_CLEARTEXT_BASE_URL"] == "1"
            let verdict = await KeyCheck.check(provider: name, key: key, baseURL: base, allowCleartext: cleartext,
                                               send: Self.keyCheckSend)
            guard keyAccount == account, keyDraft.value == key else { return }
            keyCheck = .done(verdict)
            if verdict.saves { saveKey(account: account) }
        }
    }

    @discardableResult
    func saveKey(account: String) -> Bool {
        guard keyDraft.save(using: { KeychainStore.save($0, account: account) }) else { return false }
        keyRemoveFailed = false
        state.keySaved(account: account)
        return true
    }

    func removeKey() {
        keyCheck = .idle
        keyRemoveFailed = false
        if KeychainStore.delete(account: keyAccount) {
            keyDraft = KeychainDraft()
            state.keyRemoved(account: keyAccount)
        } else {
            keyRemoveFailed = true
        }
    }

    /// The check's network: an ephemeral session (no cookies, no cache),
    /// the request's own 10 s timeout.
    static func keyCheckSend(_ request: URLRequest) async -> Int? {
        let session = URLSession(configuration: .ephemeral)
        defer { session.finishTasksAndInvalidate() }
        guard let (_, response) = try? await session.data(for: request) else { return nil }
        return (response as? HTTPURLResponse)?.statusCode
    }
}
