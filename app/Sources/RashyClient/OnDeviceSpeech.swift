import AVFoundation
import Foundation
import Speech

/// Push to talk's last speech path: Apple's speech recognizer, on this Mac
/// only. The brain tries the configured speech-to-text, then a speech model
/// downloaded on this computer. When neither can transcribe (no key, voice
/// kept local, model not ready, the service failed), its `audio` error carries
/// `speech_fallback`, and the app transcribes its own copy of the recording
/// here. `requiresOnDeviceRecognition` is always set, and a language macOS
/// cannot recognize on device is never sent to Apple's servers instead: the
/// original error stands.
public protocol OnDeviceRecognizer: AnyObject {
    /// macOS can recognize `locale` on this Mac without the network.
    func supportsOnDevice(_ locale: Locale) -> Bool
    /// Speech Recognition is allowed (asks macOS once when undecided).
    func authorize() async -> Bool
    /// 24 kHz mono PCM16 (what push to talk records) to text, on device.
    func transcribe(_ pcm: Data, locale: Locale) async throws -> String
}

/// One live on-device recognition: 24 kHz mono PCM16 is fed while the talk
/// keys are held and `finish()` returns the final text after release.
public protocol OnDeviceRecognition: AnyObject {
    func append(_ pcm: Data)
    func finish() async throws -> String
    func cancel()
}

/// A recognizer that can start before the keys are released (Apple's), so
/// partial text is shown while the user speaks and the final text arrives
/// right after release. Recognizers that can only transcribe a recording
/// keep using `transcribe(_:locale:)`.
public protocol StreamingOnDeviceRecognizer: OnDeviceRecognizer {
    /// Starts a live recognition without prompting (nil: no permission yet, or
    /// no on-device recognition for this language; `transcribe` handles it).
    func beginStreaming(locale: Locale, onPartial: @escaping (String) -> Void) -> OnDeviceRecognition?
}

public enum SpeechFallback {
    /// What push to talk does after the brain's own speech paths failed.
    public enum Choice: Equatable {
        case appleOnDevice
        /// Nothing on this Mac can transcribe it: show the brain's message,
        /// which names what to set up.
        case setUp
    }

    /// The paths in the order they are tried. The first two run in the brain.
    public enum Path: String, CaseIterable {
        case configured, downloadedLocal, appleOnDevice, setUp
    }

    public static let order: [Path] = [.configured, .downloadedLocal, .appleOnDevice, .setUp]

    /// The most audio kept for the fallback: the brain's own cap (120 s at
    /// 24 kHz PCM16).
    public static let maxBytes = 120 * 24_000 * 2
    public static let sampleRate: Double = 24_000
    /// One on-device recognition request handles about one minute of audio;
    /// longer push to talk is split at pauses and joined in order.
    public static let maxSegmentSeconds: Double = 50

    public static let didNotHearMessage =
        "Rashy didn’t hear a command. Hold the talk keys while speaking, or check Settings > Voice."
    public static let tooLongMessage = "Over 120 s. Say it in parts."

    /// Phrases the recognizer is biased toward: Rashy's name, common apps and
    /// the commands people say to it. Apple's docs: short phrases (one or two
    /// words), at most 100.
    public static let contextualStrings: [String] = [
        "Rashy", "hey Rashy", "click", "double click", "right click", "open", "scroll down", "scroll up",
        "scroll left", "scroll right", "press return", "press enter", "type", "select all", "copy", "paste",
        "insert", "search", "find", "navigate", "go back", "go forward", "new tab", "close tab", "next tab",
        "previous tab", "Safari", "Chrome", "Brave", "Brave Browser", "Firefox", "Arc", "Notes", "Mail",
        "Messages", "Calendar", "Reminders", "Music", "Apple Music", "YouTube", "YouTube Music", "Spotify",
        "Finder", "Terminal", "Settings", "System Settings", "Slack", "WhatsApp", "Telegram", "Gmail",
        "Google", "GitHub", "ChatGPT", "Claude", "Antigravity", "VS Code", "Photos",
        "Maps", "FaceTime", "Zoom", "Notion", "Tamil", "Tamil songs", "play", "pause", "next track",
        "previous track", "playlist", "volume up", "volume down", "mute", "screenshot",
    ]

    /// Drop a leading wake phrase ("Hey Rashy," / "Rashy,") so the planner's
    /// task line and stored title hold the request itself. Words after it are
    /// untouched; a sentence like "Rashy is ready" or "Rashy's window" stays.
    private static let greetingWake = try! NSRegularExpression(
        pattern: #"^(?:hey|hi|hello|ok|okay)[\s,.:;!\-–—]+rashy(?!['’])\b[\s,.:;!\-–—]*"#,
        options: [.caseInsensitive])
    private static let bareRashy = try! NSRegularExpression(
        pattern: #"^rashy(?!['’])\b"#, options: [.caseInsensitive])
    private static let commandVerbs: Set<String> = [
        "open", "click", "double", "right", "scroll", "press", "type", "select", "copy", "paste",
        "insert", "search", "find", "navigate", "go", "take", "play", "pause", "stop", "start",
        "launch", "close", "new", "switch", "turn", "set", "mute", "show", "read", "write", "say",
        "tell", "draw", "clear", "drag", "move", "wait", "inspect", "focus", "save", "delete",
        "remove", "add", "create", "send", "reply", "screenshot", "look", "volume", "next", "previous",
    ]

    public static func commandText(_ transcript: String) -> String {
        let t = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return "" }
        let ns = t as NSString
        let full = NSRange(location: 0, length: ns.length)
        if let m = greetingWake.firstMatch(in: t, range: full) {
            return ns.substring(from: m.range.length).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        guard let m = bareRashy.firstMatch(in: t, range: full) else { return t }
        let rest = ns.substring(from: m.range.length)
        guard let first = rest.first else { return "" }
        let separators = CharacterSet(charactersIn: " \t\n,.:;!-–—")
        let trimmedRest = String(rest.drop(while: { ch in
            ch.unicodeScalars.allSatisfy { separators.contains($0) }
        })).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedRest.isEmpty else { return "" }
        guard let scalar = first.unicodeScalars.first, separators.contains(scalar) else { return t }
        if ",.:;!-–—".contains(first) { return trimmedRest }
        let next = trimmedRest.split(whereSeparator: { $0.isWhitespace }).first.map(String.init)?
            .trimmingCharacters(in: CharacterSet(charactersIn: ",.:;!-–—")).lowercased() ?? ""
        return commandVerbs.contains(next) ? trimmedRest : t
    }

    public static func choose(brainAsked: Bool, recognizer: OnDeviceRecognizer?, locale: Locale,
                              hasAudio: Bool) async -> Choice {
        guard brainAsked, hasAudio, let r = recognizer, r.supportsOnDevice(locale) else { return .setUp }
        return await r.authorize() ? .appleOnDevice : .setUp
    }

    /// The language to recognize: the one set in Settings > Voice, else the
    /// Mac's own.
    public static func locale(voiceLanguage: String) -> Locale {
        voiceLanguage.isEmpty ? Locale.current : Locale(identifier: voiceLanguage)
    }

    /// The locale macOS can actually recognize on device for `requested`:
    /// exact first, then the same language (same script when known), preferring
    /// the requested region, then this Mac's region, then the language's
    /// default region. Never another language: a Mac without on-device Hindi
    /// must not silently listen for English instead.
    public static func onDeviceLocale(requested: Locale, candidates: [Locale], currentRegion: String?,
                                      defaultRegion: String? = nil) -> Locale? {
        let req = LanguageKey(requested)
        guard !req.language.isEmpty else { return nil }
        let fallbackRegion = defaultRegion ?? languageDefaultRegion(req.language)
        var scored: [(locale: Locale, score: Int, id: String)] = []
        for candidate in candidates {
            let c = LanguageKey(candidate)
            guard c.language == req.language else { continue }
            if let rs = req.script, let cs = c.script, rs.lowercased() != cs.lowercased() { continue }
            var score = 0
            if let rr = req.region, let cr = c.region, rr.caseInsensitiveCompare(cr) == .orderedSame { score += 1000 }
            if let rs = req.script, let cs = c.script, rs.caseInsensitiveCompare(cs) == .orderedSame { score += 200 }
            if let cr = currentRegion, let r = c.region, cr.caseInsensitiveCompare(r) == .orderedSame { score += 100 }
            if let dr = fallbackRegion, let r = c.region, dr.caseInsensitiveCompare(r) == .orderedSame { score += 50 }
            if c.identity == req.identity { score += 2000 }
            scored.append((candidate, score, candidate.identifier.lowercased()))
        }
        // Highest score wins; equal scores go to the lexicographically first
        // identifier so the choice is the same on every Mac.
        guard let best = scored.max(by: { a, b in
            a.score != b.score ? a.score < b.score : a.id > b.id
        }) else { return nil }
        return best.locale
    }

    /// Split a long recording into chunks one on-device request can handle,
    /// cutting at a quiet pause near the limit when there is one and at the
    /// limit otherwise. The chunks joined are the input, byte for byte.
    public static func segments(_ pcm: Data, maxSeconds: Double = SpeechFallback.maxSegmentSeconds,
                                sampleRate: Double = SpeechFallback.sampleRate) -> [Data] {
        guard !pcm.isEmpty else { return [] }
        let seconds = max(0.02, maxSeconds)
        let limit = max(2, Int(seconds * sampleRate) * 2) & ~1
        guard pcm.count > limit else { return [pcm] }
        let bytes = [UInt8](pcm)
        var out: [Data] = []
        var offset = 0
        while offset < bytes.count {
            if bytes.count - offset <= limit {
                out.append(Data(bytes[offset...]))
                break
            }
            let hard = offset + limit
            let cut = quietCut(bytes, from: offset, to: hard, sampleRate: sampleRate) ?? hard
            let end = max(offset + 2, cut & ~1)
            out.append(Data(bytes[offset..<end]))
            offset = end
        }
        return out
    }

    /// How long a finished recording may take to come back on device.
    public static func segmentTimeout(audioSeconds: Double) -> Double {
        min(30, max(5, audioSeconds * 0.75 + 3))
    }

    /// How long the final result may take after the talk keys are released.
    public static func finishTimeout(audioSeconds: Double) -> Double {
        min(15, max(5, audioSeconds * 0.5 + 3))
    }

    /// The message for an Apple on-device failure in Apple-only mode, where
    /// the brain never saw the audio and has no message of its own.
    public static func failureMessage(_ error: Error?) -> String {
        guard let e = error as? OnDeviceSpeechError else { return didNotHearMessage }
        switch e {
        case .timedOut:
            return "Apple’s speech recognition took too long. Try again, or pick a speech model in Settings > Voice."
        case .notOnDevice:
            return noOnDeviceMessage
        case .noAudio, .nothingHeard:
            return didNotHearMessage
        case .cancelled:
            return didNotHearMessage
        }
    }

    public static let noOnDeviceMessage =
        "On-device speech is not available for this language. Pick a speech model in Settings > Voice, or choose Cloud."
    public static let permissionMessage =
        "Speech Recognition permission is off. Turn it on for Rashy in System Settings > Privacy & Security."

    /// Why `choose` returned `.setUp` in Apple-only mode: the language or the
    /// Speech Recognition permission. Nil when the recognizer is missing.
    public static func setUpMessage(recognizer: OnDeviceRecognizer?, locale: Locale) -> String {
        guard let recognizer else { return didNotHearMessage }
        return recognizer.supportsOnDevice(locale) ? permissionMessage : noOnDeviceMessage
    }

    // MARK: locale & silence helpers

    private struct LanguageKey {
        let language: String
        let script: String?
        let region: String?
        let identity: String

        init(_ locale: Locale) {
            let lang = locale.language.languageCode?.identifier.lowercased() ?? ""
            let sc = locale.language.script?.identifier
            let reg = locale.region?.identifier
            language = lang
            script = sc
            region = reg
            identity = [lang, (sc ?? "").lowercased(), (reg ?? "").lowercased()].joined(separator: "-")
        }
    }

    private static func languageDefaultRegion(_ language: String) -> String? {
        let maximal = Locale(identifier: language).language.maximalIdentifier
        return maximal.split(separator: "-").reversed().first { part in
            let s = String(part)
            return (s.count == 2 && s.allSatisfy { $0.isUppercase })
                || (s.count == 3 && s.allSatisfy { $0.isNumber })
        }.map(String.init)
    }

    /// The byte index of the quietest 30 ms window in the last part of a
    /// chunk, when it is a real pause (not just the least loud speech), else
    /// nil so the caller cuts at the limit.
    private static func quietCut(_ bytes: [UInt8], from start: Int, to end: Int, sampleRate: Double) -> Int? {
        let window = max(2, Int(0.03 * sampleRate) * 2)
        guard end - start >= window * 4 else { return nil }
        let half = (end - start) / 2
        let lookback = min(half, Int(15 * sampleRate) * 2)
        let first = max(start, end - lookback - window)
        let hop = max(2, Int(0.01 * sampleRate) * 2)
        var bestOffset = -1
        var bestRMS = Double.infinity
        var total = 0.0
        var windows = 0
        var i = first
        while i + window <= end {
            let rms = windowRMS(bytes, at: i, count: window)
            if rms < bestRMS { bestRMS = rms; bestOffset = i }
            total += rms
            windows += 1
            i += hop
        }
        guard bestOffset >= start, windows > 0 else { return nil }
        let average = total / Double(windows)
        // A pause is near silence or at least much quieter than the speech around it.
        guard bestRMS <= 1_050 || (average > 0 && bestRMS <= average * 0.35) else { return nil }
        return bestOffset + window / 2
    }

    private static func windowRMS(_ bytes: [UInt8], at offset: Int, count: Int) -> Double {
        var sum = 0.0
        var i = offset
        let end = min(bytes.count, offset + count)
        while i + 1 < end {
            let raw = Int16(bitPattern: UInt16(bytes[i]) | UInt16(bytes[i + 1]) << 8)
            let f = Double(raw)
            sum += f * f
            i += 2
        }
        let n = max(1, (end - offset) / 2)
        return (sum / Double(n)).squareRoot()
    }
}

public enum OnDeviceSpeechError: Error, Equatable {
    case notOnDevice
    case noAudio
    case nothingHeard
    case timedOut
    case cancelled
}

/// The task a backend's recognizer runs, wrapped so tests can drive results,
/// errors and audio without the Speech framework or a microphone.
protocol OnDeviceSpeechTask: AnyObject {
    var onResult: ((String, Bool) -> Void)? { get set }
    var onError: ((Error) -> Void)? { get set }
    func start()
    func append(_ pcm: Data)
    func endAudio()
    func cancel()
}

protocol OnDeviceSpeechBackend: AnyObject {
    func supportsOnDevice(_ locale: Locale) -> Bool
    func onDeviceLocales(for language: String) -> [Locale]
    func currentRegion() -> String?
    func makeTask(locale: Locale, partials: Bool) -> OnDeviceSpeechTask?
}

typealias SpeechTimeoutScheduler = (TimeInterval, @escaping () -> Void) -> () -> Void

/// The real recognizer. Tests use a fake: nothing here touches the microphone,
/// and recognition only runs on audio push to talk already recorded.
public final class AppleOnDeviceSpeech: OnDeviceRecognizer, StreamingOnDeviceRecognizer {
    let backend: OnDeviceSpeechBackend
    let authorized: () -> Bool
    var scheduleTimeout: SpeechTimeoutScheduler
    let segmentSeconds: Double

    public convenience init() {
        self.init(backend: SpeechFrameworkBackend(),
                  authorized: { SFSpeechRecognizer.authorizationStatus() == .authorized })
    }

    init(backend: OnDeviceSpeechBackend, authorized: @escaping () -> Bool,
         scheduleTimeout: @escaping SpeechTimeoutScheduler = AppleOnDeviceSpeech.dispatchTimeout,
         segmentSeconds: Double = SpeechFallback.maxSegmentSeconds) {
        self.backend = backend
        self.authorized = authorized
        self.scheduleTimeout = scheduleTimeout
        self.segmentSeconds = segmentSeconds
    }

    static func dispatchTimeout(_ seconds: TimeInterval, _ fire: @escaping () -> Void) -> () -> Void {
        let item = DispatchWorkItem(block: fire)
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + seconds, execute: item)
        return { item.cancel() }
    }

    public func supportsOnDevice(_ locale: Locale) -> Bool {
        resolvedLocale(locale) != nil
    }

    func resolvedLocale(_ locale: Locale) -> Locale? {
        if backend.supportsOnDevice(locale) { return locale }
        let language = locale.language.languageCode?.identifier.lowercased() ?? ""
        guard !language.isEmpty else { return nil }
        return SpeechFallback.onDeviceLocale(requested: locale, candidates: backend.onDeviceLocales(for: language),
                                             currentRegion: backend.currentRegion())
    }

    public func authorize() async -> Bool {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .authorized: return true
        case .notDetermined:
            return await withCheckedContinuation { c in
                SFSpeechRecognizer.requestAuthorization { c.resume(returning: $0 == .authorized) }
            }
        default: return false
        }
    }

    /// Never a server request: on device, final result only. Contextual
    /// phrases bias the recognizer toward Rashy's name, apps and commands.
    public static func request() -> SFSpeechAudioBufferRecognitionRequest {
        request(partials: false)
    }

    static func request(partials: Bool) -> SFSpeechAudioBufferRecognitionRequest {
        let r = SFSpeechAudioBufferRecognitionRequest()
        r.requiresOnDeviceRecognition = true
        r.shouldReportPartialResults = partials
        r.taskHint = .dictation
        r.contextualStrings = SpeechFallback.contextualStrings
        return r
    }

    /// Push to talk's PCM16 as a buffer the recognizer takes.
    public static func buffer(_ pcm: Data) -> AVAudioPCMBuffer? {
        let frames = pcm.count / 2
        guard frames > 0,
              let format = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 24_000, channels: 1, interleaved: true),
              let b = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames)),
              let dst = b.int16ChannelData?[0] else { return nil }
        b.frameLength = AVAudioFrameCount(frames)
        pcm.withUnsafeBytes { raw in
            for i in 0..<frames { dst[i] = Int16(littleEndian: raw.loadUnaligned(fromByteOffset: i * 2, as: Int16.self)) }
        }
        return b
    }

    public func transcribe(_ pcm: Data, locale: Locale) async throws -> String {
        guard let resolved = resolvedLocale(locale) else { throw OnDeviceSpeechError.notOnDevice }
        guard !pcm.isEmpty else { throw OnDeviceSpeechError.noAudio }
        let chunks = SpeechFallback.segments(pcm, maxSeconds: segmentSeconds)
        var texts: [String] = []
        for chunk in chunks {
            do {
                let text = try await transcribeSegment(chunk, locale: resolved)
                let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !t.isEmpty { texts.append(t) }
            } catch OnDeviceSpeechError.nothingHeard {
                continue
            }
        }
        guard !texts.isEmpty else { throw OnDeviceSpeechError.nothingHeard }
        return texts.joined(separator: " ")
    }

    private func transcribeSegment(_ pcm: Data, locale: Locale) async throws -> String {
        guard let task = backend.makeTask(locale: locale, partials: false) else {
            throw OnDeviceSpeechError.notOnDevice
        }
        let seconds = Double(pcm.count) / (2 * SpeechFallback.sampleRate)
        let timeout = SpeechFallback.segmentTimeout(audioSeconds: seconds)
        return try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<String, Error>) in
            let run = OnDeviceRun(task: task, timeout: timeout, scheduleTimeout: scheduleTimeout) { result in
                continuation.resume(with: result)
            }
            task.onResult = { text, final in run.result(text, final: final) }
            task.onError = { error in run.error(error) }
            task.start()
            task.append(pcm)
            task.endAudio()
            run.armTimeout()
        }
    }

    public func beginStreaming(locale: Locale, onPartial: @escaping (String) -> Void) -> OnDeviceRecognition? {
        guard authorized() else { return nil }
        guard let resolved = resolvedLocale(locale) else { return nil }
        return AppleStreamingRecognition(backend: backend, locale: resolved, onPartial: onPartial,
                                         scheduleTimeout: scheduleTimeout, segmentSeconds: segmentSeconds)
    }
}

/// One recognition task's result, partials and timeout, reduced to one
/// transcript. First terminal outcome wins; a timeout or error after a
/// non-empty partial returns that partial rather than losing the speech.
final class OnDeviceRun: @unchecked Sendable {
    private let lock = NSLock()
    /// Strong while the recognition runs: the Speech framework's task and its
    /// callbacks must stay alive across the continuation. Released with the
    /// callbacks once a terminal outcome wins, so nothing leaks or fires late.
    private var task: OnDeviceSpeechTask?
    private let timeout: TimeInterval
    private let scheduleTimeout: SpeechTimeoutScheduler
    private var completion: ((Result<String, Error>) -> Void)?
    private var latest = ""
    private var done = false
    private var timerCancel: (() -> Void)?

    init(task: OnDeviceSpeechTask, timeout: TimeInterval, scheduleTimeout: @escaping SpeechTimeoutScheduler,
         completion: @escaping (Result<String, Error>) -> Void) {
        self.task = task
        self.timeout = timeout
        self.scheduleTimeout = scheduleTimeout
        self.completion = completion
    }

    func armTimeout() {
        lock.lock()
        let finished = done
        lock.unlock()
        if finished { return }
        let cancel = scheduleTimeout(timeout) { [weak self] in self?.timedOut() }
        lock.lock()
        if done {
            lock.unlock()
            cancel()
            return
        }
        timerCancel = cancel
        lock.unlock()
    }

    func result(_ text: String, final: Bool) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        var outcome: Result<String, Error>?
        if final {
            lock.lock()
            if !done {
                if !t.isEmpty { latest = t }
                done = true
                outcome = latest.isEmpty ? .failure(OnDeviceSpeechError.nothingHeard) : .success(latest)
            }
            lock.unlock()
        } else {
            lock.lock()
            if !done, !t.isEmpty { latest = t }
            lock.unlock()
            return
        }
        guard let outcome else { return }
        finish(outcome, cancelTask: false)
    }

    func error(_ error: Error) {
        lock.lock()
        guard !done else {
            lock.unlock()
            return
        }
        done = true
        let outcome: Result<String, Error> = latest.isEmpty ? .failure(error) : .success(latest)
        lock.unlock()
        finish(outcome, cancelTask: false)
    }

    private func timedOut() {
        lock.lock()
        guard !done else {
            lock.unlock()
            return
        }
        done = true
        let outcome: Result<String, Error> = latest.isEmpty
            ? .failure(OnDeviceSpeechError.timedOut) : .success(latest)
        lock.unlock()
        finish(outcome, cancelTask: true)
    }

    private func finish(_ outcome: Result<String, Error>, cancelTask: Bool) {
        lock.lock()
        let task = self.task
        self.task = nil
        let cancel = timerCancel
        timerCancel = nil
        let completion = self.completion
        self.completion = nil
        lock.unlock()
        cancel?()
        task?.onResult = nil
        task?.onError = nil
        if cancelTask { task?.cancel() }
        completion?(outcome)
    }
}

/// Live on-device recognition for one push to talk. Audio is buffered only by
/// the recognizer's request; long recordings roll over to a new request at a
/// pause so one request never passes Apple's per-request length limit. All
/// state lives on `queue`; callbacks re-enter it asynchronously.
final class AppleStreamingRecognition: OnDeviceRecognition, @unchecked Sendable {
    private let queue = DispatchQueue(label: "ai.rashy.speech.stream")
    private let backend: OnDeviceSpeechBackend
    private let locale: Locale
    private let onPartial: (String) -> Void
    private let scheduleTimeout: SpeechTimeoutScheduler
    private let segmentBytes: Int
    private let segmentSeconds: Double

    private final class Segment {
        let task: OnDeviceSpeechTask
        let ordinal: Int
        let seconds: Double
        var bytes = 0
        var latest = ""
        var ended = false
        var done = false
        var outcome: Result<String, Error>?
        var timerCancel: (() -> Void)?

        init(task: OnDeviceSpeechTask, ordinal: Int, seconds: Double) {
            self.task = task
            self.ordinal = ordinal
            self.seconds = seconds
        }
    }

    private var segments: [Segment] = []
    private var byOrdinal: [Int: Segment] = [:]
    private var current: Segment?
    private var nextOrdinal = 0
    private var startError: Error?
    private var finishing = false
    private var cancelled = false
    private var completion: ((Result<String, Error>) -> Void)?
    private var lastPartial = ""

    init(backend: OnDeviceSpeechBackend, locale: Locale, onPartial: @escaping (String) -> Void,
         scheduleTimeout: @escaping SpeechTimeoutScheduler, segmentSeconds: Double) {
        self.backend = backend
        self.locale = locale
        self.onPartial = onPartial
        self.scheduleTimeout = scheduleTimeout
        self.segmentSeconds = max(0.02, segmentSeconds)
        self.segmentBytes = max(2, Int(self.segmentSeconds * SpeechFallback.sampleRate) * 2) & ~1
    }

    func append(_ pcm: Data) {
        guard !pcm.isEmpty else { return }
        queue.sync { self.appendLocked(pcm) }
    }

    func finish() async throws -> String {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<String, Error>) in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume(throwing: OnDeviceSpeechError.cancelled)
                    return
                }
                if self.cancelled {
                    continuation.resume(throwing: OnDeviceSpeechError.cancelled)
                    return
                }
                if self.finishing {
                    continuation.resume(throwing: OnDeviceSpeechError.cancelled)
                    return
                }
                self.finishing = true
                self.completion = { result in continuation.resume(with: result) }
                if let seg = self.current { self.endSegmentLocked(seg) }
                self.current = nil
                if self.segments.isEmpty {
                    let error = self.startError ?? OnDeviceSpeechError.noAudio
                    self.completion = nil
                    continuation.resume(throwing: error)
                    return
                }
                self.completeIfReadyLocked()
            }
        }
    }

    func cancel() {
        queue.async { [weak self] in
            guard let self, !self.cancelled else { return }
            self.cancelled = true
            self.finishing = true
            for seg in self.segments where !seg.done {
                seg.timerCancel?()
                seg.timerCancel = nil
                seg.task.cancel()
                seg.done = true
            }
            self.current = nil
            let done = self.completion
            self.completion = nil
            done?(.failure(OnDeviceSpeechError.cancelled))
        }
    }

    // MARK: on queue

    private func appendLocked(_ pcm: Data) {
        guard !finishing, !cancelled, startError == nil else { return }
        var rest = pcm
        while !rest.isEmpty {
            if current == nil, !startSegmentLocked() { return }
            guard let seg = current else { return }
            let room = segmentBytes - seg.bytes
            var take = min(room, rest.count)
            if take % 2 == 1 { take -= 1 }
            if take <= 0 {
                endSegmentLocked(seg)
                continue
            }
            let slice = Data(rest.prefix(take))
            seg.task.append(slice)
            seg.bytes += take
            rest = rest.dropFirst(take)
            if seg.bytes >= segmentBytes { endSegmentLocked(seg) }
        }
    }

    private func startSegmentLocked() -> Bool {
        guard let task = backend.makeTask(locale: locale, partials: true) else {
            startError = OnDeviceSpeechError.notOnDevice
            return false
        }
        let ordinal = nextOrdinal
        nextOrdinal += 1
        let seconds = Double(segmentBytes) / (2 * SpeechFallback.sampleRate)
        let seg = Segment(task: task, ordinal: ordinal, seconds: seconds)
        task.onResult = { [weak self] text, final in
            guard let self else { return }
            self.queue.async { self.handleResult(ordinal, text, final) }
        }
        task.onError = { [weak self] error in
            guard let self else { return }
            self.queue.async { self.handleError(ordinal, error) }
        }
        segments.append(seg)
        byOrdinal[ordinal] = seg
        current = seg
        task.start()
        return true
    }

    private func endSegmentLocked(_ seg: Segment) {
        if current === seg { current = nil }
        guard !seg.ended, !seg.done else { return }
        seg.ended = true
        seg.task.endAudio()
        let ordinal = seg.ordinal
        let audioSeconds = Double(seg.bytes) / (2 * SpeechFallback.sampleRate)
        let cancel = scheduleTimeout(SpeechFallback.finishTimeout(audioSeconds: audioSeconds)) { [weak self] in
            guard let self else { return }
            self.queue.async { self.timedOut(ordinal) }
        }
        if seg.done {
            cancel()
        } else {
            seg.timerCancel = cancel
        }
    }

    private func handleResult(_ ordinal: Int, _ text: String, _ final: Bool) {
        guard let seg = byOrdinal[ordinal], !seg.done, !cancelled else { return }
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if !t.isEmpty { seg.latest = t }
        if final {
            finishSegmentLocked(seg, outcome: seg.latest.isEmpty
                ? .failure(OnDeviceSpeechError.nothingHeard) : .success(seg.latest))
        } else {
            emitPartialLocked()
        }
    }

    private func handleError(_ ordinal: Int, _ error: Error) {
        guard let seg = byOrdinal[ordinal], !seg.done, !cancelled else { return }
        finishSegmentLocked(seg, outcome: seg.latest.isEmpty ? .failure(error) : .success(seg.latest))
    }

    private func timedOut(_ ordinal: Int) {
        guard let seg = byOrdinal[ordinal], !seg.done, !cancelled else { return }
        seg.task.cancel()
        finishSegmentLocked(seg, outcome: seg.latest.isEmpty
            ? .failure(OnDeviceSpeechError.timedOut) : .success(seg.latest))
    }

    private func finishSegmentLocked(_ seg: Segment, outcome: Result<String, Error>) {
        seg.done = true
        seg.timerCancel?()
        seg.timerCancel = nil
        seg.outcome = outcome
        emitPartialLocked()
        completeIfReadyLocked()
    }

    private func emitPartialLocked() {
        guard !cancelled else { return }
        let parts = segments.compactMap { $0.latest.isEmpty ? nil : $0.latest }
        let joined = parts.joined(separator: " ")
        guard !joined.isEmpty, joined != lastPartial else { return }
        lastPartial = joined
        onPartial(joined)
    }

    private func completeIfReadyLocked() {
        guard let done = completion, finishing, !cancelled, segments.allSatisfy({ $0.done }) else { return }
        completion = nil
        if let startError {
            done(.failure(startError))
            return
        }
        var texts: [String] = []
        var firstError: Error?
        for seg in segments {
            switch seg.outcome ?? .failure(OnDeviceSpeechError.timedOut) {
            case .success(let t):
                if !t.isEmpty { texts.append(t) }
            case .failure(let e):
                if let onDevice = e as? OnDeviceSpeechError, onDevice == .nothingHeard { continue }
                if firstError == nil { firstError = e }
            }
        }
        if let firstError {
            done(.failure(firstError))
        } else if texts.isEmpty {
            done(.failure(OnDeviceSpeechError.nothingHeard))
        } else {
            done(.success(texts.joined(separator: " ")))
        }
    }
}

// MARK: - Speech framework backend

final class SpeechFrameworkBackend: OnDeviceSpeechBackend {
    final class Task: OnDeviceSpeechTask {
        private let callbackLock = NSLock()
        private var resultHandler: ((String, Bool) -> Void)?
        private var errorHandler: ((Error) -> Void)?
        var onResult: ((String, Bool) -> Void)? {
            get { callbackLock.withLock { resultHandler } }
            set { callbackLock.withLock { resultHandler = newValue } }
        }
        var onError: ((Error) -> Void)? {
            get { callbackLock.withLock { errorHandler } }
            set { callbackLock.withLock { errorHandler = newValue } }
        }
        private let recognizer: SFSpeechRecognizer
        private let request: SFSpeechAudioBufferRecognitionRequest
        private let queue = DispatchQueue(label: "ai.rashy.speech.task")
        private var recognition: SFSpeechRecognitionTask?
        private var ended = false
        private var cancelled = false

        init(recognizer: SFSpeechRecognizer, request: SFSpeechAudioBufferRecognitionRequest) {
            self.recognizer = recognizer
            self.request = request
        }

        func start() {
            let q = OperationQueue()
            q.name = "ai.rashy.speech.recognizer"
            q.maxConcurrentOperationCount = 1
            recognizer.queue = q
            let rec = recognizer.recognitionTask(with: request) { [weak self] result, error in
                guard let self else { return }
                let text = result?.bestTranscription.formattedString
                let isFinal = error == nil && result?.isFinal == true
                self.queue.async {
                    guard !self.cancelled else { return }
                    if let text { self.onResult?(text, isFinal) }
                    if let error { self.onError?(error) }
                }
            }
            queue.async { self.recognition = rec }
        }

        func append(_ pcm: Data) {
            guard let buffer = AppleOnDeviceSpeech.buffer(pcm) else { return }
            queue.async { [weak self] in
                guard let self, !self.ended, !self.cancelled else { return }
                self.request.append(buffer)
            }
        }

        func endAudio() {
            queue.async { [weak self] in
                guard let self, !self.ended, !self.cancelled else { return }
                self.ended = true
                self.request.endAudio()
            }
        }

        func cancel() {
            queue.async { [weak self] in
                guard let self, !self.cancelled else { return }
                self.cancelled = true
                self.recognition?.cancel()
            }
        }
    }

    private static let lock = NSLock()
    private static var localeCache: [String: [Locale]] = [:]

    func supportsOnDevice(_ locale: Locale) -> Bool {
        SFSpeechRecognizer(locale: locale)?.supportsOnDeviceRecognition ?? false
    }

    func onDeviceLocales(for language: String) -> [Locale] {
        Self.lock.lock()
        defer { Self.lock.unlock() }
        if let cached = Self.localeCache[language] { return cached }
        let lang = language.lowercased()
        let matching = SFSpeechRecognizer.supportedLocales()
            .filter { ($0.language.languageCode?.identifier ?? "").lowercased() == lang }
            .sorted { $0.identifier < $1.identifier }
        let on = matching.filter { SFSpeechRecognizer(locale: $0)?.supportsOnDeviceRecognition == true }
        Self.localeCache[language] = on
        return on
    }

    func currentRegion() -> String? { Locale.current.region?.identifier }

    func makeTask(locale: Locale, partials: Bool) -> OnDeviceSpeechTask? {
        guard let recognizer = SFSpeechRecognizer(locale: locale), recognizer.supportsOnDeviceRecognition else {
            return nil
        }
        return Task(recognizer: recognizer, request: AppleOnDeviceSpeech.request(partials: partials))
    }
}

/// Resumes a continuation once, whichever callback comes first.
final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false
    func take() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if done { return false }
        done = true
        return true
    }
}
