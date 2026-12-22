import Foundation
import Testing
@testable import RashyCore

@Suite struct CustomEndpointTests {
    /// The account the previous build stored in the Keychain for this URL
    /// (SHA-256 of the normalized URL, not a secret).
    static let gmiAccountDigest = "6326349af393c70aca13d7b8693e5eb68473a3148ed52c3a93a7caa84a83b325"
    static let gmiAccount = CustomEndpoint.keychainAccountPrefix + gmiAccountDigest

    @Test func validatesAndNormalizesTheURLAndModelWithoutChangingTheAPIPath() throws {
        let endpoint = try #require(CustomEndpoint(baseURL: " http://[::1]:8000/api/v1/// ",
                                                   model: " org/model:8b ").normalized())
        #expect(endpoint.baseURL == "http://[::1]:8000/api/v1")
        #expect(endpoint.model == "org/model:8b")
        #expect(BrainLaunch.spec(provider: CustomEndpoint.providerName, model: endpoint.model) == "openai-compatible:org/model:8b")
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "model").normalized()?.baseURL == "https://gpu.example/v1")
        #expect(CustomEndpoint(baseURL: "http://gpu.example/v1", model: "model").normalized() == nil)
        #expect(CustomEndpoint(baseURL: "http://gpu.example/v1", model: "model").normalized(allowCleartext: true) != nil)
        #expect(CustomEndpoint(baseURL: "http://localhost:8000/v1", model: "m").normalized() != nil)
        #expect(CustomEndpoint(baseURL: "http://127.0.0.1:8000/v1", model: "m").normalized() != nil)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "org/model:8b").normalized() != nil)
        for url in ["", "localhost/v1", "ftp://localhost/v1", "http://localhost:90000/v1", "https://localhost/v 1",
                    "https://user:pass@localhost/v1", "https://localhost/v1?token=value", "https://localhost/v1#",
                    "https://localhost/v1\\api"] {
            #expect(CustomEndpoint(baseURL: url, model: "model").normalized() == nil, "\(url)")
        }
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "  ").normalized() == nil)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "one\ntwo").normalized() == nil)
        #expect(CustomEndpoint(baseURL: "", model: "model").urlError() == "Enter a base URL.")
        #expect(CustomEndpoint(baseURL: "https://user:pass@localhost/v1", model: "model").urlError()?
            .contains("Remove credentials") == true)
        #expect(CustomEndpoint(baseURL: "http://gpu.example/v1", model: "model").urlError()
            == "Use HTTPS for an endpoint outside this Mac.")
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "").modelError
            == "Enter the model ID your server expects.")
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "a\nb").modelError
            == "Enter a model ID on one line.")
    }

    @Test func keychainAccountIgnoresTrailingSlashesAndMatchesTheSavedItem() {
        #expect(CustomEndpoint(baseURL: "https://api.gmi-serving.com/v1", model: "one").keychainAccount == Self.gmiAccount)
        #expect(CustomEndpoint(baseURL: " https://api.gmi-serving.com/v1/// ", model: "two").keychainAccount == Self.gmiAccount)
        #expect(CustomEndpoint.keychainAccount(for: "https://api.gmi-serving.com/v1/") == Self.gmiAccount)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "one").keychainAccount
            == CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "two").keychainAccount)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "one").keychainAccount
            != CustomEndpoint(baseURL: "https://gpu.example/other/v1", model: "one").keychainAccount)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "one").keychainAccount
            != CustomEndpoint(baseURL: "https://gpu.example:8443/v1", model: "one").keychainAccount)
        #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "one").keychainAccount
            .hasPrefix(CustomEndpoint.keychainAccountPrefix))
    }

    @Test func providerEntryIsTheBuiltInOpenAICompatibleVendor() {
        let provider = BrainLaunch.provider(named: CustomEndpoint.providerName)
        #expect(provider.name == "Custom endpoint")
        #expect(provider.vendor == "openai-compatible")
        #expect(provider.keyAccount == nil)
        #expect(provider.defaultModel == "")
        #expect(provider.keyHint == "Enter an API key only if your server requires one")
        #expect(BrainLaunch.spec(provider: CustomEndpoint.providerName, model: "org/model:8b") == "openai-compatible:org/model:8b")
        #expect(BrainLaunch.keyAccounts == ["OPENROUTER_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY",
                                            "DEEPSEEK_API_KEY"])
        #expect(BrainLaunch.brainKeyAccounts(provider: CustomEndpoint.providerName, liveProvider: "gemini-live:gemini-4-live")
            == ["GEMINI_API_KEY", "OPENAI_API_KEY"])
        #expect(!ModelChoice.needsRealModel(provider: CustomEndpoint.providerName, keySaved: { _ in false }))
        let first = ModelChoice.firstWorking(keySaved: { $0 == CustomEndpoint.keyEnv }, chatgpt: .unchecked, ollamaModels: [])
        #expect(first.provider == "Demo")
    }

    @Test func keyStateTellsMissingReadableAndUnreadableApart() {
        let account = "account"
        #expect(CustomEndpoint.keyState(account: account, saved: { _ in false }, read: { _ in [:] }) == .missing)
        // An item can exist (attributes readable) while its value cannot be read.
        #expect(CustomEndpoint.keyState(account: account, saved: { _ in true }, read: { _ in [:] }) == .unreadable)
        #expect(CustomEndpoint.keyState(account: account, saved: { _ in true }, read: { _ in [account: ""] }) == .unreadable)
        #expect(CustomEndpoint.keyState(account: account, saved: { _ in true }, read: { _ in [account: "secret"] }) == .readable)
        #expect(CustomEndpoint.unreadableKeyWarning.contains("can’t read it"))
        #expect(CustomEndpoint.unreadableKeyNote.contains("Settings > Models → Custom endpoint"))
    }

    @Test func disclosureNamesTheRemoteEndpointAndNotLoopback() {
        #expect(CustomEndpoint.recipient(baseURL: nil) == nil)
        #expect(CustomEndpoint.recipient(baseURL: "") == nil)
        #expect(CustomEndpoint.recipient(baseURL: "   ") == nil)
        #expect(CustomEndpoint.recipient(baseURL: "http://127.0.0.1:8000/v1") == nil)
        #expect(CustomEndpoint.recipient(baseURL: "http://localhost:8000/v1") == nil)
        #expect(CustomEndpoint.recipient(baseURL: "http://[::1]:8000/v1") == nil)
        #expect(CustomEndpoint.recipient(baseURL: "https://gpu.example/v1/") == "the custom endpoint at https://gpu.example/v1")
        #expect(CustomEndpoint.recipient(baseURL: "not a url") == "the brain’s custom endpoint")
        #expect(CustomEndpoint.recipient(baseURL: "https://gpu.example/v1?x=1") == "the brain’s custom endpoint")

        let spec = "openai-compatible:org/model"
        #expect(Disclosure.recipient(spec: spec, baseURL: { _ in "https://gpu.example/v1/" })
            == "the custom endpoint at https://gpu.example/v1")
        #expect(Disclosure.recipient(spec: spec) == nil)
        #expect(Disclosure.recipient(spec: spec, baseURL: { _ in "http://127.0.0.1:8000/v1" }) == nil)
        // Other self-hosted servers keep their old wording.
        #expect(Disclosure.recipient(spec: "vllm:m", baseURL: { _ in "http://gpu-box.lan:8000/v1" })
            == "the vLLM server at gpu-box.lan")

        #expect(Disclosure.recipients(provider: CustomEndpoint.providerName, model: "org/model", liveProvider: nil,
                                      openAIKey: false, baseURL: { _ in "https://gpu.example/v1/" })
            == ["the custom endpoint at https://gpu.example/v1"])
        let specs = Disclosure.recipients(provider: CustomEndpoint.providerName, model: "org/model", liveProvider: nil,
                                          openAIKey: false, brainSpecs: [spec], baseURL: { _ in "https://gpu.example/v1/" })
        #expect(specs == ["the custom endpoint at https://gpu.example/v1"])
        #expect(Disclosure.recipients(provider: CustomEndpoint.providerName, model: "org/model", liveProvider: nil,
                                      openAIKey: false, baseURL: { _ in "http://127.0.0.1:8000/v1" }) == [])
        #expect(Disclosure.recipients(provider: "OpenAI", model: "gpt-6-luna", liveProvider: nil, openAIKey: false,
                                      brainSpecs: [spec], baseURL: { _ in "https://gpu.example/v1/" })
            == ["OpenAI", "the custom endpoint at https://gpu.example/v1"])
    }

    @Test func brainKeyEntriesRenameTheEndpointKeyAndKeepOtherKeys() {
        let endpoint = CustomEndpoint(baseURL: "https://gpu.example/v1", model: "org/model")
        let account = endpoint.keychainAccount
        var asked: [String] = []
        let read: ([String]) -> [String: String] = { accounts in
            asked = accounts
            return ["OPENAI_API_KEY": "oai", account: "endpoint-secret", "OTHER": "kept"]
        }
        let keys = CustomEndpoint.brainKeyEntries(accounts: ["OPENAI_API_KEY"], endpoint: endpoint, read: read)
        #expect(asked == ["OPENAI_API_KEY", account])
        #expect(keys[CustomEndpoint.keyEnv] == "endpoint-secret")
        #expect(keys[account] == nil)
        #expect(keys["OPENAI_API_KEY"] == "oai" && keys["OTHER"] == "kept")

        // Saved as an empty value: nothing reaches the brain under the new name.
        let empty = CustomEndpoint.brainKeyEntries(accounts: ["OPENAI_API_KEY"], endpoint: endpoint) { _ in
            ["OPENAI_API_KEY": "oai", account: ""]
        }
        #expect(empty[CustomEndpoint.keyEnv] == nil && empty["OPENAI_API_KEY"] == "oai")

        // Not saved at all: other keys pass through untouched.
        let missing = CustomEndpoint.brainKeyEntries(accounts: ["OPENAI_API_KEY"], endpoint: endpoint) { _ in
            ["OPENAI_API_KEY": "oai"]
        }
        #expect(missing[CustomEndpoint.keyEnv] == nil && missing == ["OPENAI_API_KEY": "oai"])

        // Already listed: asked once.
        var count = 0
        _ = CustomEndpoint.brainKeyEntries(accounts: ["OPENAI_API_KEY", account], endpoint: endpoint) { accounts in
            count = accounts.filter { $0 == account }.count
            return [:]
        }
        #expect(count == 1)

        // No endpoint selected: plain read of the accounts.
        let plain = CustomEndpoint.brainKeyEntries(accounts: ["OPENAI_API_KEY"], endpoint: nil) { accounts in
            accounts.reduce(into: [:]) { $0[$1] = "v-" + $1 }
        }
        #expect(plain == ["OPENAI_API_KEY": "v-OPENAI_API_KEY"])
    }

    @Test func extraEnvironmentAndChildEnvironmentCarryTheEndpoint() throws {
        let endpoint = try #require(CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "org/model:8b").normalized())
        let extra = CustomEndpoint.extraEnvironment(endpoint: endpoint)
        #expect(extra == [CustomEndpoint.baseURLEnv: "https://gpu.example/v1",
                         CustomEndpoint.providerEnv: "openai-compatible:org/model:8b"])
        #expect(CustomEndpoint.baseURLEnv == "RASHY_OPENAI_COMPATIBLE_BASE_URL")
        #expect(CustomEndpoint.providerEnv == "RASHY_PROVIDER")
        #expect(CustomEndpoint.keyEnv == "OPENAI_COMPATIBLE_API_KEY")

        let base = ["PATH": "/usr/bin",
                    CustomEndpoint.baseURLEnv: "http://evil.example/v1",
                    CustomEndpoint.providerEnv: "openai:other",
                    CustomEndpoint.keyEnv: "inherited",
                    "RASHY_DEXTER_KEY": "own-server"]
        let env = BrainLaunch.childEnvironment(base: base, keys: [CustomEndpoint.keyEnv: "endpoint-secret"],
                                               ownerToken: "tok", extraEnvironment: extra)
        #expect(env[CustomEndpoint.baseURLEnv] == "https://gpu.example/v1")
        #expect(env[CustomEndpoint.providerEnv] == "openai-compatible:org/model:8b")
        #expect(env[CustomEndpoint.keyEnv] == "endpoint-secret")
        #expect(env["RASHY_APP_KEYS"] == CustomEndpoint.keyEnv)
        #expect(env["PATH"] == "/usr/bin" && env["RASHY_DEXTER_KEY"] == "own-server")
        #expect(env[BrainLaunch.ownerTokenEnv] == "tok")

        // Without the app's own endpoint, the inherited values never leak.
        let plain = BrainLaunch.childEnvironment(base: base, keys: [:])
        #expect(plain[CustomEndpoint.baseURLEnv] == nil && plain[CustomEndpoint.providerEnv] == nil)
        #expect(plain[CustomEndpoint.keyEnv] == nil && plain["RASHY_DEXTER_KEY"] == "own-server")

        // An empty extra value is not set.
        let empty = BrainLaunch.childEnvironment(base: [:], keys: [:],
                                                 extraEnvironment: [CustomEndpoint.baseURLEnv: "", CustomEndpoint.providerEnv: "x"])
        #expect(empty[CustomEndpoint.baseURLEnv] == nil && empty[CustomEndpoint.providerEnv] == "x")
    }

    @Test func brainCommandLaunchesTheAppProviderSpec() throws {
        let app = "/src/rashy/app/build/Rashy.app"
        let cmd = try BrainLaunch.command(install: .init(python: "/x/.venv/bin/python", root: "/x"), bundlePath: app,
                                          uvCandidates: [], host: "127.0.0.1", port: 8765,
                                          providerSpec: "openai-compatible:org/model:8b",
                                          exists: { ["/x/.venv/bin/python", "/x/pyproject.toml"].contains($0) })
        let providerFlag = try #require(cmd.arguments.firstIndex(of: "--app-provider"))
        #expect(cmd.arguments[providerFlag + 1] == "openai-compatible:org/model:8b")
        #expect(!cmd.arguments.joined(separator: " ").contains("RASHY_CUSTOM_API_KEY"))
    }
}
