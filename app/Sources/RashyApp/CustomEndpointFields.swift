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

    var body: some View {
        let draft = CustomEndpoint(baseURL: draftBaseURL, model: draftModel)
        let urlError = (attempted || !draftBaseURL.isEmpty) ? draft.urlError(allowCleartext: state.customCleartextAllowed) : nil
        let modelError = (attempted || !draftModel.isEmpty) ? draft.modelError : nil
        let endpoint = draft.normalized(allowCleartext: state.customCleartextAllowed)
        let hasKey = endpoint.map { state.keyIsSaved($0.keychainAccount) } ?? false
        let usesOwnBrain = state.autoStartBrain && BrainLaunch.localEndpoint(state.brainURL) != nil

        VStack(alignment: .leading, spacing: Theme.Space.s12) {
            Text("Use an OpenAI-compatible server for planning. Choose a model that can read screenshots.")
                .font(T.callout).foregroundStyle(P.ink2)
            ShField("Base URL", description: "Include the API path, such as /v1. Use HTTPS for remote servers.", error: urlError) {
                ShInput("Base URL", text: $draftBaseURL, prompt: "http://127.0.0.1:8000/v1", mono: true, invalid: urlError != nil)
            }
            ShField("Model", error: modelError) {
                ShInput("Model ID", text: $draftModel, prompt: "Model ID from your server", mono: true, invalid: modelError != nil)
            }
            ShField("API key (optional)", error: keyError) {
                if hasKey && !replacingKey && !removingKey {
                    LabeledContent("Saved in Keychain") {
                        Button("Replace") { replacingKey = true }.buttonStyle(ShButtonStyle(.outline, compact: true))
                        Button("Remove") { removingKey = true }.buttonStyle(ShButtonStyle(.ghost, compact: true))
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
                Button("Apply endpoint") { apply(endpoint) }
                    .buttonStyle(ShButtonStyle(compact: true))
            }
        }
        .onChange(of: draftBaseURL) { _, _ in
            key = ""
            replacingKey = false
            removingKey = false
            keyError = nil
        }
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
        key = ""
        replacingKey = false
        removingKey = false
        draftBaseURL = endpoint.baseURL
        draftModel = endpoint.model
        state.applyCustomEndpoint(endpoint)
        onApply()
    }
}
