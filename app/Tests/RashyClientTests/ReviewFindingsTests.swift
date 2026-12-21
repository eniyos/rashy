import AVFoundation
import Testing
@testable import RashyClient

/// Wave 4 review follow-up: a MicStreamer.start() failure leaves the capture
/// refusing late buffers instead of accepting them.
@Suite struct ReviewFindingsTests {
    private func buffer() throws -> AVAudioPCMBuffer {
        let fmt = try #require(AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 1))
        let frames = AVAudioFrameCount(44_100 * 0.1)
        let buf = try #require(AVAudioPCMBuffer(pcmFormat: fmt, frameCapacity: frames))
        buf.frameLength = frames
        let data = try #require(buf.floatChannelData)
        for i in 0..<Int(frames) { data[0][i] = 0.25 * sin(2 * .pi * 440 * Float(i) / 44_100) }
        return buf
    }

    @Test func aFailedStartRefusesLateBuffers() throws {
        let mic = MicStreamer()
        var chunks = 0
        var levels = 0
        mic.onChunk = { _ in chunks += 1 }
        mic.onLevel = { _ in levels += 1 }
        mic.handle(try buffer())
        #expect(chunks > 0 && levels > 0)
        // Both failure paths in start() call abandonStart(): no tap is
        // installed, the converter is dropped, and accepting is false, so a
        // buffer already on its way from the audio thread is ignored.
        mic.abandonStart()
        let chunksBefore = chunks
        let levelsBefore = levels
        mic.handle(try buffer())
        #expect(chunks == chunksBefore)
        #expect(levels == levelsBefore)
        #expect(!mic.running)
    }
}
