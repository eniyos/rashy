import Foundation
import Testing
@testable import RashyCore

/// External dictation settings, shortcut rules, trigger event plans and the
/// pure hold-to-dictate state machine. No window, no hotkey, no events posted.
@Suite struct DictationTests {
    func freshDefaults() -> UserDefaults {
        let name = "rashy.tests.\(UUID().uuidString)"
        let d = UserDefaults(suiteName: name)!
        d.removePersistentDomain(forName: name)
        return d
    }

    // MARK: Settings

    @Test func dictationDefaultsAreOffWithControlCommandD() {
        let s = CompanionSettings.load(from: freshDefaults())
        #expect(s.dictationEnabled == false)
        #expect(s.dictate == Shortcut.defaultDictate)
        #expect(s.dictate?.display == "⌃⌘D")
        #expect(s.dictationProvider == .wisprFlow)
        #expect(s.dictationProvider.displayName == "Wispr Flow")
        #expect(s.dictationProvider.trigger == .modifier(58))
        #expect(s.dictationProvider.downloadPage.absoluteString == "https://wisprflow.ai/")
    }

    @Test func dictationSettingsRoundTrip() {
        let d = freshDefaults()
        var s = CompanionSettings()
        s.dictationEnabled = true
        s.dictate = Shortcut("option+cmd+j")!
        s.dictationProvider = .wisprFlow
        s.save(to: d)
        let back = CompanionSettings.load(from: d)
        #expect(back == s)
        #expect(back.dictationEnabled)
        #expect(back.dictate?.display == "⌥⌘J")
        #expect(back.dictationProvider == .wisprFlow)
    }

    @Test func explicitNoneForDictateStaysNone() throws {
        let d = freshDefaults()
        var s = CompanionSettings()
        s.dictate = nil
        s.save(to: d)
        #expect(CompanionSettings.load(from: d).dictate == nil)
        // Old saved settings (before dictation existed) get the default.
        d.set(Data(#"{"memoryEnabled":false}"#.utf8), forKey: CompanionSettings.defaultsKey)
        let old = CompanionSettings.load(from: d)
        #expect(old.dictate == .defaultDictate && old.dictationEnabled == false)
    }

    @Test func unknownSavedProviderFallsBackToWisprFlow() {
        let d = freshDefaults()
        d.set(Data(#"{"dictationEnabled":true,"dictationProvider":"superwhisper"}"#.utf8), forKey: CompanionSettings.defaultsKey)
        let s = CompanionSettings.load(from: d)
        #expect(s.dictationProvider == .wisprFlow && s.dictationEnabled)
    }

    @Test func savedDictateThatConflictsFallsBackToNone() throws {
        let d = freshDefaults()
        // Dictate equal to talk, open, or Esc is refused on load.
        let clashing = #"{"talk":{"keyCode":49,"modifiers":["control"]},"open":{"keyCode":49,"modifiers":["shift","cmd"]},"dictate":{"keyCode":49,"modifiers":["control"]}}"#
        d.set(Data(clashing.utf8), forKey: CompanionSettings.defaultsKey)
        #expect(CompanionSettings.load(from: d).dictate == nil)
        let clashingOpen = #"{"talk":{"keyCode":49,"modifiers":["control"]},"open":{"keyCode":2,"modifiers":["control","cmd"]}}"#
        d.set(Data(clashingOpen.utf8), forKey: CompanionSettings.defaultsKey)
        let loaded = CompanionSettings.load(from: d)
        #expect(loaded.talk == .defaultTalk && loaded.open == Shortcut.defaultDictate)
        #expect(loaded.dictate == nil)  // the default ⌃⌘D would clash with open
    }

    // MARK: Shortcut rules

    @Test func dictateIsCheckedAgainstTalkStopAndOpen() {
        #expect(Shortcut.defaultDictate != Shortcut.defaultTalk)
        #expect(Shortcut.defaultDictate != Shortcut.defaultOpen)
        #expect(ShortcutRules.conflict(.defaultDictate) == nil)
        #expect(ShortcutRules.allowed(.defaultDictate, others: [.defaultTalk, .defaultOpen]))
        let clash = ShortcutRules.conflict(.defaultTalk, others: [.defaultTalk, .defaultDictate])
        #expect(clash?.blocking == true)
        #expect(clash?.message == "⌃Space is already a Rashy shortcut. Each one needs its own keys.")
        #expect(ShortcutRules.conflict(.defaultDictate, others: [.defaultDictate])?.blocking == true)
        #expect(!ShortcutRules.allowed(Shortcut("cmd+space")!, others: [.defaultDictate]))
    }

    @Test func dictateShortcutProblemsNameTheConflict() {
        let d = Shortcut.defaultDictate
        #expect(DictationShortcut.problem(dictate: d, talk: .defaultTalk, stop: nil, open: .defaultOpen,
                                          systemHeld: false) == nil)
        #expect(DictationShortcut.problem(dictate: .defaultTalk, talk: .defaultTalk, stop: nil, open: nil,
                                          systemHeld: false)?.contains("talk shortcut") == true)
        #expect(DictationShortcut.problem(dictate: d, talk: .defaultTalk, stop: d, open: nil,
                                          systemHeld: false)?.contains("stop shortcut") == true)
        #expect(DictationShortcut.problem(dictate: d, talk: .defaultTalk, stop: nil, open: d,
                                          systemHeld: false)?.contains("command box") == true)
        #expect(DictationShortcut.problem(dictate: d, talk: .defaultTalk, stop: nil, open: nil,
                                          systemHeld: true)?.contains("keyboard input source") == true)
        #expect(DictationShortcut.problem(dictate: d, talk: .defaultTalk, stop: nil, open: nil,
                                          systemHeld: false, registered: false)?.contains("already used by another app") == true)
    }

    // MARK: Trigger events

    @Test func modifierTriggerPressesAndReleasesWithFlagsChanged() {
        let down = DictationKeyPlan.events(for: .modifier(58), down: true)
        #expect(down == [DictationKeyEvent(phase: .flagsChanged, keyCode: 58, flags: 0x0008_0000, down: true)])
        let up = DictationKeyPlan.events(for: .modifier(58), down: false)
        #expect(up == [DictationKeyEvent(phase: .flagsChanged, keyCode: 58, flags: 0, down: false)])
        // Right Option and left Control carry their own modifier bit.
        #expect(DictationKeyPlan.events(for: .modifier(61), down: true).first?.flags == 0x0008_0000)
        #expect(DictationKeyPlan.events(for: .modifier(59), down: true).first?.flags == 0x0004_0000)
        #expect(DictationKeyPlan.modifierFlag(forKeyCode: 2) == nil)
    }

    @Test func chordTriggerPressesAndReleasesAKeyWithModifierFlags() {
        let chord = DictationTrigger.chord(keyCode: 2, modifiers: [.control, .cmd])
        let down = DictationKeyPlan.events(for: chord, down: true)
        #expect(down == [DictationKeyEvent(phase: .keyDown, keyCode: 2, flags: 0x0014_0000, down: true)])
        let up = DictationKeyPlan.events(for: chord, down: false)
        #expect(up == [DictationKeyEvent(phase: .keyUp, keyCode: 2, flags: 0x0014_0000, down: false)])
        // A chord whose key is itself a modifier is a flagsChanged with both bits.
        let optionChord = DictationTrigger.chord(keyCode: 58, modifiers: [.control])
        #expect(DictationKeyPlan.events(for: optionChord, down: true)
            == [DictationKeyEvent(phase: .flagsChanged, keyCode: 58, flags: 0x000C_0000, down: true)])
        #expect(DictationKeyPlan.events(for: optionChord, down: false)
            == [DictationKeyEvent(phase: .flagsChanged, keyCode: 58, flags: 0x0004_0000, down: false)])
        #expect(DictationKeyPlan.flags([.control, .option, .shift, .cmd]) == 0x001E_0000)
    }

    // MARK: Controller: normal path

    @Test func normalHoldSubmitsOnceAfterSettle() {
        var c = DictationController()
        let pressed = c.press(now: 100)
        #expect(pressed == [.capture(.listening), .triggerDown])
        #expect(c.phase == .listening && c.triggerHeld)

        // A second press while busy is ignored.
        #expect(c.press(now: 100.2).isEmpty)

        let released = c.release(now: 102)
        #expect(released == [.triggerUp, .capture(.waiting)])
        #expect(c.phase == .waiting && !c.triggerHeld)

        // Text arrives, then changes once more inside the settle window.
        #expect(c.textChanged("open", now: 102.3).isEmpty)
        #expect(c.tick(now: 102.5).isEmpty)  // 0.2 s since the change
        #expect(c.textChanged("open Safari", now: 102.6).isEmpty)
        #expect(c.tick(now: 102.8).isEmpty)  // still settling
        #expect(c.tick(now: 103.0) == [.closeCapture, .finish(.submitted("open Safari"))])
        #expect(c.phase == .idle)

        // Nothing arrives twice; late text after submit is ignored.
        #expect(c.tick(now: 103.1).isEmpty)
        #expect(c.textChanged("open Safari again", now: 103.2).isEmpty)
        #expect(c.tick(now: 104).isEmpty)
    }

    @Test func releaseAtTheHoldBoundaryProceeds() {
        var c = DictationController()
        _ = c.press(now: 100)
        let out = c.release(now: 100 + DictationController.minHold)
        #expect(out == [.triggerUp, .capture(.waiting)])
        #expect(c.phase == .waiting)
    }

    @Test func submittedTextIsTrimmedAndEmptyTextNeverSubmits() {
        var c = DictationController()
        _ = c.press(now: 100)
        _ = c.release(now: 102)
        _ = c.textChanged("   \n ", now: 102.1)
        #expect(c.tick(now: 103).isEmpty)  // whitespace is not a request
        _ = c.textChanged("  scroll down \n", now: 103.1)
        #expect(c.tick(now: 103.5) == [.closeCapture, .finish(.submitted("scroll down"))])
    }

    // MARK: Controller: short hold, timeout, cancel, failure

    @Test func shortHoldReleasesTheTriggerAndHints() {
        var c = DictationController()
        _ = c.press(now: 100)
        let out = c.release(now: 100.3)  // < 0.55 s
        #expect(out == [.triggerUp, .closeCapture, .finish(.shortHold)])
        #expect(c.phase == .idle && !c.triggerHeld)
        #expect(c.textChanged("late text", now: 100.4).isEmpty)
        #expect(c.tick(now: 200).isEmpty)
    }

    @Test func waitingTimeoutShowsNoticeAndSendsNothing() {
        var c = DictationController()
        _ = c.press(now: 100)
        #expect(c.release(now: 102) == [.triggerUp, .capture(.waiting)])
        #expect(c.tick(now: 111.9).isEmpty)  // 9.9 s
        #expect(c.tick(now: 112.0) == [.closeCapture, .finish(.timedOut)])
        #expect(c.phase == .idle && !c.triggerHeld)
        #expect(c.textChanged("too late", now: 112.1).isEmpty)
        #expect(c.tick(now: 113).isEmpty)
    }

    @Test func maxHoldTimeoutReleasesTheStillHeldTrigger() {
        var c = DictationController()
        _ = c.press(now: 100)
        #expect(c.tick(now: 159.9).isEmpty)
        let out = c.tick(now: 100 + DictationController.maxHold)
        #expect(out == [.triggerUp, .closeCapture, .finish(.timedOut)])
        #expect(c.phase == .idle && !c.triggerHeld)
        // The user's later key-up is ignored: the trigger was already released once.
        #expect(c.release(now: 165).isEmpty)
    }

    @Test func cancelDuringHoldAndWhileWaitingReleasesTheTriggerOnceAndSendsNothing() {
        // Cancel while held: Stop / Esc / rebind.
        var c = DictationController()
        _ = c.press(now: 100)
        #expect(c.cancel() == [.triggerUp, .closeCapture])
        #expect(c.phase == .idle && !c.triggerHeld)
        #expect(c.cancel().isEmpty)  // idempotent
        #expect(c.release(now: 101).isEmpty)
        #expect(c.textChanged("late", now: 101.1).isEmpty)
        #expect(c.tick(now: 120).isEmpty)

        // Cancel while waiting: the trigger was already released, so no second key-up.
        _ = c.press(now: 200)
        _ = c.release(now: 202)
        #expect(c.cancel() == [.closeCapture])
        #expect(c.textChanged("late text", now: 202.5).isEmpty)
        #expect(c.tick(now: 230).isEmpty)
    }

    @Test func terminateReleasesAHeldTrigger() {
        var c = DictationController()
        _ = c.press(now: 100)
        #expect(c.terminate() == [.triggerUp, .closeCapture])
        #expect(c.phase == .idle && !c.triggerHeld)
        #expect(c.terminate().isEmpty)
    }

    @Test func triggerFailureClosesCaptureWithoutReleasingSomethingThatNeverPressed() {
        var c = DictationController()
        _ = c.press(now: 100)
        #expect(c.triggerFailed() == [.closeCapture, .finish(.triggerFailed)])
        #expect(c.phase == .idle && !c.triggerHeld)
        #expect(c.triggerFailed().isEmpty)
        #expect(c.release(now: 101).isEmpty)
    }

    // MARK: Copy

    @Test func noticesSayWhatHappenedAndWhatToCheck() {
        let short = CompanionNotice.dictationShortHold("⌃⌘D")
        #expect(short.short == "Hold the key while you speak")
        #expect(short.full.contains("⌃⌘D") && short.full.contains("half a second"))
        #expect(CompanionNotice.dictationTimeout.short == "Wispr Flow didn't return text")
        #expect(CompanionNotice.dictationTimeout.full.contains("Microphone, Accessibility and Input Monitoring"))
        #expect(CompanionNotice.dictationNotInstalled.short == "Wispr Flow not found")
        #expect(CompanionNotice.dictationNotInstalled.full.contains("Wispr Flow not found — Open download page"))
        #expect(CompanionNotice.dictationTriggerFailed.full.contains("Accessibility"))
        #expect(CompanionNotice.dictationOpening.full.contains("not running"))
        #expect(CompanionNotice.dictationTimeout.short.count <= CompanionNotice.limit)
        #expect(CompanionNotice.dictationOpening.short.count <= CompanionNotice.limit)
    }
}
