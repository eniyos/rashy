import Foundation
import Testing
@testable import RashyCore

/// The external dictation disclosure: Wispr Flow gets the voice, Rashy gets
/// only the finished text, and Wispr Flow is never one of Rashy's recipients.
@Suite struct ExternalDictationDisclosureTests {
    @Test func externalDictationDisclosesWisprAndScopesRashysOwnVoice() {
        let openAI = Disclosure.externalDictation(recipients: ["OpenAI"])
        #expect(openAI.contains("Dictation with Wispr Flow:"))
        #expect(openAI.contains("your voice is recorded and sent to Wispr Flow's servers to become text"))
        #expect(openAI.contains("model improvement and dictation cloud storage"))
        #expect(openAI.contains("Rashy receives only the finished text and sends it to OpenAI as your request."))

        let local = Disclosure.externalDictation(recipients: [])
        #expect(local.contains("Rashy receives only the finished text and keeps it on this Mac."))
        #expect(!local.contains("sends it to"))

        let many = Disclosure.externalDictation(recipients: ["OpenAI", "Google"])
        #expect(many.contains("sends it to OpenAI and Google as your request."))

        #expect(Disclosure.pushToTalkScope.contains("Rashy's own push-to-talk"))
        #expect(Disclosure.pushToTalkScope.contains("recorded and sent to Wispr Flow"))
        #expect(Disclosure.externalDictationRow.contains("your voice goes to Wispr Flow"))
        #expect(Disclosure.externalDictationRow.contains("Rashy receives only the finished text"))
    }

    @Test func wisprIsNeverARashyRecipient() {
        let combos: [(String, String?, String?)] = [
            ("OpenAI", nil, nil), ("Anthropic", nil, nil), ("DeepSeek", "deepseek-flash", nil),
            ("OpenRouter", "google/gemini-3.1-flash-lite", "gemini-live:gemini-4-live"),
            ("Demo", nil, nil), ("Local", nil, "gemini-live:gemini-4-live"),
        ]
        for (provider, model, live) in combos {
            for key in [false, true] {
                for local in [false, true] {
                    let r = Disclosure.recipients(provider: provider, model: model, liveProvider: live,
                                                  openAIKey: key, voiceLocal: local)
                    #expect(!r.contains { $0.localizedCaseInsensitiveContains("wispr") }, "\(provider): \(r)")
                }
            }
        }
        // The disclosure of the first run stays the same unless external
        // dictation is on; when on, the external sentence is appended.
        let plain = Disclosure.firstRun(recipients: ["OpenAI"])
        let sentence = Disclosure.externalDictation(recipients: ["OpenAI"])
        #expect(Disclosure.firstRun(recipients: ["OpenAI"], externalDictation: sentence) == plain + " " + sentence)
        #expect(Disclosure.firstRun(recipients: ["OpenAI"], externalDictation: "") == plain)
        #expect(Disclosure.firstRun(recipients: ["OpenAI"], externalDictation: nil) == plain)
        let demo = Disclosure.firstRun(provider: "Demo", model: nil, liveProvider: "gemini-live:gemini-4-live",
                                       liveOn: false, openAIKey: false, externalDictation: sentence)
        #expect(demo == Disclosure.firstRun(recipients: []) + " " + sentence)
        // Existing first-run disclosure claims are unchanged and still name no Wispr.
        #expect(!plain.contains("Wispr"))
    }
}
