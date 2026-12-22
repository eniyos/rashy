import AppKit
import SwiftUI
import Testing
@testable import RashyApp

// MARK: - Timeline and drawing values

@Test func splashTimelineHasThePlannedBeats() {
    let timeline = SplashTimeline.desktop
    #expect(timeline.phase(at: 0) == .nebula)
    #expect(timeline.phase(at: timeline.nebulaFadeStart - 0.001) == .nebula)
    #expect(timeline.phase(at: timeline.nebulaFadeStart + 0.001) == .fade)
    #expect(timeline.phase(at: timeline.nebulaFadeEnd + 0.001) == .blackout)
    #expect(timeline.phase(at: timeline.cometStart + 0.001) == .comet)
    #expect(timeline.phase(at: timeline.cometEnd + 0.001) == .lockup)
    #expect(timeline.phase(at: timeline.total - 0.001) == .lockup)
    #expect(timeline.phase(at: timeline.total) == .final)
    #expect(timeline.phase(at: 100) == .final)
    // In the spirit of the 13.5 s reference, tuned so a desktop launch does not drag.
    #expect(timeline.total >= 4.0 && timeline.total <= 7.0)
    #expect(timeline.nebulaFadeStart > timeline.nebulaInEnd)
    #expect(timeline.cometStart > timeline.nebulaFadeEnd)
    #expect(timeline.taglineEnd <= timeline.total)
}

@Test func splashLookRunsFromNebulaThroughBlackoutToTheFinalLockup() {
    let timeline = SplashTimeline.desktop
    let start = timeline.look(at: 0)
    #expect(start.phase == .nebula)
    #expect(start.nebulaOpacity == 0)
    #expect(start.cometHead == 0)
    #expect(start.wordmark == 0)
    #expect(start.tagline == 0)
    #expect(!start.isFinal)

    let nebula = timeline.look(at: 1.3)
    #expect(nebula.phase == .nebula)
    #expect(nebula.nebulaOpacity > 0.99)
    #expect(nebula.cometProgress == 0)
    #expect(nebula.backdropLift == 0)
    #expect(nebula.wordmark == 0)
    #expect(!nebula.isFinal)

    let blackout = timeline.look(at: (timeline.nebulaFadeEnd + timeline.cometStart) / 2)
    #expect(blackout.phase == .blackout)
    #expect(blackout.nebulaOpacity < 0.001)
    #expect(blackout.cometHead == 0)
    #expect(blackout.backdropLift < 0.001)
    #expect(blackout.starOpacity < 0.6)

    let ignite = timeline.look(at: timeline.cometStart + 0.12)
    #expect(ignite.phase == .comet)
    #expect(ignite.cometHead > 0 && ignite.cometHead < 1)
    #expect(ignite.cometTail == 0)

    let flight = timeline.look(at: (timeline.cometStart + timeline.cometEnd) / 2)
    #expect(flight.phase == .comet)
    #expect(flight.cometHead == 1)
    #expect(flight.cometProgress > 0 && flight.cometProgress < 1)
    #expect(flight.cometTail > 0 && flight.cometTail < 1)
    #expect(flight.wordmark == 0)

    let final = timeline.look(at: timeline.total)
    #expect(final.isFinal)
    #expect(final.phase == .final)
    #expect(final == timeline.finalLook(time: timeline.total))
    #expect(final.nebulaOpacity == 0)
    #expect(final.backdropLift == 1)
    #expect(final.cometProgress == 1 && final.cometHead == 1 && final.cometTail == 1)
    #expect(final.wordmark == 1 && final.tagline == 1 && final.controls == 1)

    var lastWordmark = -1.0, lastTagline = -1.0, lastControls = -1.0, lastComet = -1.0
    for i in 0...120 {
        let look = timeline.look(at: Double(i) * 0.05)
        #expect(look.wordmark >= lastWordmark)
        #expect(look.tagline >= lastTagline)
        #expect(look.controls >= lastControls)
        #expect(look.cometProgress >= lastComet)
        #expect(look.wordmark <= 1 && look.tagline <= 1 && look.controls <= 1)
        lastWordmark = look.wordmark
        lastTagline = look.tagline
        lastControls = look.controls
        lastComet = look.cometProgress
    }
}

@Test func reducedMotionShowsTheFinalLayoutAtEveryMoment() {
    let timeline = SplashTimeline.desktop
    let final = timeline.finalLook()
    #expect(timeline.look(at: 0, reduceMotion: true) == final)
    #expect(timeline.look(at: 1.4, reduceMotion: true) == final)
    #expect(timeline.look(at: 3.7, reduceMotion: true) == final)
    #expect(timeline.look(at: timeline.total, reduceMotion: true) == final)
    #expect(final.nebulaOpacity == 0)
    #expect(final.cometProgress == 1)
    #expect(final.wordmark == 1 && final.tagline == 1 && final.controls == 1)
}

// MARK: - State machine and input

@MainActor @Test func modelStartsOnContinueAndReturnActivatesItOnce() {
    var outcomes: [SplashOutcome] = []
    let model = LaunchSplashModel(startedAt: Date(timeIntervalSince1970: 10),
                                  onFinish: { outcomes.append($0) })
    #expect(model.focused == .continueButton)
    #expect(model.finished == nil)
    #expect(!model.isSettled)
    model.key(.returnKey)
    #expect(model.finished == .continueToApp)
    #expect(outcomes == [.continueToApp])

    model.activate(.continueButton)
    model.activate(.skip)
    model.skip()
    model.key(.escape)
    model.key(.space)
    model.key(.tab)
    model.pointerDown(.skip)
    model.pointerUp(.skip)
    model.backgroundTap()
    #expect(outcomes == [.continueToApp])
    #expect(model.pressed == nil)
}

@MainActor @Test func spaceActivatesTheFocusedControl() {
    var outcomes: [SplashOutcome] = []
    let model = LaunchSplashModel(startedAt: Date(), onFinish: { outcomes.append($0) })
    model.key(.tab)
    #expect(model.focused == .skip)
    model.key(.space)
    #expect(model.finished == .skip)
    #expect(outcomes == [.skip])

    var continued: [SplashOutcome] = []
    let other = LaunchSplashModel(startedAt: Date(), onFinish: { continued.append($0) })
    other.key(.space)
    #expect(other.finished == .continueToApp)
    #expect(continued == [.continueToApp])
}

@MainActor @Test func escapeAndSkipCancelWhileContinueActivates() {
    let start = Date(timeIntervalSince1970: 20)
    var escapeOutcomes: [SplashOutcome] = []
    let withEscape = LaunchSplashModel(startedAt: start, onFinish: { escapeOutcomes.append($0) })
    withEscape.key(.escape)
    #expect(withEscape.finished == .skip)
    #expect(escapeOutcomes == [.skip])

    var skipOutcomes: [SplashOutcome] = []
    let withSkip = LaunchSplashModel(startedAt: start, onFinish: { skipOutcomes.append($0) })
    withSkip.activate(.skip)
    #expect(withSkip.finished == .skip)
    #expect(skipOutcomes == [.skip])

    var continueOutcomes: [SplashOutcome] = []
    let withContinue = LaunchSplashModel(startedAt: start, onFinish: { continueOutcomes.append($0) })
    withContinue.activate(.continueButton)
    #expect(withContinue.finished == .continueToApp)
    #expect(continueOutcomes == [.continueToApp])
    #expect(SplashOutcome.skip != SplashOutcome.continueToApp)
}

@MainActor @Test func pointerPressReleaseAndCancellationAreDistinct() {
    var outcomes: [SplashOutcome] = []
    let model = LaunchSplashModel(startedAt: Date(), onFinish: { outcomes.append($0) })
    model.pointerDown(.continueButton)
    #expect(model.pressed == .continueButton)
    #expect(model.finished == nil)
    model.pointerUp(.continueButton)
    #expect(model.pressed == nil)
    #expect(model.finished == .continueToApp)
    #expect(outcomes == [.continueToApp])
    model.pointerUp(.continueButton)
    #expect(outcomes == [.continueToApp])

    var cancelledOutcomes: [SplashOutcome] = []
    let cancelled = LaunchSplashModel(startedAt: Date(), onFinish: { cancelledOutcomes.append($0) })
    cancelled.pointerDown(.continueButton)
    cancelled.pointerCancelled()
    #expect(cancelled.pressed == nil)
    #expect(cancelled.finished == nil)
    #expect(cancelledOutcomes.isEmpty)

    cancelled.pointerDown(.continueButton)
    cancelled.pointerUp(.skip)
    #expect(cancelled.finished == nil)
    #expect(cancelled.pressed == nil)

    cancelled.pointerDown(.skip)
    #expect(cancelled.pressed == .skip)
    cancelled.pointerUp(.skip)
    #expect(cancelled.finished == .skip)
    #expect(cancelledOutcomes == [.skip])
}

@MainActor @Test func backgroundTapFastForwardsWithoutDismissing() {
    var outcomes: [SplashOutcome] = []
    var announcements: [String] = []
    let start = Date(timeIntervalSince1970: 30)
    let model = LaunchSplashModel(startedAt: start,
                                  onAnnounce: { announcements.append($0) },
                                  onFinish: { outcomes.append($0) })
    #expect(!model.isSettled)
    model.backgroundTap()
    #expect(model.isSettled)
    #expect(model.skippedAhead)
    #expect(model.introComplete)
    #expect(model.finished == nil)
    #expect(outcomes.isEmpty)
    #expect(model.elapsed(at: start) == model.timeline.total)
    #expect(model.look(at: start).isFinal)
    #expect(announcements.count == 1)
    #expect(model.focused == .continueButton)

    model.backgroundTap()
    #expect(outcomes.isEmpty)
    #expect(announcements.count == 1)
    model.key(.returnKey)
    #expect(model.finished == .continueToApp)
    #expect(outcomes == [.continueToApp])
}

@MainActor @Test func introTimerSettlesTheLayoutOnceAndAnnouncesReady() {
    var announcements: [String] = []
    let start = Date(timeIntervalSince1970: 40)
    let model = LaunchSplashModel(startedAt: start,
                                  onAnnounce: { announcements.append($0) },
                                  onFinish: { _ in })
    #expect(model.elapsed(at: start.addingTimeInterval(1.5)) == 1.5)
    #expect(model.elapsed(at: start.addingTimeInterval(99)) == model.timeline.total)
    #expect(model.remaining(at: start.addingTimeInterval(1.0)) == model.timeline.total - 1.0)
    #expect(!model.isSettled)
    model.introDidFinish()
    #expect(model.isSettled)
    #expect(model.introComplete)
    #expect(!model.skippedAhead)
    #expect(model.elapsed(at: start) == model.timeline.total)
    #expect(model.look(at: start).isFinal)
    #expect(announcements.count == 1)
    #expect(announcements.first?.contains("Continue") == true)
    model.introDidFinish()
    #expect(announcements.count == 1)
}

@MainActor @Test func reducedMotionModelIsFinalAndUsableAtOnce() {
    var outcomes: [SplashOutcome] = []
    var announcements: [String] = []
    let start = Date(timeIntervalSince1970: 50)
    let model = LaunchSplashModel(reduceMotion: true, startedAt: start,
                                  onAnnounce: { announcements.append($0) },
                                  onFinish: { outcomes.append($0) })
    #expect(model.isSettled)
    #expect(model.introComplete)
    #expect(!model.skippedAhead)
    #expect(model.look(at: start) == model.timeline.finalLook())
    #expect(announcements.isEmpty)
    model.announceWhenVisible()
    #expect(announcements.count == 1)
    #expect(announcements.first?.contains("Continue") == true)
    model.announceWhenVisible()
    #expect(announcements.count == 1)
    model.key(.space)
    #expect(model.finished == .continueToApp)
    #expect(outcomes == [.continueToApp])

    var skipped: [SplashOutcome] = []
    let other = LaunchSplashModel(reduceMotion: true, startedAt: start, onFinish: { skipped.append($0) })
    other.key(.escape)
    #expect(other.finished == .skip)
    #expect(skipped == [.skip])
}

@MainActor @Test func tabMovesFocusInALoopAndIgnoresShiftForActivation() {
    let model = LaunchSplashModel(startedAt: Date())
    #expect(model.focused == .continueButton)
    model.key(.tab)
    #expect(model.focused == .skip)
    model.key(.tab)
    #expect(model.focused == .continueButton)
    model.key(.tab, shift: true)
    #expect(model.focused == .skip)
    model.key(.tab, shift: true)
    #expect(model.focused == .continueButton)
    model.key(.returnKey, shift: true)
    #expect(model.finished == .continueToApp)
}

// MARK: - Launch policy and handoff

@Test func splashPolicySkipsNonGUILaunches() {
    #expect(LaunchSplashPolicy.shouldShow(arguments: ["RashyApp"], environment: [:], isLoginItem: false))
    #expect(LaunchSplashPolicy.shouldShow(arguments: ["RashyApp", "some-file"], environment: [:], isLoginItem: false))
    for flag in ["--self-test", "--shot", "--render-onboarding", "--render-splash", "--no-splash"] {
        #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp", flag, "value"], environment: [:]))
    }
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp", "--shot=popover"], environment: [:]))
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp", "--no-splash=true"], environment: [:]))
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp"], environment: ["RASHY_NO_SPLASH": "1"]))
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp"], environment: ["XCTestConfigurationFilePath": "/tmp/x"]))
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp"], environment: [:], isLoginItem: true))
    #expect(!LaunchSplashPolicy.shouldShow(arguments: ["RashyApp"], environment: [:], isTestHost: true))
}

@Test func handoffKeepsOnboardingAndOpensRashyOnlyOnContinue() {
    #expect(LaunchHandoff.destination(onboarded: false, outcome: .continueToApp) == .onboarding)
    #expect(LaunchHandoff.destination(onboarded: false, outcome: .skip) == .onboarding)
    #expect(LaunchHandoff.destination(onboarded: false, outcome: nil) == .onboarding)
    #expect(LaunchHandoff.destination(onboarded: true, outcome: .continueToApp) == .menuBar(openCommandBox: true))
    #expect(LaunchHandoff.destination(onboarded: true, outcome: .skip) == .menuBar(openCommandBox: false))
    #expect(LaunchHandoff.destination(onboarded: true, outcome: nil) == .menuBar(openCommandBox: false))
}

// MARK: - Desktop layout, contrast and VoiceOver

@Test func splashWindowAndLayoutAreLandscapeAndAdapt() {
    let defaultSize = LaunchSplashWindowSpec.defaultSize
    #expect(defaultSize.width > defaultSize.height)
    #expect(defaultSize == NSSize(width: 1040, height: 640))
    let minSize = LaunchSplashWindowSpec.minSize
    #expect(minSize.width < defaultSize.width && minSize.height < defaultSize.height)
    #expect(minSize.width > minSize.height)
    #expect(LaunchSplashWindowSpec.fittedSize(in: NSRect(x: 0, y: 0, width: 1440, height: 900)) == defaultSize)
    #expect(LaunchSplashWindowSpec.fittedSize(in: NSRect(x: 0, y: 0, width: 900, height: 600)) == NSSize(width: 804, height: 504))
    #expect(LaunchSplashWindowSpec.fittedSize(in: NSRect(x: 0, y: 0, width: 700, height: 500)) == minSize)

    let wide = SplashLayout(size: defaultSize)
    #expect(!wide.compact)
    #expect(wide.mark.width > wide.mark.height)
    let small = SplashLayout(size: CGSize(width: 720, height: 460))
    #expect(small.compact)
    let tall = SplashLayout(size: CGSize(width: 520, height: 720))
    #expect(tall.compact)
    let stackHeight = small.mark.height + small.wordmarkSize + small.taglineSize + 24 * small.k
    #expect(stackHeight < 460 - 140)
}

@Test func splashPaletteMeetsContrast() {
    let pairs: [(String, UInt32, UInt32)] = [
        ("ink on deep space", OB.inkHex.dark, 0x080B10),
        ("caption on deep space", OB.ink2Hex.dark, 0x080B10),
        ("ink on slate", OB.inkHex.dark, 0x1E232C),
        ("caption on slate", OB.ink2Hex.dark, 0x1E232C),
        ("button text on sage", OB.actionTextHex.dark, OB.actionHex.dark),
    ]
    for (name, text, background) in pairs {
        #expect(OB.contrast(text, background) >= 4.5, "\(name): \(OB.contrast(text, background))")
    }
    #expect(OB.contrast(OB.focusHex.dark, 0x080B10) >= 3)
    #expect(OB.contrast(OB.focusHex.dark, 0x11151C) >= 3)
    #expect(OB.contrast(OB.focusHex.dark, 0x1E232C) >= 3)
}

@MainActor @Test func splashStageGivesVoiceOverLabelsAndHints() async {
    try? await Task.sleep(nanoseconds: 2_000_000)
    _ = NSApplication.shared
    OBAccessibilityLog.entries = []
    OBAccessibilityLog.recording = true
    defer { OBAccessibilityLog.recording = false }
    let stage = LaunchSplashStage(look: SplashTimeline.desktop.finalLook(), focused: .continueButton,
                                  pressed: nil, reduceMotion: true)
        .frame(width: 160, height: 100)
        .environment(\.colorScheme, .dark)
    let renderer = ImageRenderer(content: stage)
    renderer.scale = 0.5
    let appearance = NSAppearance(named: .darkAqua) ?? NSAppearance.currentDrawing()
    var image: CGImage?
    appearance.performAsCurrentDrawingAppearance { image = renderer.cgImage }
    #expect(image != nil)

    let entries = OBAccessibilityLog.entries
    #expect(entries.contains { $0.label == "Rashy" && !$0.control })
    #expect(entries.contains { $0.label == "Say it once. It runs the steps." && !$0.control })
    let continueEntry = entries.first { $0.label == "Continue" }
    #expect(continueEntry?.control == true)
    #expect(continueEntry?.hint?.contains("Return") == true)
    let skipEntry = entries.first { $0.label == "Skip" }
    #expect(skipEntry?.control == true)
    #expect(skipEntry?.hint?.contains("Esc") == true)
    for entry in entries where entry.control {
        #expect(!(entry.hint ?? "").isEmpty, "\(entry.label) has no hint")
    }
}

@Test func windowKeyCodesMapToSplashKeys() {
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 53) == .escape)
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 36) == .returnKey)
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 76) == .returnKey)
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 49) == .space)
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 48) == .tab)
    #expect(LaunchSplashWindow.splashKey(forKeyCode: 0) == nil)
}

@MainActor @Test func splashWindowIsResizableLandscapeAndRoutesKeysToTheModel() {
    _ = NSApplication.shared
    let model = LaunchSplashModel(reduceMotion: true, startedAt: Date())
    let window = LaunchSplashWindowFactory.make(model: model, onClose: {}, onKey: { model.key($0, shift: $1) })
    defer { window.close() }
    #expect(window.styleMask.contains(.resizable))
    #expect(window.styleMask.contains(.fullSizeContentView))
    #expect(window.minSize == LaunchSplashWindowSpec.minSize)
    let content = window.contentView?.frame.size ?? .zero
    #expect(content.width > content.height)
    #expect(window.delegate != nil)
    if let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                    windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                                    charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53) {
        window.sendEvent(event)
    }
    #expect(model.finished == .skip)
}
