import AppKit
import RashyClient
import RashyCore
import SwiftUI

/// Where a pasted key is: not checked yet, being checked, or the answer.
enum KeyCheckPhase: Equatable {
    case idle, checking
    case done(KeyCheck.Verdict)
}

/// Step 1, Agent: accounts already signed in on this Mac first ("Use
/// ChatGPT"), then Configure manually (a key into the login Keychain,
/// checked before it is saved, or Ollama on this Mac), then the Demo model.
extension OnboardingView {
    static let manualProviders: [(value: String, title: String)] = [
        ("OpenAI", "OpenAI"), ("Anthropic", "Anthropic"), ("Gemini", "Gemini"),
        ("OpenRouter", "OpenRouter"), ("DeepSeek", "DeepSeek"), ("Local", "Ollama"),
    ]

    var chosen: BrainLaunch.Provider { BrainLaunch.provider(named: setupProvider ?? state.provider) }
    var hasKey: Bool { chosen.keyAccount.map { state.keyIsSaved($0) } ?? true }
    var checkingAccounts: Bool { state.agentAccounts.isEmpty || state.agentAccounts.values.contains(.checking) }
    var configuredEndpoint: CustomEndpoint? { state.customEndpoint.normalized(allowCleartext: state.customCleartextAllowed) }

    var agentCanContinue: Bool {
        guard let agentSelection, agentSelection == state.provider else { return false }
        if agentSelection == "Demo" { return true }
        if agentSelection == ChatGPTPlan.providerName { return state.chatgptSignIn.usable }
        if agentSelection == CustomEndpoint.providerName { return state.selectedCustomEndpoint != nil }
        if agentSelection == "Local" { return ollamaModels.contains(state.model) }
        return BrainLaunch.provider(named: agentSelection).keyAccount.map { state.keyIsSaved($0) } ?? false
    }

    /// Who receives data with this provider, from the same rule as the
    /// disclosure (Live off, as it is during setup).
    func dataLine(_ provider: String) -> String {
        let model = provider == state.provider ? state.model : ModelChoice.preselectedModel(provider: provider)
        let r = Disclosure.recipients(provider: provider, model: model, liveProvider: nil,
                                      openAIKey: state.keyIsSaved("OPENAI_API_KEY"),
                                      localBaseURL: state.localBaseURL, voiceLocal: state.voiceStaysLocal,
                                      baseURL: { vendor in
                                          vendor == CustomEndpoint.vendor
                                              ? (state.selectedCustomEndpoint?.baseURL ?? configuredEndpoint?.baseURL)
                                              : state.brainBaseURL(vendor: vendor)
                                      })
        return r.isEmpty ? "Data stays on this Mac" : "Data goes to \(Disclosure.list(r))"
    }

    func pick(_ name: String) {
        agentSelection = name
        if name == CustomEndpoint.providerName, let endpoint = configuredEndpoint {
            state.applyCustomEndpoint(endpoint)
        } else {
            state.chooseModel(name)
        }
    }

    func configure(_ name: String) {
        if setupProvider != name {
            keyDraft = KeychainDraft()
            keyCheck = .idle
        }
        setupProvider = setupProvider == name ? nil : name
    }

    static let firstLookHint = "A dry run with no model, no key and no permission: Rashy turns the words into a "
        + "scroll and shows it. Nothing moves, nothing is captured and nothing leaves this Mac."
    static let demoLine = "Demo runs on this Mac and never acts. No account needed; it only shows what Rashy would do."

    /// What the first look did, in one line; nil before it ran.
    var firstLookLine: String? {
        switch state.firstLookState {
        case .idle: return nil
        case .running: return state.brainNote ?? "Starting Rashy on this Mac"
        case .done:
            let time = state.firstLookMS.map { " in \($0) ms" } ?? ""
            return "Done\(time): \u{201C}\(AppState.instantDemoText)\u{201D} became a scroll, with no model. Dry run, nothing moved."
        case .failed(let why): return why
        }
    }

    /// "See it work first", before any choice: the instant dry run (OnboardingFlow.firstLookAllowed).
    @ViewBuilder var firstLookSection: some View {
        if state.firstLookAvailable || state.firstLookState != .idle {
            HStack(spacing: 10) {
                Button(state.firstLookState == .idle ? "Preview a sample task" : "Run sample again") {
                    state.runFirstLook()
                }
                .buttonStyle(OBTextButton(accent: true))
                .disabled(state.firstLook || !state.firstLookAvailable)
                .obControl("Preview a sample task", hint: Self.firstLookHint)
                if let line = firstLookLine {
                    Text(line).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                        .obLabel(line)
                }
            }
        }
    }

    var agentStep: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 8) {
                OB.Eyebrow("Detected on this Mac").obLabel("Detected on this Mac").accessibilityAddTraits(.isHeader)
                VStack(spacing: 0) {
                    ForEach(AgentCLI.allCases, id: \.self) { cli in detectedRow(cli) }
                }
                HStack {
                    Label("Rashy only asks each tool whether it’s signed in. It never opens their sign-in files.", systemImage: "lock")
                        .font(.system(size: 13)).foregroundStyle(OB.ink2)
                    Spacer()
                    Button { refreshAgents() } label: {
                        HStack(spacing: 8) {
                            if checkingAccounts {
                                if isStatic { Image(systemName: "hourglass") }
                                else { ShSpinner("Checking for agents") }
                            }
                            Text(checkingAccounts ? "Checking…" : "Check again")
                        }
                    }
                    .buttonStyle(OBTextButton(accent: true))
                    .disabled(checkingAccounts)
                    .obControl(checkingAccounts ? "Checking for agents" : "Check again", hint: "Asks each installed agent whether it’s signed in.")
                }
            }
            VStack(alignment: .leading, spacing: 8) {
                OB.Eyebrow("Other options").accessibilityAddTraits(.isHeader)
                VStack(spacing: 0) {
                    providerRow(CustomEndpoint.providerName, "OpenAI-compatible endpoint", "Use GMI or another compatible server.",
                                "point.3.connected.trianglepath.dotted")
                    providerRow("Local", "Ollama", "Use a vision model served by Ollama.", "desktopcomputer")
                    agentRow("Demo", "Demo model", Self.demoLine, "play.rectangle", .usable)
                }
                firstLookSection
                DisclosureGroup("More API providers", isExpanded: Binding(get: { manualOpen == true }, set: { manualOpen = $0 })) {
                    VStack(spacing: 0) {
                        ForEach(Self.manualProviders.filter { $0.value != "Local" }, id: \.value) { provider in
                            providerRow(provider.value, provider.title, "Use your \(provider.title) API key.", "key")
                        }
                    }.padding(.top, 8)
                }
                .obControl("More API providers", hint: "Shows OpenAI, Anthropic, Gemini, OpenRouter and DeepSeek API options.")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Choose one agent")
        .onAppear {
            if !isStatic {
                if state.agentAccounts.isEmpty { refreshAgents() }
                else { refreshOllama() }
            }
        }
        .onChange(of: state.agentAccounts) { _, result in
            if !isStatic, !checkingAccounts {
                let count = result.values.filter { $0 == .signedIn }.count
                let line = count == 1 ? "Found 1 agent." : "Found \(count) agents."
                AccessibilityNotification.Announcement(line + (result[.claude] == .signedIn ? " Claude needs an API key." : "")).post()
            }
        }
    }

    func refreshAgents() {
        state.checkAgentAccounts()
        refreshOllama()
    }

    func refreshOllama() {
        state.listOllamaModels { ollamaModels = $0 }
    }

    @ViewBuilder func detectedRow(_ cli: AgentCLI) -> some View {
        let account = state.agentAccounts[cli] ?? .checking
        let mark = cli == .codex ? "bubble.left.and.text.bubble.right" : cli == .claude ? "claudeMark" : "sparkle"
        switch cli.route {
        case .provider(let name):
            let status: OnboardingAgentAvailability = switch account {
            case .checking: .checking
            case .signedIn: .usable
            case .missing: .notFound
            default: .signIn
            }
            agentRow(name, cli.accountName, cli.cardLine, mark, status, setupTitle: "Set up")
            if setupProvider == name {
                if account == .missing {
                    Link("Install Codex", destination: URL(string: "https://developers.openai.com/codex/cli/")!)
                        .obControl("Install Codex", hint: "Opens the Codex installation instructions in your browser.")
                        .padding(8)
                } else {
                    ChatGPTSignInControls(state: state).padding(8)
                }
            }
        case .manual(let name):
            if account == .checking || account == .missing {
                agentRow(name, cli.accountName, account == .missing ? "The command-line app was not found." : "Checking the command-line app.",
                         mark, account == .missing ? .notFound : .checking, setupTitle: "Set up")
            } else if account == .signedIn {
                let line = cli == .claude
                    ? "Claude plan found. Anthropic doesn’t allow Claude plans in third-party apps, so Rashy needs an Anthropic API key."
                    : cli.cardLine
                let ready = BrainLaunch.provider(named: name).keyAccount.map { state.keyIsSaved($0) } ?? false
                agentRow(name, cli.accountName, line, mark, ready ? .usable : .needsKey,
                         setupTitle: cli == .claude ? "Add Anthropic API key" : "Add Gemini API key",
                         statusLabel: "Plan found, can’t be used here")
            } else {
                agentRow(name, cli.accountName, cli.cardLine, mark, .signIn, setupTitle: "Set up",
                         statusLabel: "Plan not detected")
            }
            if setupProvider == name { providerFields }
        }
    }

    @ViewBuilder func providerRow(_ name: String, _ title: String, _ detail: String, _ icon: String) -> some View {
        let status: OnboardingAgentAvailability = if name == CustomEndpoint.providerName {
            configuredEndpoint == nil ? .setup : .usable
        } else if name == "Local" {
            ollamaModels.isEmpty ? .setup : .usable
        } else {
            (BrainLaunch.provider(named: name).keyAccount.map { state.keyIsSaved($0) } ?? false) ? .usable : .needsKey
        }
        agentRow(name, title, detail, icon, status, setupTitle: "Set up")
        if setupProvider == name, !(name == "Anthropic" || name == "Gemini") {
            providerFields
        }
    }

    func agentRow(_ name: String, _ title: String, _ detail: String, _ icon: String, _ availability: OnboardingAgentAvailability,
                  setupTitle: String = "Set up", statusLabel: String? = nil) -> some View {
        let selected = availability == .usable && agentSelection == name && agentCanContinue
        let hint = detail + (availability == .usable ? " " + dataLine(name) + "." : "")
        return HStack(spacing: 8) {
            if availability == .usable {
                Button {
                    pick(name)
                    if name == "Local", !ollamaModels.contains(state.model), let model = ollamaModels.first {
                        state.model = model
                        state.applyBrainSettings()
                    }
                } label: {
                    agentRowContent(title, detail, icon, availability, selected: selected)
                }
                .buttonStyle(OBFocusButton())
                .focused($agentFocus, equals: title)
                .onKeyPress(keys: [.upArrow, .downArrow]) { key in moveAgentFocus(from: title, forward: key.key == .downArrow) }
                .obControl(title == "Demo model" ? "Use the Demo model" : "Use \(title)", hint: hint, value: selected ? "Selected, ready" : "Not selected, ready")
                .accessibilityAddTraits(selected ? .isSelected : [])
                if name == "Local" || name == CustomEndpoint.providerName
                    || Self.manualProviders.contains(where: { $0.value == name }) {
                    Button("Configure") { configure(name) }.buttonStyle(OBTextButton(accent: true))
                        .obControl("Configure \(title)", hint: "Shows advanced settings for this agent.")
                }
            } else {
                agentRowContent(title, detail, icon, availability, selected: false, statusLabel: statusLabel)
                if availability != .checking {
                    Button(setupTitle) { configure(name) }
                        .buttonStyle(OBSecondaryButton())
                        .obControl(setupTitle == "Set up" ? "Set up \(title)" : setupTitle, hint: "Shows setup for \(title).")
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(selected ? OB.cardOn : OB.card)
        .overlay(alignment: .bottom) { Rectangle().fill(OB.line).frame(height: 1) }
    }

    func moveAgentFocus(from title: String, forward: Bool) -> KeyPress.Result {
        let saved: (String) -> Bool = { name in BrainLaunch.provider(named: name).keyAccount.map { state.keyIsSaved($0) } ?? false }
        var entries: [(String, String)] = []
        if state.agentAccounts[.codex] == .signedIn { entries.append(("ChatGPT", ChatGPTPlan.providerName)) }
        if state.agentAccounts[.claude] == .signedIn && saved("Anthropic") { entries.append(("Claude", "Anthropic")) }
        if state.agentAccounts[.antigravity] == .signedIn && saved("Gemini") { entries.append(("Antigravity", "Gemini")) }
        if configuredEndpoint != nil { entries.append(("OpenAI-compatible endpoint", CustomEndpoint.providerName)) }
        if !ollamaModels.isEmpty { entries.append(("Ollama", "Local")) }
        entries.append(("Demo model", "Demo"))
        if manualOpen == true { entries += Self.manualProviders.filter { $0.value != "Local" && saved($0.value) }.map { ($0.title, $0.value) } }
        guard let i = entries.firstIndex(where: { $0.0 == title }) else { return .ignored }
        let next = entries[(i + entries.count + (forward ? 1 : -1)) % entries.count]
        agentFocus = next.0
        pick(next.1)
        if next.1 == "Local", !ollamaModels.contains(state.model), let model = ollamaModels.first {
            state.model = model
            state.applyBrainSettings()
        }
        return .handled
    }

    func agentRowContent(_ title: String, _ detail: String, _ icon: String, _ availability: OnboardingAgentAvailability,
                         selected: Bool, statusLabel: String? = nil) -> some View {
        HStack(spacing: 8) {
            Image(systemName: availability == .usable ? (selected ? "largecircle.fill.circle" : "circle") : "minus.circle")
                .foregroundStyle(availability == .usable ? OB.ok : OB.ink2).accessibilityHidden(true)
            Group {
                if icon == "claudeMark" { ClaudeProviderMark().fill(OB.warning) }
                else { Image(systemName: icon).font(.system(size: 16, weight: .medium)) }
            }
            .frame(width: 20, height: 20).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 8) {
                    Text(title).font(.system(size: 15, weight: .semibold)).foregroundStyle(OB.ink)
                    if availability != .usable {
                        Text(statusLabel ?? availability.label).font(.system(size: 12, weight: .medium))
                            .foregroundStyle(availability == .needsKey ? OB.warning : OB.ink2)
                    } else if selected {
                        Label("Selected", systemImage: "checkmark").font(.system(size: 12, weight: .medium)).foregroundStyle(OB.ok)
                    }
                }
                Text(detail).font(.system(size: 13)).foregroundStyle(OB.ink2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 42)
        .contentShape(Rectangle())
    }

    @ViewBuilder var providerFields: some View {
        VStack(alignment: .leading, spacing: 8) {
            if chosen.name == CustomEndpoint.providerName {
                if isStatic {
                    Text("Enter your base URL and model ID.").font(.callout).foregroundStyle(OB.ink2)
                } else {
                    CustomEndpointFields(state: state, draftBaseURL: state.customEndpoint.baseURL,
                                         draftModel: state.customEndpoint.model) {
                        agentSelection = CustomEndpoint.providerName
                    }
                }
            } else if chosen.name == "Local" {
                Text(BrainLaunch.localPullHint(model: state.model)).font(.callout).foregroundStyle(OB.ink2)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Check Ollama again") { refreshOllama() }.buttonStyle(OBSecondaryButton())
                    .obControl("Check Ollama again", hint: "Looks for installed models on this Mac.")
            } else {
                keyRow
                DisclosureGroup("Configure manually") { modelRow.padding(.top, 8) }
                    .obControl("Configure manually", hint: "Edit the model name after adding a key.")
            }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading).background(OB.cardOn)
    }

    @ViewBuilder var keyRow: some View {
        if chosen.keyAccount != nil {
            HStack(spacing: 10) {
                if hasKey && !keyDraft.replacing {
                    OBStatusTag(on: true, onText: keyCheck == .done(.notVerified) ? "Key saved, not verified" : "Key saved in Keychain")
                    Button("Replace") { keyDraft.beginReplacement(); keyCheck = .idle }.buttonStyle(OBTextButton(accent: true))
                        .obControl("Replace key", hint: "Paste a new \(chosen.name) key")
                } else {
                    Group {
                        if isStatic {
                            OBFieldLook(text: "Paste your \(chosen.name) key", placeholder: true)
                        } else {
                            SecureField("Paste your \(chosen.name) key", text: $keyDraft.value)
                                .textFieldStyle(.roundedBorder).font(.body)
                                .onSubmit(checkAndSaveKey)
                        }
                    }
                    .obControl("\(chosen.name) API key", hint: "Checked with \(chosen.name), then saved to the login Keychain, never to a file. Return does this.")
                    Button("Paste") { if let text = NSPasteboard.general.string(forType: .string) { keyDraft.value = text } }
                        .buttonStyle(OBTextButton(accent: true))
                        .obControl("Paste API key", hint: "Pastes the key into the masked field.")
                    Button(keyCheck == .checking ? "Testing…" : "Test key", action: checkAndSaveKey)
                        .buttonStyle(OBSecondaryButton())
                        .disabled(!keyDraft.canSave || keyCheck == .checking)
                        .obControl("Test key", hint: "Asks \(chosen.name) whether the key works (a free request, no screenshot), then saves it to the login Keychain")
                }
            }
            if case .done(let verdict) = keyCheck {
                HStack(spacing: 10) {
                    Label(verdict.message, systemImage: verdict.saves ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                        .font(.callout).foregroundStyle(verdict.saves ? OB.ok : OB.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .obLabel(verdict.message)
                    if (verdict == .unreachable || verdict == .refused) && keyDraft.canSave {
                        Button("Save without checking") {
                            saveKey()
                            if hasKey { keyCheck = .done(.notVerified) }
                        }
                        .buttonStyle(OBTextButton(accent: true))
                            .obControl("Save without checking", hint: "Saves the key to the login Keychain without asking \(chosen.name)")
                    }
                }
            }
            if keyDraft.saveFailed {
                Label("Could not save to Keychain. Try again.", systemImage: "exclamationmark.triangle.fill")
                    .font(.callout).foregroundStyle(OB.ink)
            }
            Text("Get one at \(chosen.keyHint). Stored in your Mac’s Keychain.")
                .font(.callout).foregroundStyle(OB.ink2)
        }
    }

    var modelRow: some View {
        HStack(spacing: 10) {
            Text("Model").font(.system(.callout, weight: .semibold)).foregroundStyle(OB.ink2)
            Group {
                if isStatic {
                    OBFieldLook(text: state.model, mono: true).frame(width: 220)
                } else {
                    TextField("Model", text: Binding(get: { state.provider == chosen.name ? state.model : chosen.defaultModel }, set: { model in if state.provider == chosen.name { state.model = model } })).font(.system(.body, design: .monospaced))
                        .textFieldStyle(.roundedBorder).frame(width: 220)
                        .disabled(state.provider != chosen.name)
                        .onSubmit { state.applyBrainSettings() }
                }
            }
            .obControl("Model name", hint: "The model id for \(chosen.name). The default is fine.")
        }
    }

    /// Asks the provider whether the key works (one free request, no
    /// screenshot), then saves it. A refused key is not saved; with no answer
    /// the user may save it anyway.
    func checkAndSaveKey() {
        guard chosen.keyAccount != nil, keyDraft.canSave, keyCheck != .checking else { return }
        let provider = chosen.name, key = keyDraft.value
        keyCheck = .checking
        Task { @MainActor in
            // Where the brain will send this key: a custom base URL (a gateway) when one is set.
            let base = KeyCheck.vendor(provider: provider).flatMap { state.brainBaseURL(vendor: $0) }
            let cleartext = ProcessInfo.processInfo.environment["RASHY_ALLOW_CLEARTEXT_BASE_URL"] == "1"
            let verdict = await KeyCheck.check(provider: provider, key: key, baseURL: base, allowCleartext: cleartext,
                                               send: Self.send)
            guard setupProvider == provider, keyDraft.value == key else { return }
            keyCheck = .done(verdict)
            if verdict.saves { saveKey() }
            AccessibilityNotification.Announcement(verdict.message).post()
        }
    }

    func saveKey() {
        guard let account = chosen.keyAccount else { return }
        if keyDraft.save(using: { KeychainStore.save($0, account: account) }) {
            state.keySaved(account: account)
            pick(chosen.name)
        }
    }

    /// The key check's network: an ephemeral session (no cookies, no cache).
    static func send(_ request: URLRequest) async -> Int? {
        let session = URLSession(configuration: .ephemeral)
        defer { session.finishTasksAndInvalidate() }
        guard let (_, response) = try? await session.data(for: request) else { return nil }
        return (response as? HTTPURLResponse)?.statusCode
    }
}


enum OnboardingAgentAvailability {
    case usable, needsKey, notFound, checking, signIn, setup

    var label: String {
        switch self {
        case .usable: "Ready"
        case .needsKey: "API key needed"
        case .notFound: "Not installed"
        case .checking: "Checking…"
        case .signIn: "Sign-in required"
        case .setup: "Not configured"
        }
    }
}

private struct ClaudeProviderMark: Shape {
    func path(in rect: CGRect) -> Path {
        var p = Path()
        let radius = min(rect.width, rect.height) / 2
        for i in 0..<12 {
            let a = Double(i) * .pi / 6 - .pi / 2
            let length = radius * (i.isMultiple(of: 3) ? 0.88 : 1)
            let c = CGPoint(x: rect.midX, y: rect.midY)
            p.move(to: CGPoint(x: c.x - sin(a) * 1.55, y: c.y + cos(a) * 1.55))
            p.addLine(to: CGPoint(x: c.x + cos(a) * length - sin(a), y: c.y + sin(a) * length + cos(a)))
            p.addLine(to: CGPoint(x: c.x + cos(a) * length + sin(a), y: c.y + sin(a) * length - cos(a)))
            p.addLine(to: CGPoint(x: c.x + sin(a) * 1.55, y: c.y - cos(a) * 1.55))
            p.closeSubpath()
        }
        return p
    }
}
