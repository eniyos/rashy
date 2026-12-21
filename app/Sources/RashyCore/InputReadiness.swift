import Foundation

/// What stops a typed or spoken request before Rashy can act on it,
/// checked when the request is made, so a missing permission is named in the
/// answer card instead of the request going nowhere.
///
/// The usual case is an install done by someone else (or by an AI agent in a
/// terminal): the permissions end up on the terminal, not on Rashy.app,
/// and Rashy "does not take input". Each problem says it is Rashy that
/// needs the switch, where the switch is, and what to do after.
public enum InputReadiness {
    public enum Input: Sendable { case typed, spoken }

    /// Why the app cannot send screen frames right now. The raw values are the
    /// protocol's client.state.frames_unavailable codes.
    public enum CaptureIssue: String, Codable, Equatable, Sendable {
        case screenLocked = "screen_locked"
        case displayAsleep = "display_asleep"
        case noDisplay = "no_display"
        case screenRecording = "screen_recording"
        case framesMissing = "frames_missing"
        case captureStartFailed = "capture_start_failed"
    }

    /// What macOS reports about the screen right now, read without prompting
    /// and without capturing anything.
    public struct ScreenState: Equatable, Sendable {
        public var isLocked: Bool
        public var isAsleep: Bool
        public var hasDisplay: Bool
        /// CGPreflightScreenCaptureAccess(): false can be stale while frames
        /// still arrive, so callers check actual frames too.
        public var canRecord: Bool

        public init(isLocked: Bool = false, isAsleep: Bool = false, hasDisplay: Bool = true, canRecord: Bool = true) {
            self.isLocked = isLocked
            self.isAsleep = isAsleep
            self.hasDisplay = hasDisplay
            self.canRecord = canRecord
        }

        /// The reason the screen cannot be captured, nil when it looks capturable.
        public var issue: CaptureIssue? {
            if isLocked { return .screenLocked }
            if !hasDisplay { return .noDisplay }
            if isAsleep { return .displayAsleep }
            if !canRecord { return .screenRecording }
            return nil
        }
    }

    public enum Microphone: String, Codable, Sendable {
        case allowed
        case notAsked = "not-asked"
        case denied
        case restricted
    }

    /// The app's own grants, read without prompting.
    public struct Permissions: Equatable, Sendable {
        /// `CGPreflightScreenCaptureAccess()`. It can say no while capture
        /// works (right after a grant, or after an update), so it is never
        /// the only evidence: see `screenFramesSeen`.
        public var screenRecording: Bool
        public var accessibility: Bool
        public var microphone: Microphone
        /// A real screen frame (not the gray self-test frame) arrived from
        /// the capture stream within `framesSeenWindow`. ScreenCaptureKit
        /// delivers no frame without the grant, so this proves it works.
        public var screenFramesSeen: Bool
        /// Why capture is not delivering frames right now (locked screen,
        /// sleeping display, no display, Screen Recording off, or no frames
        /// from a running capture). Nil when capture is fine or not expected.
        public var captureIssue: CaptureIssue?

        public init(screenRecording: Bool, accessibility: Bool, microphone: Microphone,
                    screenFramesSeen: Bool = false, captureIssue: CaptureIssue? = nil) {
            self.screenRecording = screenRecording
            self.accessibility = accessibility
            self.microphone = microphone
            self.screenFramesSeen = screenFramesSeen
            self.captureIssue = captureIssue
        }

        /// Screen Recording works: macOS says so, or a frame just proved it.
        public var screenRecordingWorks: Bool { screenRecording || screenFramesSeen }
    }

    /// How recent a captured frame must be to count as proof of the grant.
    public static let framesSeenWindow: TimeInterval = 5

    /// True when `lastFrame` is within `framesSeenWindow` before `now`.
    public static func framesSeen(lastFrame: Date?, now: Date = Date()) -> Bool {
        guard let lastFrame else { return false }
        let age = now.timeIntervalSince(lastFrame)
        return age >= 0 && age <= framesSeenWindow
    }

    public struct Problem: Equatable, Sendable {
        /// Stable name, also written to the status file `rashy-client doctor` reads.
        public let id: String
        /// Short, for the companion (40 characters at most).
        public let short: String
        /// What is missing and how to fix it.
        public let full: String
    }

    static let settings = "System Settings > Privacy & Security"

    public static func screenRecording() -> Problem {
        Problem(id: "screen-recording", short: "Allow Screen Recording for Rashy",
                full: "Rashy cannot see the screen: Screen Recording is off for Rashy. Open \(settings) > "
                    + "Screen & System Audio Recording, turn on Rashy (not your terminal), then quit and reopen Rashy. "
                    + "If it is already on, remove Rashy with - and add this copy with +.")
    }

    public static func screenLocked() -> Problem {
        Problem(id: "screen-locked", short: "Unlock your Mac",
                full: "Rashy cannot see the screen: your Mac's screen is locked. Unlock your Mac and try again.")
    }

    public static func displayAsleep() -> Problem {
        Problem(id: "display-asleep", short: "Wake your Mac's display",
                full: "Rashy cannot see the screen: your Mac's display is asleep. Wake it and try again.")
    }

    public static func noDisplay() -> Problem {
        Problem(id: "no-display", short: "No display to capture",
                full: "Rashy cannot see the screen: no display is available. Connect a display and try again.")
    }

    public static func noScreenFrames() -> Problem {
        Problem(id: "no-screen-frames", short: "No screen frames arriving",
                full: "Rashy cannot see the screen: no screen frames are arriving from the app. "
                    + "If your Mac is locked or asleep, unlock it and try again. Otherwise allow Screen Recording "
                    + "for Rashy in \(settings) > Screen & System Audio Recording.")
    }

    public static func captureStartFailed() -> Problem {
        Problem(id: "capture-start-failed", short: "Screen capture failed to start",
                full: "Rashy cannot see the screen: screen capture failed to start. "
                    + "Unlock or wake your Mac and try again; if it still fails, reconnect Rashy.")
    }

    /// The problem that describes an issue.
    public static func problem(for issue: CaptureIssue) -> Problem {
        switch issue {
        case .screenLocked: return screenLocked()
        case .displayAsleep: return displayAsleep()
        case .noDisplay: return noDisplay()
        case .screenRecording: return screenRecording()
        case .framesMissing: return noScreenFrames()
        case .captureStartFailed: return captureStartFailed()
        }
    }

    /// Settings note for a switch that is on in System Settings but does not
    /// hold for this copy of Rashy: macOS keeps the grant of an older build
    /// (an update or a rebuild changes the signature). Nil when nothing is off.
    public static func staleGrantNote(_ p: Permissions, controlName: String = ControlPermission.name()) -> String? {
        var off: [String] = []
        if !p.screenRecordingWorks { off.append("Screen Recording") }
        if !p.accessibility { off.append(controlName) }
        guard !off.isEmpty else { return nil }
        return "Already on for Rashy in System Settings? macOS can keep the entry of an older copy after an "
            + "update or a rebuild. In \(off.joined(separator: " and ")), select Rashy, remove it with -, "
            + "add this copy with +, then quit and reopen Rashy."
    }

    public static func accessibility(controlName: String = ControlPermission.name()) -> Problem {
        Problem(id: "accessibility",
                short: controlName == "Accessibility" ? "Allow Accessibility for Rashy" : "Allow Rashy in Protection Override",
                full: "Rashy cannot read or use other apps: \(controlName) is off for Rashy, so no screen is sent "
                    + "and nothing is clicked or typed. Open \(settings) > \(controlName), turn on Rashy "
                    + "(not your terminal). If it is already on, turn it off and on again, or remove Rashy with - "
                    + "and add this copy with +.")
    }

    public static func microphone(_ state: Microphone) -> Problem? {
        switch state {
        case .allowed, .notAsked:
            return nil  // not asked yet: starting the mic asks macOS
        case .denied:
            return Problem(id: "microphone", short: "Allow the microphone for Rashy",
                           full: "Rashy cannot hear you: the microphone is off for Rashy. Open \(settings) > "
                               + "Microphone and turn on Rashy, or type your request instead.")
        case .restricted:
            return Problem(id: "microphone", short: "The microphone is blocked here",
                           full: "Rashy cannot hear you: the microphone is restricted on this Mac (by a profile "
                               + "or Screen Time). Type your request instead.")
        }
    }

    /// Every problem for this input, most basic first. A locked screen, a
    /// sleeping display, no display or no frames arriving is named before the
    /// permissions that may also be off. Screen Recording and Accessibility
    /// matter in every mode: without Accessibility, frames are held (password
    /// fields cannot be hidden), so the model sees nothing.
    public static func problems(_ p: Permissions, for input: Input,
                                controlName: String = ControlPermission.name()) -> [Problem] {
        var out: [Problem] = []
        if input == .spoken, let mic = microphone(p.microphone) { out.append(mic) }
        if let issue = p.captureIssue, issue != .screenRecording {
            out.append(problem(for: issue))
        }
        if !p.screenRecordingWorks || p.captureIssue == .screenRecording { out.append(screenRecording()) }
        if !p.accessibility { out.append(accessibility(controlName: controlName)) }
        return out
    }

    /// The problem that stops this request, nil when it can go.
    public static func blocking(_ p: Permissions, for input: Input,
                                controlName: String = ControlPermission.name()) -> Problem? {
        problems(p, for: input, controlName: controlName).first
    }

    // MARK: - Status file for `rashy-client doctor`

    /// What the app found, written to Application Support so `rashy-client doctor`
    /// (run in a terminal, whose own permissions are a different app's) can
    /// say what Rashy.app itself is missing. No keys, no text, no paths
    /// other than the app's own.
    public struct Status: Codable, Equatable, Sendable {
        public var version = 1
        public var checkedAt: String
        public var appPath: String
        /// What macOS's preflight says.
        public var screenRecording: Bool
        /// A captured frame arrived in the last few seconds. True with
        /// `screenRecording` false means the preflight was wrong.
        public var screenFramesSeen: Bool
        /// Why frames are not arriving right now, nil when capture is fine.
        public var captureIssue: CaptureIssue?
        public var accessibility: Bool
        public var microphone: Microphone
        /// "saved", "missing" or "not-needed" for the selected model.
        public var modelKey: String
        public var provider: String
        /// Nil when the talk shortcut works.
        public var talkShortcutProblem: String?
        public var problems: [String]

        enum CodingKeys: String, CodingKey {
            case version, checkedAt = "checked_at", appPath = "app_path", screenRecording = "screen_recording"
            case screenFramesSeen = "screen_frames_seen", captureIssue = "capture_issue", accessibility, microphone
            case modelKey = "model_key", provider, talkShortcutProblem = "talk_shortcut_problem", problems
        }

        public init(checkedAt: Date, appPath: String, permissions p: Permissions, provider: String,
                    modelKey: String, talkShortcutProblem: String?) {
            self.checkedAt = ISO8601DateFormatter().string(from: checkedAt)
            self.appPath = appPath
            screenRecording = p.screenRecording
            screenFramesSeen = p.screenFramesSeen
            captureIssue = p.captureIssue
            accessibility = p.accessibility
            microphone = p.microphone
            self.provider = provider
            self.modelKey = modelKey
            self.talkShortcutProblem = talkShortcutProblem
            var ids = InputReadiness.problems(p, for: .spoken).map(\.id)
            if modelKey == "missing" { ids.append("model-key") }
            if talkShortcutProblem != nil { ids.append("talk-shortcut") }
            problems = ids
        }
    }

    public static func statusURL(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent("Library/Application Support/Rashy/readiness.json")
    }

    /// Writes the status, readable by this user only. Never throws: a status
    /// that cannot be written only means doctor says "not recorded".
    public static func write(_ status: Status, to url: URL = statusURL()) {
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        guard let data = try? enc.encode(status) else { return }
        let dir = url.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        guard (try? data.write(to: url, options: .atomic)) != nil else { return }
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
}
