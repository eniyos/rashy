import AppKit
import RashyCore
import Testing
@testable import RashyApp

@MainActor
@Test func dockVisibilityDefaultsOnAndPersistsPolicyChanges() throws {
    let suite = "\(Identity.bundleID).dock-tests.\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { store.removePersistentDomain(forName: suite) }
    let state = AppState(store: store)
    #expect(state.showInDock && state.activationPolicy == .regular)

    var policies: [NSApplication.ActivationPolicy] = []
    state.dockPreferenceChanged = { policies.append($0) }
    state.showInDock = false
    #expect(policies == [.accessory])
    #expect(AppState(store: store).activationPolicy == .accessory)

    state.showInDock = true
    #expect(policies == [.accessory, .regular])
    #expect(AppState(store: store).activationPolicy == .regular)
}
