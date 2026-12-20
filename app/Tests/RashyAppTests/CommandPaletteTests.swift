import RashyClient
import RashyCore
import Testing
@testable import RashyApp

@MainActor @Test func paletteDoesNotOfferUnconsentedDriveOrUnavailableUpdates() {
    let choices = AppCommandPalette.choices(mode: .guide, driveAllowed: false, models: [.init("demo", "Demo")],
                                             currentModel: "demo", canCheckForUpdates: false)
    #expect(!choices.contains { $0.id == .mode(.drive) || $0.id == .updates })
    #expect(choices.first { $0.id == .mode(.guide) }?.detail == "Current")
    #expect(ShChoice.matching(choices, query: "switch model demo").map(\.id) == [.model("demo")])
}

@MainActor @Test func paletteOffersDriveAndUpdatesWhenAvailable() {
    let ids = AppCommandPalette.choices(mode: .background, driveAllowed: true, models: [], currentModel: "",
                                        canCheckForUpdates: true).map(\.id)
    #expect(ids.contains(.mode(.drive)))
    #expect(ids.contains(.updates))
    #expect(ids.contains(.settings))
    #expect(ids.contains(.history))
}
