import Foundation

/// The external dictation apps Rashy can drive. Wispr Flow is the first and
/// only provider wired in; the protocol shape keeps the door open for others.
public enum DictationProviderKind: String, Codable, CaseIterable, Sendable {
    case wisprFlow = "wispr-flow"

    public var displayName: String { "Wispr Flow" }

    public var bundleIdentifier: String { "com.electron.wispr-flow" }

    /// The page "Open download page" opens when the app is not installed.
    public var downloadPage: URL {
        switch self {
        case .wisprFlow: return URL(string: "https://wisprflow.ai/")!
        }
    }

    /// The push-to-talk key Rashy synthesizes for this provider. Wispr Flow's
    /// default (and this Mac's configured) push-to-talk is left Option hold.
    public var trigger: DictationTrigger {
        switch self {
        case .wisprFlow: return .modifier(Keys.codes["option"] ?? 58)
        }
    }

    /// One line for Settings: what the user must leave the provider's own
    /// push-to-talk set to.
    public var triggerNote: String {
        switch self {
        case .wisprFlow: return "Rashy presses and releases Wispr Flow's push-to-talk key (left Option hold) for you. Keep Wispr Flow's push-to-talk set to left Option in Wispr Flow > Settings > General > Shortcuts."
        }
    }
}

/// A key or chord held for the duration of a dictation. Pure, so the exact
/// event sequence posted to the provider is tested without posting anything.
public enum DictationTrigger: Equatable, Sendable {
    /// One modifier key held alone (left Option is key code 58).
    case modifier(UInt16)
    /// A key held with modifiers (a chord).
    case chord(keyCode: UInt16, modifiers: Set<Shortcut.Modifier>)
}

/// One OS key event of a synthetic dictation trigger.
public struct DictationKeyEvent: Equatable, Sendable {
    public enum Phase: Equatable, Sendable { case flagsChanged, keyDown, keyUp }
    public var phase: Phase
    public var keyCode: UInt16
    /// CGEventFlags raw bits carried by the event.
    public var flags: UInt64
    /// True for key-down and modifier press, false for key-up and modifier release.
    public var down: Bool

    public init(phase: Phase, keyCode: UInt16, flags: UInt64, down: Bool) {
        self.phase = phase
        self.keyCode = keyCode
        self.flags = flags
        self.down = down
    }
}

/// The exact key events for a trigger's press and release. Modifier keys
/// must be `flagsChanged` events (a `keyDown` for Option is not what a
/// global event tap sees when the user presses Option); regular keys in a
/// chord are `keyDown`/`keyUp` carrying the chord's modifier flags.
public enum DictationKeyPlan {
    public static func flags(_ modifiers: Set<Shortcut.Modifier>) -> UInt64 {
        var f: UInt64 = 0
        if modifiers.contains(.control) { f |= 0x0004_0000 }
        if modifiers.contains(.option) { f |= 0x0008_0000 }
        if modifiers.contains(.shift) { f |= 0x0002_0000 }
        if modifiers.contains(.cmd) { f |= 0x0010_0000 }
        return f
    }

    /// The modifier flag of a modifier key code (left/right, function).
    public static func modifierFlag(forKeyCode code: UInt16) -> UInt64? {
        switch code {
        case 54, 55: return 0x0010_0000  // cmd
        case 56, 60: return 0x0002_0000  // shift
        case 58, 61: return 0x0008_0000  // option
        case 59, 62: return 0x0004_0000  // control
        case 63: return 0x0080_0000  // fn
        default: return nil
        }
    }

    public static func events(for trigger: DictationTrigger, down: Bool) -> [DictationKeyEvent] {
        switch trigger {
        case .modifier(let code):
            if let flag = modifierFlag(forKeyCode: code) {
                return [DictationKeyEvent(phase: .flagsChanged, keyCode: code, flags: down ? flag : 0, down: down)]
            }
            return [DictationKeyEvent(phase: down ? .keyDown : .keyUp, keyCode: code, flags: 0, down: down)]
        case .chord(let keyCode, let modifiers):
            let base = flags(modifiers)
            if let own = modifierFlag(forKeyCode: keyCode) {
                return [DictationKeyEvent(phase: .flagsChanged, keyCode: keyCode,
                                          flags: down ? base | own : base, down: down)]
            }
            return [DictationKeyEvent(phase: down ? .keyDown : .keyUp, keyCode: keyCode, flags: base, down: down)]
        }
    }
}

/// Pure state machine for one hold-to-dictate gesture. The AppKit shell feeds
/// it clock ticks, field text changes, release and cancel, and executes the
/// effects it returns. No microphone, no clipboard, no session here.
public struct DictationController: Equatable, Sendable {
    public enum Phase: Equatable, Sendable { case idle, listening, waiting }
    public enum Outcome: Equatable, Sendable {
        case submitted(String)
        case cancelled
        case shortHold
        case timedOut
        case triggerFailed
    }
    public enum Effect: Equatable, Sendable {
        /// Show (or update) the focused capture panel for this phase.
        case capture(Phase)
        /// Post the provider's push-to-talk press.
        case triggerDown
        /// Post the provider's push-to-talk release. Sent at most once per press.
        case triggerUp
        /// Close the capture panel and restore the previous app.
        case closeCapture
        /// Tell the app how the gesture ended.
        case finish(Outcome)
    }

    /// A tap shorter than this is ignored by Wispr Flow (official: "A tap
    /// shorter than half a second does not paste").
    public static let minHold: Double = 0.55
    /// Never hold the synthetic trigger longer than this.
    public static let maxHold: Double = 60
    /// Quiet time after the pasted text stops changing before submitting it.
    public static let settle: Double = 0.35
    /// How long to wait for the provider's paste after release.
    public static let timeout: Double = 10

    public private(set) var phase: Phase = .idle
    /// True while the synthetic trigger is down (so every press gets one release).
    public private(set) var triggerHeld = false
    public private(set) var draft = ""
    public private(set) var lastTextAt: Double?
    private var heldAt: Double?
    private var releasedAt: Double?

    public init() {}

    public mutating func press(now: Double) -> [Effect] {
        guard phase == .idle else { return [] }  // busy: ignore a second press
        phase = .listening
        triggerHeld = true
        heldAt = now
        releasedAt = nil
        lastTextAt = nil
        draft = ""
        // Focus the capture field before the provider starts, so the paste
        // at release lands in Rashy's field and nowhere else.
        return [.capture(.listening), .triggerDown]
    }

    public mutating func release(now: Double) -> [Effect] {
        guard phase == .listening else { return [] }
        triggerHeld = false
        var out: [Effect] = [.triggerUp]
        if now - (heldAt ?? now) + 1e-9 < Self.minHold {
            reset()
            out.append(.closeCapture)
            out.append(.finish(.shortHold))
            return out
        }
        phase = .waiting
        releasedAt = now
        if !draft.isEmpty { lastTextAt = lastTextAt ?? now }
        out.append(.capture(.waiting))
        return out
    }

    public mutating func textChanged(_ text: String, now: Double) -> [Effect] {
        guard phase != .idle else { return [] }  // late text after cancel or submit is ignored
        guard text != draft else { return [] }
        draft = text
        lastTextAt = now
        return []
    }

    public mutating func tick(now: Double) -> [Effect] {
        switch phase {
        case .idle:
            return []
        case .listening:
            guard let heldAt, now - heldAt >= Self.maxHold else { return [] }
            triggerHeld = false
            reset()
            return [.triggerUp, .closeCapture, .finish(.timedOut)]
        case .waiting:
            let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty, let lastTextAt, now - lastTextAt >= Self.settle {
                reset()
                return [.closeCapture, .finish(.submitted(text))]
            }
            guard let releasedAt, now - releasedAt >= Self.timeout else { return [] }
            var out: [Effect] = []
            if triggerHeld {
                triggerHeld = false
                out.append(.triggerUp)
            }
            reset()
            out.append(contentsOf: [.closeCapture, .finish(.timedOut)])
            return out
        }
    }

    /// Stop/Esc/rebind/toggle-off: release a held trigger, close the panel,
    /// send nothing. Safe to call when idle.
    public mutating func cancel() -> [Effect] {
        var out: [Effect] = []
        if triggerHeld {
            triggerHeld = false
            out.append(.triggerUp)
        }
        let wasActive = phase != .idle
        reset()
        if wasActive { out.append(.closeCapture) }
        return out
    }

    /// App termination: the same guarantee as cancel, with a name that says why.
    public mutating func terminate() -> [Effect] { cancel() }

    /// The synthetic trigger could not be posted (no Post Events access):
    /// close the panel and say so; nothing was pressed so nothing is released.
    public mutating func triggerFailed() -> [Effect] {
        guard phase != .idle || triggerHeld else { return [] }
        triggerHeld = false
        reset()
        return [.closeCapture, .finish(.triggerFailed)]
    }

    private mutating func reset() {
        phase = .idle
        triggerHeld = false
        draft = ""
        heldAt = nil
        releasedAt = nil
        lastTextAt = nil
    }
}

/// What Settings and notices say about the dictation shortcut and the
/// Wispr Flow hand-off. Pure so the wording is tested.
public enum DictationShortcut {
    /// Why the dictation shortcut cannot work on this Mac; nil when it can.
    public static func problem(dictate: Shortcut, talk: Shortcut, stop: Shortcut?, open: Shortcut?,
                               systemHeld: Bool, registered: Bool = true) -> String? {
        let fix = "Pick another in Settings > Shortcuts > Dictate with Wispr Flow (hold)."
        if dictate == talk { return "\(dictate.display) is your talk shortcut, so it cannot also start dictation. \(fix)" }
        if dictate == stop { return "\(dictate.display) is your stop shortcut, so it cannot also start dictation. \(fix)" }
        if dictate == open { return "\(dictate.display) opens the command box, so it cannot also start dictation. \(fix)" }
        if systemHeld { return "\(dictate.display) switches the keyboard input source on this Mac. \(fix)" }
        if !registered { return "\(dictate.display) is already used by another app. \(fix)" }
        return nil
    }
}

/// Status lines for the capture panel and notices for each way a dictation
/// gesture ends. Pure strings, shared with the tests.
public enum DictationCopy {
    public static let panelTitle = "Dictate with Wispr Flow"
    public static let fieldPrompt = "Speak now…"
    public static let listeningStatus = "Listening — speak while holding the key"
    public static let transcribingStatus = "Transcribing with Wispr Flow…"
}

extension CompanionNotice {
    public static func dictationShortHold(_ shortcut: String) -> CompanionNotice {
        CompanionNotice(short: "Hold the key while you speak",
                        full: "A tap shorter than half a second is too short for Wispr Flow to paste. Hold \(shortcut) while you speak, then release.")
    }

    public static let dictationTimeout = CompanionNotice(
        short: "Wispr Flow didn't return text",
        full: "Wispr Flow didn't return text. Check Wispr Flow is running, signed in, and has Microphone, Accessibility and Input Monitoring in System Settings > Privacy & Security.")

    public static let dictationTriggerFailed = CompanionNotice(
        short: "Can't trigger Wispr Flow",
        full: "Rashy could not press Wispr Flow's push-to-talk key. Allow Rashy in System Settings > Privacy & Security > Accessibility (or Input Monitoring), then try again.")

    public static let dictationNotInstalled = CompanionNotice(
        short: "Wispr Flow not found",
        full: "Wispr Flow not found — Open download page in Settings > Voice > Dictate with Wispr Flow to install it from wisprflow.ai, then hold the dictation key again.")

    public static let dictationOpening = CompanionNotice(
        short: "Opening Wispr Flow…",
        full: "Wispr Flow was not running, so Rashy is opening it. Hold the dictation key again once it is ready.")
}
