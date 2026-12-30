/// Fewest frames an utterance can be ended after (≈384 ms at 32 ms frames); keeps a brief
/// breath or click from closing a sentence before it finishes.
pub const MIN_SILENCE_FRAMES: usize = 12;
/// While already in speech, a frame this fraction of the entry threshold still counts as
/// voiced (hysteresis), so brief dips between words do not accumulate silence and split one
/// sentence into two utterances.
pub const HOLD_THRESHOLD_FACTOR: f32 = 0.72;

/// Adaptive, non-poisoning Voice Activity Detector for always-listening Windows microphones.
///
/// Unlike naive calibrators that lock onto speech if the user talks immediately, this tracks
/// the ambient floor asymmetrically (fast downward tracking, ultra-slow upward tracking only
/// during non-speech), so quiet laptop/USB mics trigger on the very first voiced frame.
#[derive(Debug, Clone)]
pub struct SimpleVad {
    noise_floor: f32,
    speech_frames: usize,
    silence_frames: usize,
    in_speech: bool,
    silence_limit_frames: usize,
}

impl SimpleVad {
    /// `frame_ms`: duration of each audio chunk (32ms for 512 samples @ 16kHz)
    pub fn new(silence_ms: u64, frame_ms: u64) -> Self {
        let silence_limit_frames =
            ((silence_ms / frame_ms.max(1)).max(MIN_SILENCE_FRAMES as u64)) as usize;
        Self {
            noise_floor: 0.0012,
            speech_frames: 0,
            silence_frames: 0,
            in_speech: false,
            silence_limit_frames,
        }
    }

    /// Reset per-utterance state while preserving the learned ambient `noise_floor`.
    pub fn reset_utterance(&mut self) {
        self.speech_frames = 0;
        self.silence_frames = 0;
        self.in_speech = false;
    }

    pub fn reset(&mut self) {
        self.noise_floor = 0.0012;
        self.reset_utterance();
    }

    pub fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    pub fn silence_limit_frames(&self) -> usize {
        self.silence_limit_frames
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise_floor
    }

    /// Returns `(is_voiced_now, rms_level, utterance_ended)`
    pub fn process(&mut self, samples: &[f32]) -> (bool, f32, bool) {
        if samples.is_empty() {
            return (false, 0.0, false);
        }
        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
        let rms = (sum_sq / samples.len() as f32).sqrt();

        // Sensitive threshold that works cleanly on USB & built-in laptop mics
        let threshold = (self.noise_floor * 2.1 + 0.0015).clamp(0.0020, 0.025);
        // Enter speech at the full threshold, then hold it at the lower hysteresis threshold
        // so a quiet syllable or trailing breath never splits the sentence.
        let voiced = rms >= threshold
            || (self.in_speech && rms >= threshold * HOLD_THRESHOLD_FACTOR);

        if voiced {
            self.speech_frames += 1;
            self.silence_frames = 0;
            // Trigger immediately on the first voiced frame (backed by 384ms pre-speech ring buffer)
            self.in_speech = true;
            (true, rms, false)
        } else {
            // Asymmetric ambient floor tracking: drop down quickly in silence, rise very slowly in steady hum
            if rms < self.noise_floor {
                self.noise_floor = (self.noise_floor * 0.80 + rms * 0.20).clamp(0.0003, 0.015);
            } else if !self.in_speech {
                self.noise_floor = (self.noise_floor * 0.995 + rms * 0.005).clamp(0.0003, 0.015);
            }

            if self.in_speech {
                self.silence_frames += 1;
                if self.silence_frames >= self.silence_limit_frames {
                    self.in_speech = false;
                    self.speech_frames = 0;
                    self.silence_frames = 0;
                    return (false, rms, true);
                }
            } else {
                self.speech_frames = 0;
            }
            (false, rms, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_speech_on_frame_zero_is_detected_and_ends_after_silence() {
        let mut vad = SimpleVad::new(512, 32);
        let speech = vec![0.012f32; 512];
        let quiet = vec![0.0004f32; 512];

        let (v0, _, ended0) = vad.process(&speech);
        assert!(v0, "speech on very first frame must not be dropped");
        assert!(!ended0);
        assert!(vad.is_in_speech());

        let mut ended = false;
        for _ in 0..20 {
            let (_, _, e) = vad.process(&quiet);
            if e {
                ended = true;
                break;
            }
        }
        assert!(ended, "silence after speech must trigger utterance_ended");
    }

    #[test]
    fn silence_limit_never_drops_below_the_minimum_frames() {
        // 780 ms default at 32 ms frames = 24 frames; tiny configured values still clamp to 12.
        assert_eq!(SimpleVad::new(780, 32).silence_limit_frames(), 24);
        assert_eq!(SimpleVad::new(100, 32).silence_limit_frames(), MIN_SILENCE_FRAMES);
    }

    #[test]
    fn brief_dips_while_speaking_do_not_split_the_utterance() {
        let mut vad = SimpleVad::new(780, 32);
        let speech = vec![0.012f32; 512];
        let dip = vec![0.0035f32; 512]; // below entry threshold (~0.00402), above hold (~0.00289)
        let quiet = vec![0.0004f32; 512];
        let (voiced, _, _) = vad.process(&speech);
        assert!(voiced);
        // 40 frames (~1.28 s) of a soft syllable/breath dip is longer than the silence limit,
        // yet hysteresis holds the utterance open.
        for i in 0..40 {
            let (v, _, ended) = vad.process(&dip);
            assert!(v, "dip frame {i} should stay in speech");
            assert!(!ended, "dip frame {i} must not end the utterance");
            assert!(vad.is_in_speech());
        }
        // Real silence still ends the utterance once the silence limit is reached.
        let mut ended = false;
        for _ in 0..(vad.silence_limit_frames() + 2) {
            if vad.process(&quiet).2 {
                ended = true;
                break;
            }
        }
        assert!(ended);
    }

    #[test]
    fn silence_accumulates_after_a_brief_dip_then_resumes() {
        let mut vad = SimpleVad::new(780, 32);
        let speech = vec![0.012f32; 512];
        let quiet = vec![0.0004f32; 512];
        assert!(vad.process(&speech).0);
        // Half a silence window of real quiet does not end speech; a voiced frame resets it.
        for _ in 0..(vad.silence_limit_frames() / 2) {
            assert!(!vad.process(&quiet).2);
        }
        assert!(vad.is_in_speech());
        assert!(vad.process(&speech).0);
        assert!(!vad.process(&speech).2);
        let mut ended = false;
        for _ in 0..(vad.silence_limit_frames() + 2) {
            if vad.process(&quiet).2 {
                ended = true;
                break;
            }
        }
        assert!(ended);
    }
}
