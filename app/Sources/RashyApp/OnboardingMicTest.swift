import AVFoundation
import Foundation
import RashyClient
import SwiftUI

@MainActor
final class OnboardingMicTest: ObservableObject {
    @Published private(set) var armed = false
    @Published private(set) var level = 0.0
    @Published private(set) var transcript: String?
    @Published private(set) var note: String?

    private let mic = MicStreamer()
    private let audio = Recording()
    private var locale = Locale.current
    private var generation = 0

    func arm(device: UInt32?, locale: Locale) {
        armed = true
        transcript = nil
        self.locale = locale
        mic.deviceID = device
        note = "Hold your talk shortcut and say a few words."
        let audio = self.audio
        mic.onChunk = { audio.append($0) }
        mic.onLevel = { [weak self] level in
            DispatchQueue.main.async { [weak self] in
                if self?.mic.running == true { self?.level = level }
            }
        }
    }

    func begin() {
        guard armed, !mic.running else { return }
        guard MicStreamer.permission == .authorized else {
            note = "Grant microphone access in Privacy, then try again."
            return
        }
        generation += 1
        _ = audio.take()
        transcript = nil
        do {
            try mic.start()
            note = "Listening on this Mac…"
        } catch { note = "Could not open the microphone. Check your input in Voice settings." }
    }

    func end() {
        guard mic.running else { return }
        mic.stop()
        level = 0
        let data = audio.take()
        let token = generation
        note = "Transcribing on this Mac…"
        Task { [weak self, locale] in
            let recognizer = AppleOnDeviceSpeech()
            let option = await SpeechFallback.choose(brainAsked: true, recognizer: recognizer, locale: locale, hasAudio: !data.isEmpty)
            guard let self, armed, token == generation else { return }
            let result = option == .appleOnDevice ? try? await recognizer.transcribe(data, locale: locale) : nil
            guard armed, token == generation else { return }
            transcript = result
            note = result == nil ? "No on-device transcript. Check Speech Recognition permission and your language, then try again." : "This test stayed on this Mac."
            if let result { AccessibilityNotification.Announcement("Heard: \(result)").post() }
        }
    }

    func stop() {
        generation += 1
        mic.stop()
        _ = audio.take()
        armed = false
        level = 0
        transcript = nil
        note = nil
    }

    private final class Recording: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()

        func append(_ chunk: Data) {
            lock.withLock { if data.count + chunk.count <= SpeechFallback.maxBytes { data.append(chunk) } }
        }

        func take() -> Data {
            lock.withLock { defer { data = Data() }; return data }
        }
    }
}
