import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// External dictation through the client seam: spoken text goes out as
/// `input.text.append` with `spoken: true` and no replay/pointer, and the
/// capture panel's frontmost masking keeps Rashy from reporting itself.
@MainActor
@Suite struct DictationClientTests {
    func session(ownerToken: String? = nil) -> (ClientSession, () -> [Envelope]) {
        var cfg = SessionConfig()
        cfg.mode = .dryRun
        cfg.inputTap = false
        cfg.captureEnabled = false
        cfg.ownerToken = ownerToken
        let s = ClientSession(config: cfg)
        var sent: [Envelope] = []
        s.connection.sentTap = { sent.append($0) }
        return (s, { sent })
    }

    @Test func spokenTextIsSentAsTheUsersSpeechWithNoReplayOrPointer() throws {
        let (s, sent) = session()
        s.sendSpokenText("  open Safari \n")
        let env = try #require(sent().last)
        #expect(env.type == EventType.inputTextAppend)
        let payload = try env.payload(InputTextAppend.self)
        #expect(payload.text == "open Safari")
        #expect(payload.spoken == true)
        #expect(payload.replay == nil)
        #expect(payload.pointer == nil)
        #expect(env.data["replay"] == nil)
        #expect(env.data["pointer"] == nil)
        #expect(env.data["spoken"]?.bool == true)
    }

    @Test func emptySpokenTextSendsNothing() {
        let (s, sent) = session()
        s.sendSpokenText("")
        s.sendSpokenText(" \n\t ")
        #expect(sent().isEmpty)
    }

    @Test func typedTextKeepsItsTypedShape() throws {
        let (s, sent) = session()
        s.sendText("do it")
        let payload = try #require(sent().last).payload(InputTextAppend.self)
        #expect(payload.text == "do it")
        #expect(payload.spoken == nil && payload.replay == nil && payload.pointer == nil)
    }

    @Test func dictatedTextWaitsForTheOwnerProofThenSendsSpoken() throws {
        let token = "test-owner-token-" + String(repeating: "0", count: 32)
        let (s, sent) = session(ownerToken: token)
        s.opened()
        s.sendSpokenText("open notes")
        #expect(sent().map(\.type) == [EventType.sessionCreate])  // queued, not sent yet
        guard case .object(let o) = try #require(sent().first).data,
              case .string(let nonce) = o["owner_nonce"] else {
            Issue.record("no owner nonce in session.create")
            return
        }
        var data: [String: JSONValue] = ["session": "s_fake", "brain": "rashy/0.3.1", "provider": "fake:demo"]
        data["owner_proof"] = .string(BrainLaunch.ownerProof(token: token, role: .brain, nonce: nonce))
        s.handle(Envelope(type: EventType.sessionCreated, ts: 0, data: .object(data)))
        let spoken = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(spoken.text == "open notes")
        #expect(spoken.spoken == true)
        #expect(spoken.replay == nil && spoken.pointer == nil)
    }

    @Test func capturePanelOverrideMasksRashyWithThePreviousApp() throws {
        let (s, sent) = session()
        s.frontApp = { FrontmostInfo(name: "Rashy", bundle: Identity.bundleID, pid: 42) }
        s.frontmostOverride = { FrontmostInfo(name: "Safari", bundle: "com.apple.Safari", pid: 77) }
        s.publishState(force: true, readFocus: false)
        let masked = try #require(sent().last { $0.type == EventType.clientState })
        #expect(masked.data["frontmost_app"]?.string == "Safari")

        // Once the panel closes the override goes away and the live front app is reported again.
        s.frontmostOverride = nil
        s.publishState(force: true, readFocus: false)
        let live = try #require(sent().last { $0.type == EventType.clientState })
        #expect(live.data["frontmost_app"]?.string == "Rashy")
    }

    @Test func anOverrideReturningNilDoesNotFallBackToRashy() throws {
        let (s, sent) = session()
        s.frontApp = { FrontmostInfo(name: "Rashy", bundle: Identity.bundleID, pid: 42) }
        s.frontmostOverride = { nil }
        s.publishState(force: true, readFocus: false)
        let masked = try #require(sent().last { $0.type == EventType.clientState })
        #expect(masked.data["frontmost_app"] == nil)
    }

    @Test func wisprProviderUsesLeftOptionAndInjectedStatus() {
        var opened = 0
        let p = WisprFlowProvider(isInstalled: { true }, isRunning: { false }, open: { opened += 1; return true })
        #expect(p.name == "Wispr Flow")
        #expect(p.isInstalled && !p.isRunning)
        #expect(p.trigger == .modifier(58))
        #expect(p.downloadPage.absoluteString == "https://wisprflow.ai/")
        #expect(p.open())
        #expect(opened == 1)
    }
}
