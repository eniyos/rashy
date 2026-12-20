import Testing
@testable import RashyCore

@Test func validatesCustomEndpointWithoutChangingItsAPIPath() throws {
    let endpoint = try #require(CustomEndpoint(baseURL: " http://[::1]:8000/api/v1/// ", model: " org/model:8b ").normalized())
    #expect(endpoint.baseURL == "http://[::1]:8000/api/v1")
    #expect(BrainLaunch.spec(provider: CustomEndpoint.providerName, model: endpoint.model) == "custom:org/model:8b")
    #expect(CustomEndpoint(baseURL: "http://gpu.example/v1", model: "model").normalized() == nil)
    #expect(CustomEndpoint(baseURL: "http://gpu.example/v1", model: "model").normalized(allowCleartext: true) != nil)
    for url in ["", "localhost/v1", "ftp://localhost/v1", "http://localhost:90000/v1", "https://localhost/v 1",
                "https://user:pass@localhost/v1", "https://localhost/v1?token=value", "https://localhost/v1#"] {
        #expect(CustomEndpoint(baseURL: url, model: "model").normalized() == nil)
    }
    #expect(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "  ").normalized() == nil)
}

@Test func customKeyScopeDependsOnURLNotModel() throws {
    let one = try #require(CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "one").normalized())
    let two = try #require(CustomEndpoint(baseURL: "https://gpu.example/v1", model: "two").normalized())
    let other = try #require(CustomEndpoint(baseURL: "https://gpu.example/other/v1", model: "one").normalized())
    #expect(one.keychainAccount == two.keychainAccount)
    #expect(one.keychainAccount != other.keychainAccount)
    #expect(!ModelChoice.needsRealModel(provider: CustomEndpoint.providerName, keySaved: { _ in false }))
    #expect(ModelChoice.firstWorking(keySaved: { $0 == CustomEndpoint.keyEnv }, chatgpt: .unchecked, ollamaModels: []).provider == "Demo")
    let env = BrainLaunch.childEnvironment(
        base: [CustomEndpoint.keyEnv: "inherited", CustomEndpoint.baseURLEnv: other.baseURL], keys: [:],
        customBaseURL: one.baseURL
    )
    #expect(env[CustomEndpoint.keyEnv] == nil)
    #expect(env[CustomEndpoint.baseURLEnv] == one.baseURL)
}

@Test func disclosureNamesTheRemoteCustomAPIAndNotLoopback() {
    let spec = "custom:org/model"
    #expect(Disclosure.recipient(spec: spec) == "the brain’s custom endpoint")
    #expect(Disclosure.recipient(spec: spec, baseURL: { _ in "http://127.0.0.1:8000/v1" }) == nil)
    #expect(Disclosure.recipient(spec: spec, baseURL: { _ in "https://gpu.example/v1/" }) == "the custom endpoint at https://gpu.example/v1")
}
