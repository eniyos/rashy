import RashyClient
import RashyCore
import SwiftUI

struct CustomEndpointFields: View {
    @ObservedObject var state: AppState
    @ViewState var draftBaseURL: String
    @ViewState var draftModel: String
    var onApply: () -> Void = {}
    @ViewState private var key = ""
    @ViewState private var replacingKey = false
    @ViewState private var removingKey = false
    @ViewState private var keyError: String?
    @ViewState private var attempted = false
    @ViewState private var check: KeyCheckPhase = .idle
    @ViewState private var models: [String] = []
    @ViewState private var checkMessage: String?
    @ViewState private var keyReadable: Bool?
    @ViewState private var checkGeneration = 0

    var body: some View {
        let draft = CustomEndpoint(baseURL: draftBaseURL, model: draftModel)
        let urlError = (attempted || !draftBaseURL.isEmpty) ? draft.urlError(allowCleartext: state.customCleartextAllowed) : nil
        let modelError = (attempted || !draftModel.isEmpty) ? draft.modelError : nil
        let endpoint = draft.normalized(allowCleartext: state.customCleartextAllowed)
        let account = endpoint?.keychainAccount
        let hasKey = account.map { state.keyIsSaved($0) } ?? false
        let unreadable = hasKey && keyReadable == false
        let usesOwnBrain = state.autoStartBrain && BrainLaunch.localEndpoint(state.brainURL) != nil

        VStack(alignment: .leading, spacing: Theme.Space.s12) {
            Text("Use an OpenAI-compatible server for planning. Choose a model that can read screenshots.")
                .font(T.callout).foregroundStyle(P.ink2)
            ShField("Base URL", description: "Include the API path, such as /v1. Use HTTPS for remote servers.", error: urlError) {
                ShInput("Base URL", text: $draftBaseURL, prompt: "http://127.0.0.1:8000/v1", mono: true, invalid: urlError != nil)
            }
            ShField("Model", error: modelError) {
                HStack(spacing: Theme.Space.s8) {
                    ShInput("Model ID", text: $draftModel, prompt: "Model ID from your server", mono: true, invalid: modelError != nil)
                    if !models.isEmpty {
                        ShSelect("Model suggestions", choices: models.map { ShChoice($0, $0) }, selection: nil,
                                 placeholder: "Browse", searchable: true) { model in
                            draftModel = model
                        }
                        .frame(width: 96)
                        .shTooltip("Models reported by this endpoint")
                    }
                }
            }
            ShField("API key (optional)", error: keyError) {
                if hasKey && !replacingKey && !removingKey {
                    VStack(alignment: .leading, spacing: Theme.Space.s6) {
                        LabeledContent("Saved in Keychain") {
                            Button("Replace") { replacingKey = true }.buttonStyle(ShButtonStyle(.outline, compact: true))
                            Button("Remove") { removingKey = true }.buttonStyle(ShButtonStyle(.ghost, compact: true))
                        }
                        if unreadable {
                            Label(CustomEndpoint.unreadableKeyWarning, systemImage: "exclamationmark.triangle.fill")
                                .font(T.callout).foregroundStyle(P.ink)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                } else if removingKey {
                    LabeledContent("Will be removed on apply") {
                        Button("Keep key") { removingKey = false }.buttonStyle(ShButtonStyle(.outline, compact: true))
                    }
                } else {
                    ShInputGroup("API key (optional)", text: $key, prompt: "Leave blank if no key is needed",
                                 icon: "key", secure: true, invalid: keyError != nil) { EmptyView() }
                }
            }
            if check == .checking || checkMessage != nil {
                HStack(spacing: Theme.Space.s6) {
                    if check == .checking { ShSpinner("Checking the endpoint") }
                    if let checkMessage {
                        let ok = check == .done(.valid)
                        Label(checkMessage, systemImage: ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                            .font(T.callout).foregroundStyle(ok ? P.landed : P.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if !usesOwnBrain {
                Text("A brain started outside Rashy uses its own endpoint, model, and key.")
                    .font(T.callout).foregroundStyle(P.ink2)
            }
            HStack(alignment: .center) {
                if let active = state.selectedCustomEndpoint, usesOwnBrain {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Applied: \(active.model)").font(T.callout).foregroundStyle(P.ink)
                        Text(active.baseURL).font(T.mono).foregroundStyle(P.ink2)
                    }
                    .textSelection(.enabled)
                    .accessibilityElement(children: .combine)
                }
                Spacer()
                Button("Test connection") { test(endpoint) }
                    .buttonStyle(ShButtonStyle(.outline, compact: true))
                    .disabled(endpoint == nil || check == .checking)
                Button("Apply endpoint") { apply(endpoint) }
                    .buttonStyle(ShButtonStyle(compact: true))
            }
        }
        .onChange(of: draftBaseURL) { _, _ in
            key = ""
            replacingKey = false
            removingKey = false
            keyError = nil
            checkGeneration += 1
            check = .idle
            models = []
            checkMessage = nil
            keyReadable = nil
        }
        .task(id: account) { refreshKeyReadable() }
    }

    /// Reads the saved key through the same Keychain path the brain uses, so
    /// "Saved in Keychain" never hides an item this build cannot read.
    private func refreshKeyReadable() {
        let draft = CustomEndpoint(baseURL: draftBaseURL, model: draftModel)
        guard let endpoint = draft.normalized(allowCleartext: state.customCleartextAllowed),
              state.keyIsSaved(endpoint.keychainAccount) else {
            keyReadable = nil
            return
        }
        keyReadable = CustomEndpoint.keyState(account: endpoint.keychainAccount, saved: state.keyIsSaved,
                                              read: state.brainKeys) == .readable
    }

    private func test(_ endpoint: CustomEndpoint?) {
        guard let endpoint, check != .checking else { return }
        keyError = nil
        let token = key.trimmingCharacters(in: .whitespacesAndNewlines)
        if token.rangeOfCharacter(from: .controlCharacters) != nil {
            keyError = "Enter the key on one line."
            return
        }
        if !token.isEmpty {
            runProbe(endpoint, key: token, keySaved: false)
            return
        }
        let account = endpoint.keychainAccount
        if state.keyIsSaved(account) {
            let saved = state.brainKeys([account])[account] ?? ""
            guard !saved.isEmpty else {
                checkGeneration += 1
                check = .idle
                models = []
                checkMessage = CustomEndpoint.unreadableKeyWarning
                keyReadable = false
                return
            }
            runProbe(endpoint, key: saved, keySaved: true)
            return
        }
        runProbe(endpoint, key: "", keySaved: false)
    }

    private func runProbe(_ endpoint: CustomEndpoint, key: String, keySaved: Bool) {
        checkGeneration += 1
        let generation = checkGeneration
        let account = endpoint.keychainAccount
        let keySent = !key.isEmpty
        check = .checking
        checkMessage = nil
        models = []
        Task { @MainActor in
            let result = await KeyCheck.probeCustomEndpoint(baseURL: endpoint.baseURL, key: key,
                                                             allowCleartext: state.customCleartextAllowed, send: Self.send)
            guard generation == checkGeneration, CustomEndpoint.keychainAccount(for: draftBaseURL) == account else { return }
            check = .done(result.verdict)
            models = result.models
            checkMessage = displayMessage(result.verdict, keySent: keySent, keySaved: keySaved)
        }
    }

    private func displayMessage(_ verdict: KeyCheck.Verdict, keySent: Bool, keySaved: Bool) -> String {
        if verdict == .notVerified && keySent && !keySaved {
            return "Could not verify the key (the server gave no usable answer)."
        }
        return KeyCheck.message(verdict, keySent: keySent)
    }

    private func apply(_ endpoint: CustomEndpoint?) {
        attempted = true
        keyError = nil
        guard let endpoint else { return }
        let token = key.trimmingCharacters(in: .whitespacesAndNewlines)
        if token.rangeOfCharacter(from: .controlCharacters) != nil {
            keyError = "Enter the key on one line."
            return
        }
        let saved = if removingKey {
            KeychainStore.delete(account: endpoint.keychainAccount)
        } else if !token.isEmpty {
            KeychainStore.save(token, account: endpoint.keychainAccount)
        } else {
            true
        }
        guard saved else {
            keyError = "Could not update Keychain. Try again."
            return
        }
        AppState.keyPresence.clear()
        let typedKey = token
        let removedKey = removingKey
        key = ""
        replacingKey = false
        removingKey = false
        draftBaseURL = endpoint.baseURL
        draftModel = endpoint.model
        state.applyCustomEndpoint(endpoint)
        refreshKeyReadable()
        onApply()
        if !typedKey.isEmpty && !removedKey {
            runProbe(endpoint, key: typedKey, keySaved: true)
        } else if removedKey {
            checkGeneration += 1
            check = .idle
            models = []
            checkMessage = nil
        }
    }

    /// The check's network: an ephemeral session (no cookies, no cache), the
    /// request's own 10 s timeout.
    static func send(_ request: URLRequest) async -> (status: Int?, data: Data?) {
        let session = URLSession(configuration: .ephemeral)
        defer { session.finishTasksAndInvalidate() }
        guard let (data, response) = try? await session.data(for: request),
              let http = response as? HTTPURLResponse else { return (nil, nil) }
        return (http.statusCode, data)
    }
}
