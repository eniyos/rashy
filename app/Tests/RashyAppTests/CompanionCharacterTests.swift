import Foundation
import RashyClient
import RashyCore
import Testing
@testable import RashyApp

/// Picking a companion character in Settings persists across launches,
/// defaults to Lufy and drives the overlay model every sprite reads.
@MainActor
@Suite struct CompanionCharacterTests {
    private func store() throws -> (UserDefaults, String) {
        let suite = "\(Identity.bundleID).companion-tests.\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        return (store, suite)
    }

    @Test func defaultsToLufyAndDrivesTheOverlayModel() throws {
        let (store, suite) = try store()
        defer { store.removePersistentDomain(forName: suite) }
        let state = AppState(store: store)
        #expect(state.companionCharacter == .luffy)
        #expect(state.overlay.model.character == .luffy)
        #expect(CursorCharacter.allCases.first == .luffy)
        #expect(CursorCharacter.originals.count == 4)
    }

    @Test func pickingACharacterPersistsAndUpdatesTheCompanion() throws {
        let (store, suite) = try store()
        defer { store.removePersistentDomain(forName: suite) }
        let state = AppState(store: store)
        for character in CursorCharacter.allCases {
            state.companionCharacter = character
            #expect(state.overlay.model.character == character)
            #expect(store.string(forKey: "companionCharacter") == character.rawValue)
        }
        // A second launch (a new AppState on the same store) restores the last pick.
        let relaunched = AppState(store: store)
        #expect(relaunched.companionCharacter == .nori)
        #expect(relaunched.overlay.model.character == .nori)
    }

    @Test func unknownStoredCharacterFallsBackToLufy() throws {
        let (store, suite) = try store()
        defer { store.removePersistentDomain(forName: suite) }
        store.set("not-a-character", forKey: "companionCharacter")
        let state = AppState(store: store)
        #expect(state.companionCharacter == .luffy)
        #expect(state.overlay.model.character == .luffy)
    }
}
