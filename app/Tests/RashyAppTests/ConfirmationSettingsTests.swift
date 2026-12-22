import Foundation
import RashyCore
import Testing
@testable import RashyApp

/// The confirmation countdown default and bounds persist across launches.
@MainActor
@Suite struct ConfirmationSettingsTests {
    private func store() throws -> (UserDefaults, String) {
        let suite = "\(Identity.bundleID).confirmation-tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
        return (defaults, suite)
    }

    @Test func aFreshInstallCountsDownFiveSeconds() throws {
        let (defaults, suite) = try store()
        defer { defaults.removePersistentDomain(forName: suite) }
        let state = AppState(store: defaults)
        #expect(state.countdown == 5)
        #expect(defaults.integer(forKey: "countdown") == 5)
    }

    @Test func settingOutOfRangeClampsAndPersists() throws {
        let (defaults, suite) = try store()
        defer { defaults.removePersistentDomain(forName: suite) }
        let state = AppState(store: defaults)
        state.countdown = 1
        #expect(state.countdown == 3)
        #expect(defaults.integer(forKey: "countdown") == 3)
        state.countdown = 12
        #expect(state.countdown == 10)
        #expect(defaults.integer(forKey: "countdown") == 10)
        state.countdown = 7
        #expect(state.countdown == 7)
        #expect(defaults.integer(forKey: "countdown") == 7)
    }

    @Test func anOldTooShortSavedCountdownMigratesToTheDefault() throws {
        let (defaults, suite) = try store()
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(1, forKey: "countdown")
        let state = AppState(store: defaults)
        #expect(state.countdown == 5)
        #expect(defaults.integer(forKey: "countdown") == 5)
    }

    @Test func aSavedCountdownInsideTheRangeIsKeptAndHighOnesClamp() throws {
        let (defaults, suite) = try store()
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(3, forKey: "countdown")
        #expect(AppState(store: defaults).countdown == 3)
        defaults.set(12, forKey: "countdown")
        let high = AppState(store: defaults)
        #expect(high.countdown == 10)
        #expect(defaults.integer(forKey: "countdown") == 10)
    }
}
