import Combine
import Foundation

/// The beats of the Rashy launch splash, tuned shorter than the 13.5 s
/// reference so a desktop launch never drags. All values are seconds.
struct SplashTimeline: Equatable, Sendable {
    var nebulaInEnd: Double = 0.55
    var nebulaFadeStart: Double = 2.55
    var nebulaFadeEnd: Double = 3.25
    var cometStart: Double = 3.55
    var cometHeadEnd: Double = 3.90
    var cometEnd: Double = 4.45
    var backdropLiftStart: Double = 3.98
    var backdropLiftEnd: Double = 4.80
    var wordmarkStart: Double = 4.45
    var wordmarkEnd: Double = 5.05
    var taglineStart: Double = 4.95
    var taglineEnd: Double = 5.55
    var controlsStart: Double = 4.80
    var controlsEnd: Double = 5.30
    var total: Double = 5.60

    static let desktop = SplashTimeline()

    func phase(at time: Double) -> SplashPhase {
        let t = min(max(time, 0), total)
        if t >= total { return .final }
        if t < nebulaFadeStart { return .nebula }
        if t < nebulaFadeEnd { return .fade }
        if t < cometStart { return .blackout }
        if t < cometEnd { return .comet }
        return .lockup
    }

    /// Every value the views draw at a moment in the sequence. Reduced motion
    /// jumps straight to the final lockup, with no nebula or rotation.
    func look(at time: Double, reduceMotion: Bool = false) -> SplashLook {
        guard !reduceMotion else { return finalLook() }
        let t = min(max(time, 0), total)
        if t >= total { return finalLook(time: t) }
        let fade = ramp(t, nebulaFadeStart, nebulaFadeEnd)
        let lift = ramp(t, backdropLiftStart, backdropLiftEnd)
        let cometLinear = clamp((t - cometStart) / (cometEnd - cometStart))
        let comet = easeOut(cometLinear)
        let tailStart = cometStart + 0.12
        return SplashLook(
            time: t,
            phase: phase(at: t),
            starOpacity: 1 - 0.55 * fade * (1 - lift),
            nebulaOpacity: min(ramp(t, 0, nebulaInEnd), 1 - fade),
            nebulaDrift: clamp(t / nebulaFadeEnd),
            backdropLift: lift,
            cometProgress: comet,
            cometHead: ramp(t, cometStart, cometHeadEnd),
            cometTail: ramp(t, tailStart, cometEnd),
            wordmark: ramp(t, wordmarkStart, wordmarkEnd),
            tagline: ramp(t, taglineStart, taglineEnd),
            controls: ramp(t, controlsStart, controlsEnd),
            isFinal: false
        )
    }

    func finalLook(time: Double = SplashTimeline.desktop.total) -> SplashLook {
        SplashLook(
            time: time,
            phase: .final,
            starOpacity: 1,
            nebulaOpacity: 0,
            nebulaDrift: 1,
            backdropLift: 1,
            cometProgress: 1,
            cometHead: 1,
            cometTail: 1,
            wordmark: 1,
            tagline: 1,
            controls: 1,
            isFinal: true
        )
    }

    private func clamp(_ x: Double) -> Double { min(max(x, 0), 1) }

    private func ramp(_ t: Double, _ a: Double, _ b: Double) -> Double {
        guard b > a else { return t >= b ? 1 : 0 }
        let x = clamp((t - a) / (b - a))
        return x * x * (3 - 2 * x)
    }

    private func easeOut(_ x: Double) -> Double {
        let v = 1 - clamp(x)
        return 1 - v * v * v
    }
}

enum SplashPhase: String, CaseIterable, Sendable {
    case nebula, fade, blackout, comet, lockup, final
}

/// Normalised drawing values at one instant of the splash.
struct SplashLook: Equatable, Sendable {
    var time: Double
    var phase: SplashPhase
    var starOpacity: Double
    var nebulaOpacity: Double
    var nebulaDrift: Double
    var backdropLift: Double
    var cometProgress: Double
    var cometHead: Double
    var cometTail: Double
    var wordmark: Double
    var tagline: Double
    var controls: Double
    var isFinal: Bool
}

enum SplashOutcome: Equatable, Sendable {
    case continueToApp
    case skip
}

enum SplashControl: String, CaseIterable, Equatable, Sendable {
    case continueButton
    case skip

    var next: SplashControl { self == .continueButton ? .skip : .continueButton }
    var previous: SplashControl { self == .continueButton ? .skip : .continueButton }
}

enum SplashKey: Equatable, Sendable {
    case escape
    case returnKey
    case space
    case tab
}

/// Keyboard and pointer decisions for the launch splash, kept apart from the
/// views so they can be tested without a window or a rendered frame.
@MainActor
final class LaunchSplashModel: ObservableObject {
    let timeline: SplashTimeline
    let reduceMotion: Bool
    let startedAt: Date
    @Published private(set) var introComplete: Bool
    @Published private(set) var finished: SplashOutcome?
    @Published private(set) var focused: SplashControl = .continueButton
    @Published private(set) var pressed: SplashControl?
    @Published private(set) var skippedAhead = false
    var onFinish: (SplashOutcome) -> Void
    var onAnnounce: (String) -> Void
    private var announcedReady = false

    init(timeline: SplashTimeline = .desktop, reduceMotion: Bool = false, startedAt: Date = Date(),
         onAnnounce: @escaping (String) -> Void = { _ in },
         onFinish: @escaping (SplashOutcome) -> Void = { _ in }) {
        self.timeline = timeline
        self.reduceMotion = reduceMotion
        self.startedAt = startedAt
        self.introComplete = reduceMotion
        self.onAnnounce = onAnnounce
        self.onFinish = onFinish
    }

    var isSettled: Bool { reduceMotion || skippedAhead || introComplete }
    var isFinished: Bool { finished != nil }

    func elapsed(at date: Date) -> Double {
        if isSettled { return timeline.total }
        return min(max(date.timeIntervalSince(startedAt), 0), timeline.total)
    }

    func remaining(at date: Date) -> Double {
        max(0, timeline.total - elapsed(at: date))
    }

    func look(at date: Date) -> SplashLook {
        timeline.look(at: elapsed(at: date), reduceMotion: reduceMotion)
    }

    /// The splash view calls this once it is on screen with reduced motion,
    /// so VoiceOver hears the state change after the window exists.
    func announceWhenVisible() {
        announceReady()
    }

    /// The scheduled intro timer marks the layout final and tells VoiceOver.
    func introDidFinish() {
        guard !isSettled else { return }
        introComplete = true
        announceReady()
    }

    /// A click or tap on the backdrop during the intro jumps to the final
    /// layout without dismissing the splash.
    func backgroundTap() {
        guard finished == nil, !isSettled else { return }
        skippedAhead = true
        introComplete = true
        announceReady()
    }

    func key(_ key: SplashKey, shift: Bool = false) {
        guard finished == nil else { return }
        switch key {
        case .escape:
            finish(.skip)
        case .tab:
            focused = shift ? focused.previous : focused.next
        case .returnKey, .space:
            activate(focused)
        }
    }

    func pointerDown(_ control: SplashControl) {
        guard finished == nil else { return }
        pressed = control
    }

    func pointerUp(_ control: SplashControl) {
        guard finished == nil else {
            pressed = nil
            return
        }
        let down = pressed
        pressed = nil
        if down == control { activate(control) }
    }

    func pointerCancelled() {
        pressed = nil
    }

    func activate(_ control: SplashControl) {
        guard finished == nil else { return }
        finish(control == .continueButton ? .continueToApp : .skip)
    }

    func skip() {
        activate(.skip)
    }

    private func finish(_ outcome: SplashOutcome) {
        guard finished == nil else { return }
        finished = outcome
        pressed = nil
        onFinish(outcome)
    }

    private func announceReady() {
        guard !announcedReady else { return }
        announcedReady = true
        onAnnounce("Rashy ready. Press Continue or Skip.")
    }
}

/// Which launches get the splash. Shot, render, self-test, automation and
/// login-item launches never do.
enum LaunchSplashPolicy {
    static let disablingFlags = ["--self-test", "--shot", "--render-onboarding", "--render-splash", "--no-splash"]

    static func shouldShow(arguments: [String], environment: [String: String] = ProcessInfo.processInfo.environment,
                           isLoginItem: Bool = false, isTestHost: Bool = false) -> Bool {
        if isLoginItem || isTestHost { return false }
        if environment["RASHY_NO_SPLASH"] == "1" || environment["XCTestConfigurationFilePath"] != nil { return false }
        for flag in disablingFlags where arguments.contains(flag) || arguments.contains(where: { $0.hasPrefix(flag + "=") }) {
            return false
        }
        return true
    }
}

/// Where the splash hands off when it finishes or is skipped.
enum LaunchDestination: Equatable, Sendable {
    case onboarding
    case menuBar(openCommandBox: Bool)
}

enum LaunchHandoff {
    static func destination(onboarded: Bool, outcome: SplashOutcome?) -> LaunchDestination {
        guard onboarded else { return .onboarding }
        return .menuBar(openCommandBox: outcome == .continueToApp)
    }
}
