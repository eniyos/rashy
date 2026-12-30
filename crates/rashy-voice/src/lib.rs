pub mod capture;
pub mod corrector;
#[cfg(target_os = "macos")]
mod echo;
pub mod ffi;
pub mod resampler;
pub mod ring;
pub mod silero;
pub mod speaker;
pub mod speech_out;
pub mod steerer;
pub mod vad;

pub use capture::{list_input_devices, probe_microphone, VoiceEngine, VoiceUiState};
pub use corrector::{
    ContextSpeechCorrector, CorrectionContext, CorrectionOutcome, BUILTIN_APP_VOCABULARY,
};
#[cfg(target_os = "macos")]
pub use capture::request_microphone_access;
#[cfg(target_os = "macos")]
pub use echo::{microphone_allowed, show_microphone_modes};
pub use ffi::TranscribeEngine;
pub use resampler::Resampler16k;
pub use ring::{AudioRingBuffer, TimestampedFrame};
pub use silero::{SileroVad, VadEndpointState, VadEngine};
pub use speaker::{extract_voice_embedding, SpeakerProfile, SpeakerVerdict, SpeakerVerifier};
pub use speech_out::SpeechFeedbackGuard;
pub use steerer::{
    assess_utterance, classify_dormant_wake, classify_speech_signal, has_command_cue,
    is_exact_command, looks_unfinished, CoalescedFinal, DormantWakeDecision, FinalizedSpeech,
    IncrementalWordSteerer, SteerDecision, UtteranceCoalescer, UtteranceQuality, UtteranceVerdict,
};
pub use vad::SimpleVad;

pub use steerer::next_session;
