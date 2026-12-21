import AVFoundation
import CoreGraphics
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

// MARK: - Fakes (no microphone, no Speech framework, no network)

final class SeamBatchRecognizer: OnDeviceRecognizer {
    var onDevice: Bool
    var allowed: Bool
    var result: Result<String, Error>
    var heard: [Data] = []

    init(onDevice: Bool = true, allowed: Bool = true, result: Result<String, Error> = .success("open safari")) {
        self.onDevice = onDevice
        self.allowed = allowed
        self.result = result
    }

    func supportsOnDevice(_ locale: Locale) -> Bool { onDevice }
    func authorize() async -> Bool { allowed }
    func transcribe(_ pcm: Data, locale: Locale) async throws -> String {
        heard.append(pcm)
        return try result.get()
    }
}

final class SeamStream: OnDeviceRecognition {
    let locale: Locale
    let onPartial: (String) -> Void
    let finishImpl: () async throws -> String
    var appended: [Data] = []
    var cancelled = false
    var finishes = 0

    init(locale: Locale, onPartial: @escaping (String) -> Void, finishImpl: @escaping () async throws -> String) {
        self.locale = locale
        self.onPartial = onPartial
        self.finishImpl = finishImpl
    }

    func append(_ pcm: Data) { appended.append(pcm) }
    func finish() async throws -> String {
        finishes += 1
        return try await finishImpl()
    }
    func cancel() { cancelled = true }
    func partial(_ text: String) { onPartial(text) }
}

final class SeamStreamingRecognizer: StreamingOnDeviceRecognizer {
    var onDevice = true
    var allowed = true
    var batchResult: Result<String, Error> = .success("from batch")
    var batchHeard: [Data] = []
    var streamResults: [Result<String, Error>] = []
    var streamFactory: ((Locale, @escaping (String) -> Void) -> SeamStream)?
    var streams: [SeamStream] = []
    var beginCalls = 0
    var beginsStreaming = true

    func supportsOnDevice(_ locale: Locale) -> Bool { onDevice }
    func authorize() async -> Bool { allowed }
    func transcribe(_ pcm: Data, locale: Locale) async throws -> String {
        batchHeard.append(pcm)
        return try batchResult.get()
    }

    func beginStreaming(locale: Locale, onPartial: @escaping (String) -> Void) -> OnDeviceRecognition? {
        beginCalls += 1
        guard beginsStreaming else { return nil }
        let stream: SeamStream
        if let streamFactory {
            stream = streamFactory(locale, onPartial)
        } else {
            let index = streams.count
            stream = SeamStream(locale: locale, onPartial: onPartial) { [weak self] in
                guard let self else { throw OnDeviceSpeechError.cancelled }
                guard index < self.streamResults.count else { return "" }
                return try self.streamResults[index].get()
            }
        }
        streams.append(stream)
        return stream
    }
}

final class SeamDeferred: @unchecked Sendable {
    private let lock = NSLock()
    private var waiter: CheckedContinuation<String, Error>?
    private var value: Result<String, Error>?

    func finish() async throws -> String {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<String, Error>) in
            lock.lock()
            if let value {
                self.value = nil
                lock.unlock()
                c.resume(with: value)
            } else {
                waiter = c
                lock.unlock()
            }
        }
    }

    func resolve(_ result: Result<String, Error>) {
        lock.lock()
        if let waiter {
            self.waiter = nil
            lock.unlock()
            waiter.resume(with: result)
        } else {
            value = result
            lock.unlock()
        }
    }
}

final class SeamStreamingTask: OnDeviceSpeechTask {
    var onResult: ((String, Bool) -> Void)?
    var onError: ((Error) -> Void)?
    var locale: Locale?
    var partials = false
    var started = 0
    var appends: [Data] = []
    var endedAudio = 0
    var cancelled = 0
    var onEndAudio: (() -> Void)?

    func start() { started += 1 }
    func append(_ pcm: Data) { appends.append(pcm) }
    func endAudio() {
        endedAudio += 1
        onEndAudio?()
    }
    func cancel() { cancelled += 1 }
    func partial(_ text: String) { onResult?(text, false) }
    func final(_ text: String) { onResult?(text, true) }
    func fail(_ error: Error) { onError?(error) }
}

final class SeamFakeBackend: OnDeviceSpeechBackend {
    let onDevice: Set<String>
    let candidates: [Locale]
    let region: String?
    var taskFactory: ((Locale, Bool) -> SeamStreamingTask?)?
    var tasks: [SeamStreamingTask] = []

    init(onDevice: [String] = ["en_US", "en_IN"], candidates: [Locale] = [], region: String? = "IN") {
        self.onDevice = Set(onDevice.map { $0.replacingOccurrences(of: "_", with: "-").lowercased() })
        self.candidates = candidates
        self.region = region
    }

    static func normalized(_ s: String) -> String {
        s.replacingOccurrences(of: "_", with: "-").lowercased()
    }

    func supportsOnDevice(_ locale: Locale) -> Bool {
        onDevice.contains(Self.normalized(locale.identifier))
    }

    func onDeviceLocales(for language: String) -> [Locale] {
        candidates.filter { ($0.language.languageCode?.identifier ?? "").lowercased() == language.lowercased() }
    }

    func currentRegion() -> String? { region }

    func makeTask(locale: Locale, partials: Bool) -> OnDeviceSpeechTask? {
        let task: SeamStreamingTask
        if let taskFactory {
            guard let made = taskFactory(locale, partials) else { return nil }
            task = made
        } else {
            task = SeamStreamingTask()
        }
        task.locale = locale
        task.partials = partials
        tasks.append(task)
        return task
    }
}

final class SeamTimeouts: @unchecked Sendable {
    final class Entry {
        let seconds: TimeInterval
        let fire: () -> Void
        var cancelled = false
        init(seconds: TimeInterval, fire: @escaping () -> Void) {
            self.seconds = seconds
            self.fire = fire
        }
    }

    private let lock = NSLock()
    private var entries: [Entry] = []

    func schedule(_ seconds: TimeInterval, _ fire: @escaping () -> Void) -> () -> Void {
        let entry = Entry(seconds: seconds, fire: fire)
        lock.withLock { entries.append(entry) }
        return { [weak self] in self?.lock.withLock { entry.cancelled = true } }
    }

    var pending: [Entry] { lock.withLock { entries.filter { !$0.cancelled } } }
    var all: [Entry] { lock.withLock { entries } }

    func fireNext() {
        let next = lock.withLock { entries.first { !$0.cancelled } }
        next?.fire()
    }
}

// MARK: - Helpers

/// Polls on the main actor in 5 ms steps. The cap is generous because a slow
/// CI runner can queue many @MainActor tests at once; callers assert the final
/// state, so a genuine stall still fails there.
func seamWait(timeout: TimeInterval = 15, _ done: () -> Bool) async throws {
    let end = Date().addingTimeInterval(timeout)
    while !done() && Date() < end {
        try await Task.sleep(nanoseconds: 5_000_000)
    }
}

func seamSettle() async throws {
    for _ in 0..<12 { try await Task.sleep(nanoseconds: 5_000_000) }
}

func seamTag(_ locale: Locale?) -> String {
    (locale?.identifier ?? "").replacingOccurrences(of: "_", with: "-").lowercased()
}

@MainActor
func seamSession(_ recognizer: OnDeviceRecognizer?, appleOnly: Bool = true,
                 ownerToken: String? = nil) -> (ClientSession, () -> [Envelope], () -> [ErrorEvent]) {
    var cfg = SessionConfig()
    cfg.mode = .dryRun
    cfg.inputTap = false
    cfg.captureEnabled = false
    cfg.onDeviceSpeech = recognizer
    cfg.transcribeBeforeSendingAudio = appleOnly
    cfg.speechLocale = Locale(identifier: "en_IN")
    cfg.ownerToken = ownerToken
    let session = ClientSession(config: cfg, overlay: OverlayController())
    var sent: [Envelope] = []
    var errors: [ErrorEvent] = []
    session.connection.sentTap = { sent.append($0) }
    session.events.error = { errors.append($0) }
    return (session, { sent }, { errors })
}

func seamError(_ message: String = "No key for OpenAI speech. See Settings.", fallback: Bool? = true) -> Envelope {
    var data: JSONValue = ["code": .string("audio"), "message": .string(message)]
    if let fallback { data = ["code": .string("audio"), "message": .string(message), "speech_fallback": .bool(fallback)] }
    return Envelope(type: EventType.error, ts: 0, data: data)
}

// MARK: - Speech fallback & locale

@MainActor @Suite struct SpeechSeamLocaleAndLimitTests {
    @Test func onDeviceLocaleFallsBackWithinTheSameLanguageOnly() {
        let enIN = Locale(identifier: "en-IN")
        let enUS = Locale(identifier: "en-US")
        let enGB = Locale(identifier: "en-GB")
        let enAU = Locale(identifier: "en-AU")
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: enIN, candidates: [enUS, enIN], currentRegion: "US"))
            == "en-in")
        // en-GB is not on device on this Mac: same language picks this Mac's region.
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: enGB, candidates: [enUS, enIN], currentRegion: "IN"))
            == "en-in")
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: enGB, candidates: [enUS, enIN], currentRegion: "US"))
            == "en-us")
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: Locale(identifier: "en"), candidates: [enUS, enIN],
                                                      currentRegion: "IN")) == "en-in")
        let frCA = Locale(identifier: "fr-CA")
        let frFR = Locale(identifier: "fr-FR")
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: Locale(identifier: "fr"), candidates: [frCA, frFR],
                                                      currentRegion: "IN")) == "fr-fr")
        // Never silently another language.
        #expect(SpeechFallback.onDeviceLocale(requested: Locale(identifier: "hi-IN"), candidates: [enIN, enUS],
                                             currentRegion: "IN") == nil)
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: enGB, candidates: [enAU], currentRegion: nil,
                                                      defaultRegion: "XX")) == "en-au")
        // Script must match when both carry one.
        let zhHant = Locale(identifier: "zh-Hant-TW")
        let zhHans = Locale(identifier: "zh-Hans-CN")
        #expect(SpeechFallback.onDeviceLocale(requested: zhHant, candidates: [zhHans], currentRegion: "TW") == nil)
        #expect(seamTag(SpeechFallback.onDeviceLocale(requested: zhHant, candidates: [zhHans, zhHant],
                                                      currentRegion: "TW")) == "zh-hant-tw")
    }

    @Test func appleRecognizerResolvesASupportedLocaleForTheTask() async throws {
        let backend = SeamFakeBackend(onDevice: ["en_US"], candidates: [Locale(identifier: "en-US")], region: "US")
        let timeouts = SeamTimeouts()
        let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: timeouts.schedule)
        #expect(speech.supportsOnDevice(Locale(identifier: "en_GB")))
        #expect(!speech.supportsOnDevice(Locale(identifier: "hi_IN")))
        backend.taskFactory = { _, _ in
            let t = SeamStreamingTask()
            t.onEndAudio = { t.final("open safari") }
            return t
        }
        let pcm = PCMChunker.littleEndian([1, 2, 3])
        let text = try await speech.transcribe(pcm, locale: Locale(identifier: "en_GB"))
        #expect(text == "open safari")
        let task = try #require(backend.tasks.first)
        #expect(seamTag(task.locale) == "en-us")
        #expect(!task.partials)
        #expect(task.appends == [pcm])
        #expect(timeouts.pending.isEmpty)
    }

    @Test func requestsBiasTowardRashyAppsAndCommands() {
        let request = AppleOnDeviceSpeech.request()
        #expect(request.requiresOnDeviceRecognition)
        #expect(!request.shouldReportPartialResults)
        #expect(request.taskHint == .dictation)
        #expect(request.contextualStrings.contains("Rashy"))
        #expect(request.contextualStrings.contains("Brave Browser"))
        #expect(request.contextualStrings.contains("Tamil songs"))
        #expect(request.contextualStrings.count <= 100)
        #expect(request.contextualStrings.allSatisfy { $0.split(separator: " ").count <= 2 })
        let partial = AppleOnDeviceSpeech.request(partials: true)
        #expect(partial.requiresOnDeviceRecognition)
        #expect(partial.shouldReportPartialResults)
        #expect(partial.contextualStrings == request.contextualStrings)
    }

    @Test func segmentsAreBoundedAndJoinBackExactly() throws {
        #expect(SpeechFallback.segments(Data()) == [])
        let short = PCMChunker.littleEndian([Int16](repeating: 80, count: 100))
        #expect(SpeechFallback.segments(short) == [short])

        // 0.6 s at 24 kHz with a 37.5 ms pause after 0.4375 s, cut at 0.5 s.
        var samples = [Int16](repeating: 0, count: 14_400)
        for i in 0..<10_500 { samples[i] = i % 2 == 0 ? 9000 : -9000 }
        for i in 10_500..<11_400 { samples[i] = 0 }
        for i in 11_400..<14_400 { samples[i] = i % 2 == 0 ? 9000 : -9000 }
        let pcm = PCMChunker.littleEndian(samples)
        let chunks = SpeechFallback.segments(pcm, maxSeconds: 0.5)
        #expect(chunks.count == 2)
        #expect(chunks.allSatisfy { $0.count <= 24_000 && $0.count % 2 == 0 })
        #expect(chunks.reduce(Data(), +) == pcm)
        let cutFrame = chunks[0].count / 2
        #expect(cutFrame >= 10_500 && cutFrame <= 11_400)  // cut inside the pause

        // Continuous speech still splits at the limit without losing a byte.
        let loud = PCMChunker.littleEndian([Int16](repeating: 8000, count: 36_000))
        let hard = SpeechFallback.segments(loud, maxSeconds: 0.5)
        #expect(hard.count == 3)
        #expect(hard.map(\.count) == [24_000, 24_000, 24_000])
        #expect(hard.reduce(Data(), +) == loud)
    }

    @Test func aStalledRecognitionTimesOutAndCancelsTheTask() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: timeouts.schedule)
        backend.taskFactory = { _, _ in SeamStreamingTask() }  // never answers
        let pcm = PCMChunker.littleEndian([Int16](repeating: 1, count: 24_000))  // 0.5 s
        let run = Task { try await speech.transcribe(pcm, locale: Locale(identifier: "en_IN")) }
        try await seamWait { timeouts.pending.count == 1 && backend.tasks.count == 1 }
        let entry = try #require(timeouts.pending.first)
        #expect(entry.seconds == SpeechFallback.segmentTimeout(audioSeconds: 0.5))
        timeouts.fireNext()
        do {
            _ = try await run.value
            Issue.record("expected the recognition to time out")
        } catch {
            #expect(error as? OnDeviceSpeechError == .timedOut)
        }
        #expect(backend.tasks[0].cancelled >= 1)
    }

    @Test func aTimeoutOrErrorWithAPartialKeepsWhatWasHeard() async throws {
        for mode in ["timeout", "error"] {
            let backend = SeamFakeBackend()
            let timeouts = SeamTimeouts()
            let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: timeouts.schedule)
            backend.taskFactory = { _, _ in
                let t = SeamStreamingTask()
                t.onEndAudio = {
                    t.partial("open you")
                    if mode == "error" { t.fail(OnDeviceSpeechError.noAudio) }
                }
                return t
            }
            let pcm = PCMChunker.littleEndian([1, 2])
            if mode == "timeout" {
                let run = Task { try await speech.transcribe(pcm, locale: Locale(identifier: "en_IN")) }
                try await seamWait { timeouts.pending.count == 1 }
                timeouts.fireNext()
                let text = try await run.value
                #expect(text == "open you")
            } else {
                let text = try await speech.transcribe(pcm, locale: Locale(identifier: "en_IN"))
                #expect(text == "open you")
            }
        }
    }

    @Test func silentFinalAndPlainErrorsNeverBecomeEmptyText() async throws {
        let backend = SeamFakeBackend()
        let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: SeamTimeouts().schedule)
        backend.taskFactory = { _, _ in
            let t = SeamStreamingTask()
            t.onEndAudio = { t.final("   ") }
            return t
        }
        do {
            _ = try await speech.transcribe(PCMChunker.littleEndian([1, 2]), locale: Locale(identifier: "en_IN"))
            Issue.record("expected nothingHeard")
        } catch {
            #expect(error as? OnDeviceSpeechError == .nothingHeard)
        }
        let boom = NSError(domain: "test", code: 7)
        backend.taskFactory = { _, _ in
            let t = SeamStreamingTask()
            t.onEndAudio = { t.fail(boom) }
            return t
        }
        do {
            _ = try await speech.transcribe(PCMChunker.littleEndian([1, 2]), locale: Locale(identifier: "en_IN"))
            Issue.record("expected the recognition error")
        } catch {
            #expect((error as NSError).code == 7)
        }
    }

    @Test func longRecordingsAreSplitIntoRequestsAndJoinedInOrder() async throws {
        let backend = SeamFakeBackend()
        let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: SeamTimeouts().schedule,
                                         segmentSeconds: 0.1)
        let lock = NSLock()
        var replies = ["first part", "second part", "third part"]
        backend.taskFactory = { _, _ in
            let t = SeamStreamingTask()
            t.onEndAudio = {
                let text = lock.withLock { replies.removeFirst() }
                t.final(text)
            }
            return t
        }
        let pcm = PCMChunker.littleEndian([Int16](repeating: 100, count: 6_000))  // 0.25 s
        let text = try await speech.transcribe(pcm, locale: Locale(identifier: "en_IN"))
        #expect(text == "first part second part third part")
        #expect(backend.tasks.count == 3)
        #expect(backend.tasks.map { $0.appends.reduce(0) { $0 + $1.count } } == [4_800, 4_800, 2_400])
    }

    @Test func aSilentSegmentDoesNotDropSpeechFromTheOtherSegments() async throws {
        let backend = SeamFakeBackend()
        let speech = AppleOnDeviceSpeech(backend: backend, authorized: { true }, scheduleTimeout: SeamTimeouts().schedule,
                                         segmentSeconds: 0.1)
        let lock = NSLock()
        var replies = ["", "second part", "third part"]
        backend.taskFactory = { _, _ in
            let t = SeamStreamingTask()
            t.onEndAudio = {
                let text = lock.withLock { replies.removeFirst() }
                t.final(text)
            }
            return t
        }
        let pcm = PCMChunker.littleEndian([Int16](repeating: 100, count: 6_000))
        let text = try await speech.transcribe(pcm, locale: Locale(identifier: "en_IN"))
        #expect(text == "second part third part")
        #expect(backend.tasks.count == 3)
    }

    @Test func wakePhrasesAreDroppedFromTheStartOfASpokenCommand() {
        #expect(SpeechFallback.commandText("Hey Rashy, open YouTube and play Tamil songs")
            == "open YouTube and play Tamil songs")
        #expect(SpeechFallback.commandText("  hey, rashy open notes") == "open notes")
        #expect(SpeechFallback.commandText("Rashy, open Safari") == "open Safari")
        #expect(SpeechFallback.commandText("Rashy open Safari") == "open Safari")
        #expect(SpeechFallback.commandText("Rashy open.") == "open.")
        #expect(SpeechFallback.commandText("Rashy is ready") == "Rashy is ready")
        #expect(SpeechFallback.commandText("Rashy's window is open") == "Rashy's window is open")
        #expect(SpeechFallback.commandText("Hey Rashy's window is open") == "Hey Rashy's window is open")
        #expect(SpeechFallback.commandText("open the Rashy app") == "open the Rashy app")
        #expect(SpeechFallback.commandText("Hey Rashy") == "")
        #expect(SpeechFallback.commandText("   ") == "")
    }

    @Test func failureMessagesNameTheActualProblem() {
        #expect(SpeechFallback.failureMessage(OnDeviceSpeechError.timedOut).contains("took too long"))
        #expect(SpeechFallback.failureMessage(OnDeviceSpeechError.notOnDevice)
            == SpeechFallback.noOnDeviceMessage)
        #expect(SpeechFallback.failureMessage(OnDeviceSpeechError.nothingHeard) == SpeechFallback.didNotHearMessage)
        #expect(SpeechFallback.setUpMessage(recognizer: SeamBatchRecognizer(onDevice: false, allowed: true),
                                            locale: Locale(identifier: "hi_IN")) == SpeechFallback.noOnDeviceMessage)
        #expect(SpeechFallback.setUpMessage(recognizer: SeamBatchRecognizer(onDevice: true, allowed: false),
                                            locale: Locale(identifier: "en_IN")) == SpeechFallback.permissionMessage)
        #expect(SpeechFallback.setUpMessage(recognizer: nil, locale: Locale(identifier: "en_IN"))
            == SpeechFallback.didNotHearMessage)
    }
}

// MARK: - Streaming through AppleOnDeviceSpeech

@MainActor @Suite struct SpeechSeamStreamingTests {
    func makeSpeech(_ backend: SeamFakeBackend, timeouts: SeamTimeouts, authorized: Bool = true,
                    segmentSeconds: Double = SpeechFallback.maxSegmentSeconds) -> AppleOnDeviceSpeech {
        AppleOnDeviceSpeech(backend: backend, authorized: { authorized }, scheduleTimeout: timeouts.schedule,
                            segmentSeconds: segmentSeconds)
    }

    @Test func beginStreamingNeedsPermissionAndStartsNoTaskBeforeAudio() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let denied = makeSpeech(backend, timeouts: timeouts, authorized: false)
        #expect(denied.beginStreaming(locale: Locale(identifier: "en_IN")) { _ in } == nil)
        let allowed = makeSpeech(backend, timeouts: timeouts)
        let rec = try #require(allowed.beginStreaming(locale: Locale(identifier: "en_IN")) { _ in })
        // Nothing was appended yet: no recognition task, and finishing says no audio.
        #expect(backend.tasks.isEmpty)
        do {
            _ = try await rec.finish()
            Issue.record("expected noAudio")
        } catch {
            #expect(error as? OnDeviceSpeechError == .noAudio)
        }
        #expect(backend.tasks.isEmpty)
    }

    @Test func streamingShowsPartialsAndFinalizesOnFinish() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let speech = makeSpeech(backend, timeouts: timeouts)
        let box = SeamPartials()
        let rec = try #require(speech.beginStreaming(locale: Locale(identifier: "en_IN")) { box.add($0) })
        rec.append(PCMChunker.littleEndian([1, 2, 3]))
        try await seamWait { backend.tasks.count == 1 }
        let task = backend.tasks[0]
        #expect(task.partials && task.started == 1 && task.appends.count == 1)
        task.partial("open")
        try await seamWait { box.values.last == "open" }
        let finished = Task { try await rec.finish() }
        try await seamWait { task.endedAudio == 1 && timeouts.pending.count == 1 }
        let entry = try #require(timeouts.pending.first)
        #expect(entry.seconds == SpeechFallback.finishTimeout(audioSeconds: 3.0 / SpeechFallback.sampleRate))
        task.partial("open notes")
        try await seamWait { box.values.last == "open notes" }
        task.final("open notes.")
        let finalText = try await finished.value
        #expect(finalText == "open notes.")
        #expect(box.values.last == "open notes.")
        #expect(timeouts.pending.isEmpty)
    }

    @Test func streamingTimeoutReturnsTheLastPartialOrThrows() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let speech = makeSpeech(backend, timeouts: timeouts)
        let box = SeamPartials()
        let rec = try #require(speech.beginStreaming(locale: Locale(identifier: "en_IN")) { box.add($0) })
        rec.append(PCMChunker.littleEndian([1, 2]))
        let finished = Task { try await rec.finish() }
        try await seamWait { backend.tasks.count == 1 && backend.tasks[0].endedAudio == 1 }
        let task = backend.tasks[0]
        task.partial("open you")
        try await seamWait { box.values.last == "open you" }
        timeouts.fireNext()
        let partialText = try await finished.value
        #expect(partialText == "open you")
        #expect(task.cancelled >= 1)

        // No partial at all: the timeout is an error, not empty text.
        let backend2 = SeamFakeBackend()
        let timeouts2 = SeamTimeouts()
        let speech2 = makeSpeech(backend2, timeouts: timeouts2)
        let rec2 = try #require(speech2.beginStreaming(locale: Locale(identifier: "en_IN")) { _ in })
        rec2.append(PCMChunker.littleEndian([1, 2]))
        let finished2 = Task { try await rec2.finish() }
        try await seamWait { backend2.tasks.first?.endedAudio == 1 && timeouts2.pending.count == 1 }
        timeouts2.fireNext()
        do {
            _ = try await finished2.value
            Issue.record("expected timedOut")
        } catch {
            #expect(error as? OnDeviceSpeechError == .timedOut)
        }
    }

    @Test func streamingRollsOverLongRecordingsAndKeepsSegmentOrder() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let speech = makeSpeech(backend, timeouts: timeouts, segmentSeconds: 0.1)
        let box = SeamPartials()
        let rec = try #require(speech.beginStreaming(locale: Locale(identifier: "en_IN")) { box.add($0) })
        // 0.25 s in one chunk: two full 0.1 s requests and one 0.05 s request.
        rec.append(PCMChunker.littleEndian([Int16](repeating: 5, count: 6_000)))
        #expect(backend.tasks.count == 3)
        #expect(backend.tasks.map { $0.partials } == [true, true, true])
        #expect(backend.tasks[0].endedAudio == 1 && backend.tasks[1].endedAudio == 1 && backend.tasks[2].endedAudio == 0)
        let finished = Task { try await rec.finish() }
        try await seamWait { backend.tasks[2].endedAudio == 1 }
        backend.tasks[2].final("third")
        try await seamWait { box.values.last?.contains("third") == true }
        backend.tasks[0].final("first")
        backend.tasks[1].final("second")
        let joined = try await finished.value
        #expect(joined == "first second third")
        #expect(timeouts.pending.isEmpty)
    }

    @Test func cancelStopsAppendingAndCompletesFinishWithCancelled() async throws {
        let backend = SeamFakeBackend()
        let timeouts = SeamTimeouts()
        let speech = makeSpeech(backend, timeouts: timeouts)
        let rec = try #require(speech.beginStreaming(locale: Locale(identifier: "en_IN")) { _ in })
        rec.append(PCMChunker.littleEndian([1, 2]))
        #expect(backend.tasks.count == 1)
        let finished = Task { try await rec.finish() }
        try await seamWait { backend.tasks[0].endedAudio == 1 }
        rec.cancel()
        do {
            _ = try await finished.value
            Issue.record("expected cancelled")
        } catch {
            #expect(error as? OnDeviceSpeechError == .cancelled)
        }
        try await seamWait { backend.tasks[0].cancelled >= 1 }
        rec.append(PCMChunker.littleEndian([3, 4]))
        try await seamSettle()
        #expect(backend.tasks.count == 1)
    }
}

final class SeamPartials: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String] = []
    func add(_ s: String) { lock.withLock { storage.append(s) } }
    var values: [String] { lock.withLock { storage } }
}

// MARK: - Client session: Apple-only streaming, fallback, stop and startup

@MainActor @Suite struct SpeechSeamSessionTests {
    let pcm1 = PCMChunker.littleEndian([100, -100, 200])
    let pcm2 = PCMChunker.littleEndian([50])

    @Test func appleOnlyStreamsPartialsAndSendsTheFinalTextWithTheReleasePointer() async throws {
        let deferred = SeamDeferred()
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamFactory = { locale, onPartial in
            SeamStream(locale: locale, onPartial: onPartial) { try await deferred.finish() }
        }
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        #expect(recognizer.beginCalls == 1)
        s.sendAudio(pcm1, seq: 1)
        s.sendAudio(pcm2, seq: 2)
        let stream = try #require(recognizer.streams.first)
        #expect(stream.appended == [pcm1, pcm2])

        stream.partial("open")
        try await seamWait { s.overlay?.model.bubble?.text == "open" }
        #expect(s.overlay?.model.bubble?.style == .transcript)

        let pointer = ClientState.Point(x: -32, y: 74)
        s.endAudio(at: pointer)
        stream.partial("open notes")
        try await seamWait { s.overlay?.model.bubble?.text == "open notes" }
        deferred.resolve(.success("open notes"))
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "open notes", spoken: true, pointer: pointer))
        #expect(s.overlay?.model.bubble?.text == "open notes")
        #expect(!sent().contains { $0.type == EventType.inputAudioEnd })
        #expect(s.connection.sentFrames == 0)  // never a byte of audio leaves for the brain
        #expect(s.talkPCM.isEmpty)
        #expect(errors().isEmpty)
    }

    @Test func streamingFailureFallsBackToBatchTranscriptionOfTheRecording() async throws {
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamResults = [.failure(OnDeviceSpeechError.timedOut)]
        recognizer.batchResult = .success("open safari")
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        let whole = pcm1 + pcm2
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.sendAudio(pcm2, seq: 2)
        let pointer = ClientState.Point(x: 12, y: 34)
        s.endAudio(at: pointer)
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "open safari", spoken: true, pointer: pointer))
        #expect(recognizer.batchHeard == [whole])
        #expect(errors().isEmpty)
    }

    @Test func whenBothStreamingAndBatchFailTheOverlayClearsAndSaysWhy() async throws {
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamResults = [.failure(OnDeviceSpeechError.timedOut)]
        recognizer.batchResult = .failure(OnDeviceSpeechError.timedOut)
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        let stream = try #require(recognizer.streams.first)
        stream.partial("partial words")
        try await seamWait { s.overlay?.model.bubble?.text == "partial words" }
        s.endAudio(at: ClientState.Point(x: 1, y: 2))
        try await seamWait { !errors().isEmpty }
        #expect(errors().map(\.message) == [SpeechFallback.failureMessage(OnDeviceSpeechError.timedOut)])
        #expect(s.overlay?.model.bubble == nil)
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
        #expect(recognizer.batchHeard == [pcm1])
    }

    @Test func appleOnlyBatchFallbacksUseSpecificFailureMessages() async throws {
        let pointer = ClientState.Point(x: 5, y: 6)
        // No on-device recognition for this language.
        let (noDevice, sent1, err1) = seamSession(SeamBatchRecognizer(onDevice: false), appleOnly: true)
        noDevice.beginTalk()
        noDevice.sendAudio(pcm1, seq: 1)
        noDevice.endAudio(at: pointer)
        try await seamWait { !err1().isEmpty }
        #expect(err1().map(\.message) == [SpeechFallback.noOnDeviceMessage])
        #expect(!sent1().contains { $0.type == EventType.inputTextAppend })

        // Speech Recognition permission refused.
        let (denied, _, err2) = seamSession(SeamBatchRecognizer(onDevice: true, allowed: false), appleOnly: true)
        denied.beginTalk()
        denied.sendAudio(pcm1, seq: 1)
        denied.endAudio(at: pointer)
        try await seamWait { !err2().isEmpty }
        #expect(err2().map(\.message) == [SpeechFallback.permissionMessage])

        // Silence: the did-not-hear hint.
        let (silent, _, err3) = seamSession(SeamBatchRecognizer(result: .failure(OnDeviceSpeechError.nothingHeard)),
                                            appleOnly: true)
        silent.beginTalk()
        silent.sendAudio(pcm1, seq: 1)
        silent.endAudio(at: pointer)
        try await seamWait { !err3().isEmpty }
        #expect(err3().map(\.message) == [SpeechFallback.didNotHearMessage])
    }

    @Test func aNonStreamingRecognizerStillWorksInAppleOnlyMode() async throws {
        let recognizer = SeamBatchRecognizer(result: .success("click here"))
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        let pointer = ClientState.Point(x: -32, y: 74)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.sendAudio(pcm2, seq: 2)
        s.endAudio(at: pointer)
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "click here", spoken: true, pointer: pointer))
        #expect(recognizer.heard == [pcm1 + pcm2])
        #expect(s.connection.sentFrames == 0)
        #expect(errors().isEmpty)
    }

    @Test func aNewPushToTalkClearsTheOldTranscriptAndDropsStalePartialsAndResults() async throws {
        let first = SeamDeferred()
        let second = SeamDeferred()
        var index = 0
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamFactory = { locale, onPartial in
            let d = index == 0 ? first : second
            index += 1
            return SeamStream(locale: locale, onPartial: onPartial) { try await d.finish() }
        }
        let (s, sent, _) = seamSession(recognizer, appleOnly: true)
        let pointer1 = ClientState.Point(x: 10, y: 20)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        let stream1 = try #require(recognizer.streams.first)
        stream1.partial("first request")
        try await seamWait { s.overlay?.model.bubble?.text == "first request" }
        s.endAudio(at: pointer1)

        // The user speaks again before the first recognition finishes.
        s.beginTalk()
        #expect(s.overlay?.model.bubble == nil)
        s.sendAudio(pcm2, seq: 2)
        let stream2 = try #require(recognizer.streams.last)
        stream1.partial("stale partial")
        try await seamSettle()
        #expect(s.overlay?.model.bubble == nil)
        stream2.partial("second request")
        try await seamWait { s.overlay?.model.bubble?.text == "second request" }
        first.resolve(.success("first request"))
        try await seamSettle()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })

        let pointer2 = ClientState.Point(x: 30, y: 40)
        s.endAudio(at: pointer2)
        second.resolve(.success("second request"))
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "second request", spoken: true, pointer: pointer2))
        #expect(s.overlay?.model.bubble?.text == "second request")
    }

    @Test func stopWhileHoldingCancelsTheRecordingAndSendsNothing() async throws {
        let deferred = SeamDeferred()
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamFactory = { locale, onPartial in
            SeamStream(locale: locale, onPartial: onPartial) { try await deferred.finish() }
        }
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        let stream = try #require(recognizer.streams.first)
        stream.partial("half a request")
        try await seamWait { s.overlay?.model.bubble?.text == "half a request" }
        s.userStop()
        #expect(stream.cancelled)
        #expect(s.overlay?.model.bubble == nil)
        #expect(s.talkPCM.isEmpty)
        s.endAudio(at: ClientState.Point(x: 1, y: 2))
        stream.partial("late partial")
        deferred.resolve(.success("half a request"))
        try await seamSettle()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
        #expect(!sent().contains { $0.type == EventType.inputAudioEnd })
        #expect(errors().isEmpty)
    }

    @Test func stopWhileTranscribingDropsTheResultThatArrivesLater() async throws {
        let deferred = SeamDeferred()
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamFactory = { locale, onPartial in
            SeamStream(locale: locale, onPartial: onPartial) { try await deferred.finish() }
        }
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.endAudio(at: ClientState.Point(x: 3, y: 4))
        try await seamWait { recognizer.streams.count == 1 && recognizer.streams[0].finishes == 1 }
        let stream = recognizer.streams[0]
        s.userStop()
        #expect(stream.cancelled)
        deferred.resolve(.success("open safari"))
        try await seamSettle()
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
        #expect(errors().isEmpty)
    }

    @Test func audioAfterReleaseIsNotBuffered() async throws {
        let recognizer = SeamBatchRecognizer(result: .success("open notes"))
        let (s, sent, _) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.endAudio(at: ClientState.Point(x: 1, y: 1))
        s.sendAudio(pcm2, seq: 2)  // a late buffer after release
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        #expect(recognizer.heard == [pcm1])
    }

    @Test func audioBeforeTheBrainIsVerifiedIsKeptAndTranscribedLocally() async throws {
        let recognizer = SeamBatchRecognizer(result: .success("open notes"))
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        // No beginTalk: the session appeared while the user was already holding
        // the talk keys (the app was still starting the brain).
        s.sendAudio(pcm1, seq: 1)
        s.sendAudio(pcm2, seq: 2)
        #expect(s.talkPCM == pcm1 + pcm2)
        let pointer = ClientState.Point(x: 8, y: 9)
        s.endAudio(at: pointer)
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "open notes", spoken: true, pointer: pointer))
        #expect(recognizer.heard == [pcm1 + pcm2])
        #expect(errors().isEmpty)
    }

    @Test func spokenTextHeardBeforeTheBrainProvesItselfIsSentOnceItDoes() async throws {
        let token = "test-owner-token-" + String(repeating: "0", count: 32)
        let recognizer = SeamBatchRecognizer(result: .success("click here"))
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true, ownerToken: token)
        s.opened()
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        let pointer = ClientState.Point(x: -32, y: 74)
        s.endAudio(at: pointer)
        try await seamWait { s.overlay?.model.bubble?.text == "click here" }
        #expect(sent().map(\.type) == [EventType.sessionCreate])
        let create = try #require(sent().first { $0.type == EventType.sessionCreate })
        guard case .object(let o) = create.data, case .string(let nonce) = o["owner_nonce"] else {
            Issue.record("session.create has no owner nonce")
            return
        }
        let proof = BrainLaunch.ownerProof(token: token, role: .brain, nonce: nonce)
        s.handle(Envelope(type: EventType.sessionCreated, ts: 0,
                          data: ["session": .string("s_fake"), "brain": .string("rashy/0.3.1"),
                                 "provider": .string("fake:demo"), "owner_proof": .string(proof)]))
        let types = sent().map(\.type)
        #expect(types.contains(EventType.inputTextAppend))
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "click here", spoken: true, pointer: pointer))
        #expect(errors().isEmpty)
        s.close()
    }

    @Test func wakePhraseIsStrippedBeforeThePlannerSeesTheTranscript() async throws {
        let recognizer = SeamStreamingRecognizer()
        recognizer.streamResults = [.success("Hey Rashy, open YouTube and play Tamil songs")]
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        let pointer = ClientState.Point(x: 4, y: 5)
        s.endAudio(at: pointer)
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        let text = try #require(sent().last { $0.type == EventType.inputTextAppend }).payload(InputTextAppend.self)
        #expect(text == InputTextAppend(text: "open YouTube and play Tamil songs", spoken: true, pointer: pointer))
        #expect(s.overlay?.model.bubble?.text == "open YouTube and play Tamil songs")
        #expect(errors().isEmpty)
    }

    @Test func aWakeOnlyRecordingAsksForTheCommand() async throws {
        let recognizer = SeamBatchRecognizer(result: .success("Hey Rashy"))
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.endAudio(at: ClientState.Point(x: 1, y: 1))
        try await seamWait { !errors().isEmpty }
        #expect(errors().map(\.message) == [SpeechFallback.didNotHearMessage])
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
        #expect(s.overlay?.model.bubble == nil)
    }

    @Test func recordingsPastTheCapStopWithTheTooLongMessage() async throws {
        let recognizer = SeamStreamingRecognizer()
        let (s, sent, errors) = seamSession(recognizer, appleOnly: true)
        s.beginTalk()
        let chunk = Data(repeating: 1, count: 1 << 20)
        for i in 0..<6 { s.sendAudio(chunk, seq: UInt32(i + 1)) }  // 6 MiB > 120 s cap
        let stream = try #require(recognizer.streams.first)
        #expect(stream.cancelled)
        #expect(s.talkPCM.count <= SpeechFallback.maxBytes)
        s.endAudio(at: ClientState.Point(x: 1, y: 1))
        try await seamWait { !errors().isEmpty }
        #expect(errors().map(\.message) == [SpeechFallback.tooLongMessage])
        #expect(!sent().contains { $0.type == EventType.inputTextAppend })
        #expect(recognizer.batchHeard.isEmpty)
    }

    @Test func aBrainFallbackErrorDoesNotStealANewHeldRecording() async throws {
        let recognizer = SeamBatchRecognizer(result: .success("click here"))
        let (s, sent, errors) = seamSession(recognizer, appleOnly: false)
        s.beginTalk()
        s.sendAudio(pcm1, seq: 1)
        s.handle(seamError())
        // Still held: the error is shown but the new recording is untouched.
        #expect(errors().count == 1)
        #expect(recognizer.heard.isEmpty)
        #expect(s.talkPCM == pcm1)
        let pointer = ClientState.Point(x: 7, y: 8)
        s.endAudio(at: pointer)
        #expect(sent().contains { $0.type == EventType.inputAudioEnd })
        s.handle(seamError())
        try await seamWait { sent().contains { $0.type == EventType.inputTextAppend } }
        #expect(recognizer.heard == [pcm1])
        // The release pointer travelled with input.audio.end; the brain keeps it.
        let end = try #require(sent().last { $0.type == EventType.inputAudioEnd })
        #expect(end.data["pointer"] != nil)
        #expect(errors().count == 1)
    }

    @Test func theSpeechOnDeviceCapabilityIsAdvertisedOnlyWhenAudioNeverLeaves() {
        var cfg = SessionConfig()
        cfg.mode = .dryRun
        cfg.inputTap = false
        let plain = ClientSession(config: cfg)
        #expect(!plain.capabilities.contains("speech.ondevice"))
        cfg.transcribeBeforeSendingAudio = true
        let local = ClientSession(config: cfg)
        #expect(local.capabilities.contains("speech.ondevice"))
    }
}

// MARK: - Overlay, microphone format and the hotkey release watch

@MainActor @Suite struct SpeechSeamOverlayAndInputTests {
    @Test func transcriptClearsWhenTheTaskEndsOrFailsAndOnANewTurn() {
        let model = BuddyModel()
        model.transcript("open notes")
        #expect(model.bubble?.style == .transcript)
        model.set(state: .thinking)
        #expect(model.bubble?.text == "open notes")  // stays while the request runs
        model.set(state: .done)
        #expect(model.bubble == nil)

        model.transcript("open mail")
        model.set(state: .paused)
        #expect(model.bubble == nil)

        model.transcript("open safari")
        model.showError("Blocked for safety")
        #expect(model.bubble == nil)

        model.transcript("open notes")
        model.clearBubble()
        #expect(model.bubble == nil)

        model.say("Done")
        model.set(state: .done)
        #expect(model.bubble?.style == .say)  // a spoken reply keeps its own fade
        model.clearTranscript()
        #expect(model.bubble?.style == .say)
    }

    @Test func micStreamerRejectsFormatsWithNoInput() throws {
        let node = try #require(AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 1))
        let hardware = try #require(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        #expect(MicStreamer.usableTapFormat(hardware: AVAudioFormat(), node: node) == node)
        #expect(MicStreamer.usableTapFormat(hardware: hardware, node: node) == hardware)
        #expect(MicStreamer.usableTapFormat(hardware: AVAudioFormat(), node: AVAudioFormat()) == nil)
    }

    @Test func talkKeyWatchNoticesAReleaseTheHotkeyMissed() {
        let shortcut = Shortcut.defaultTalk
        var watch = TalkKeyWatch(shortcut: shortcut, interval: 0.25)
        #expect(watch.requiredFlags == CGEventFlags.maskControl.rawValue)
        let held = TalkKeyWatch.State(keyDown: true, modifiers: CGEventFlags.maskControl.rawValue)
        let extraModifier = TalkKeyWatch.State(keyDown: true,
                                               modifiers: CGEventFlags.maskControl.rawValue | CGEventFlags.maskShift.rawValue)
        let released = TalkKeyWatch.State(keyDown: false, modifiers: 0)
        let keyWithoutControl = TalkKeyWatch.State(keyDown: true, modifiers: 0)
        watch.begin(now: 10)
        #expect(watch.stillHeld(now: 10.1, state: { held }) == nil)  // waits one interval
        #expect(watch.stillHeld(now: 10.25, state: { held }) == true)
        #expect(watch.stillHeld(now: 10.3, state: { released }) == nil)
        #expect(watch.stillHeld(now: 10.5, state: { released }) == false)
        #expect(watch.stillHeld(now: 10.75, state: { keyWithoutControl }) == false)
        #expect(watch.stillHeld(now: 11.0, state: { extraModifier }) == true)
        watch.end()
        #expect(watch.stillHeld(now: 12.0, state: { held }) == nil)
    }
}
