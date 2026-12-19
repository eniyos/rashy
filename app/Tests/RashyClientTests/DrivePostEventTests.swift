import Testing
@testable import RashyClient
@testable import RashyCore

/// A Drive session without post-event access must refuse before it connects,
/// naming the page macOS shows, rather than posting nothing.
@Suite struct DrivePostEventTests {
    @Test func driveWithoutPostEventAccessRefusesBeforeConnecting() {
        var cfg = SessionConfig()
        cfg.mode = .drive
        cfg.driveConsent = true
        cfg.inputTap = false
        cfg.postEventsAllowed = { false }
        let s = ClientSession(config: cfg)
        var why: String?
        s.events.disconnected = { why = $0 }
        s.start()
        #expect(why?.contains("System Settings > Privacy & Security > Accessibility") == true)
        #expect(why?.contains("quit and reopen Rashy") == true)
        #expect(!s.connection.isOpen)
    }

    @Test func backgroundIsNotGatedByPostEventAccess() {
        var cfg = SessionConfig()
        cfg.mode = .background
        cfg.inputTap = false
        cfg.postEventsAllowed = { false }
        let s = ClientSession(config: cfg)
        var why: String?
        s.events.disconnected = { why = $0 }
        s.start()
        #expect(why == nil)
        s.close()
    }
}
