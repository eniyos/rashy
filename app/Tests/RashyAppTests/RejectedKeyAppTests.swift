import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore
@testable import RashyApp

/// A saved API key the brain's vendor refused: the brain says so
/// (`error` code `key_rejected`, after falling back to the offline checker
/// and speech on this Mac). The app shows the whole reason in What happened
/// and keeps it in Settings > Models until a key is saved, removed or the
/// brain restarts.
@MainActor
struct RejectedKeyAppTests {
    static let message = "OpenAI rejected the saved API key (HTTP 401); the safety check uses the offline checker "
        + "and speech-to-text uses this Mac instead. Replace or remove the key in Settings > Models."

    @Test func aRejectedKeyIsShownInWhatHappenedAndClearedWhenTheKeyChanges() throws {
        let state = onboardingState()
        let s = ClientSession(config: SessionConfig(), overlay: state.overlay)
        state.session = s
        state.wire(s)
        state.showAnswer("The invoice total is 120 EUR.")
        #expect(!state.answerIsProblem && state.keyProblem == nil)

        s.handle(try Envelope(type: EventType.error, ts: 0,
                              data: JSONValue.from(ErrorEvent(code: "key_rejected", message: Self.message))))
        #expect(state.keyProblem == Self.message)
        #expect(state.answer == Self.message && state.answerIsProblem)
        #expect(state.overlay.model.state == .error)
        #expect(state.overlay.model.labelText == "Saved API key refused")

        var applied = 0
        state.applyBrainSettings = { applied += 1 }
        state.keyRemoved(account: "OPENAI_API_KEY")
        #expect(state.keyProblem == nil && applied == 1)

        state.keyProblem = Self.message
        state.keySaved(account: "OPENAI_API_KEY")
        #expect(state.keyProblem == nil && applied == 2)
    }
}
