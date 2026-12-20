import Foundation
import Testing
@testable import RashyApp
@testable import RashyCore

@MainActor
@Test func applyingACustomEndpointPersistsItAndAppliesBrainSettings() throws {
    let suite = "ai.rashy.test.custom-endpoint.\(UUID())"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let state = AppState(store: defaults)
    var applied = 0
    state.applyBrainSettings = { applied += 1 }
    state.applyCustomEndpoint(CustomEndpoint(baseURL: "", model: "not-ready"))
    #expect(applied == 0)
    state.applyCustomEndpoint(CustomEndpoint(baseURL: "https://gpu.example/v1/", model: "org/vision:8b"))
    #expect(applied == 1)
    #expect(state.brainProviderSpec == "custom:org/vision:8b")
    #expect(state.missingKey == nil)
    #expect(state.recipients(includeLive: false).contains("the custom endpoint at https://gpu.example/v1"))
    state.selectSettingsProvider("Demo")
    let reloaded = AppState(store: defaults)
    reloaded.applyBrainSettings = { applied += 1 }
    #expect(reloaded.provider == "Demo")
    reloaded.selectSettingsProvider(CustomEndpoint.providerName)
    #expect(reloaded.brainProviderSpec == "custom:org/vision:8b")
    #expect(reloaded.selectedCustomEndpoint?.baseURL == "https://gpu.example/v1")
    #expect(applied == 2)
}
