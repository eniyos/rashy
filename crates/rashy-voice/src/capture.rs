use crate::corrector::ContextSpeechCorrector;
use crate::ffi::TranscribeEngine;
use crate::resampler::Resampler16k;
use crate::ring::AudioRingBuffer;
use crate::silero::VadEngine;
use crate::speaker::{SpeakerProfile, SpeakerVerifier};
use crate::speech_out::SpeechFeedbackGuard;
use crate::steerer::{
    assess_utterance, classify_speech_signal, has_command_cue, looks_unfinished,
    IncrementalWordSteerer, SteerDecision, UtteranceCoalescer, UtteranceVerdict,
};
use anyhow::{anyhow, Result};
use rashy_core::{SteerEvent, SteerSignal, SteeringHub, VoiceConfig};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::RwLock;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Microphone VAD frames are 512 samples at 16 kHz.
pub const AUDIO_FRAME_MS: u64 = 32;
/// Shortest silence accepted from config before an utterance is finalized. Keeps a quick
/// breath from closing a sentence; the old 380 ms floor split one sentence into two runs.
pub const MIN_ENDPOINT_SILENCE_MS: u64 = 760;
/// Longest silence accepted from config before an utterance is finalized.
pub const MAX_ENDPOINT_SILENCE_MS: u64 = 1_100;
/// Extra frames (~256 ms) granted when the transcript stops on an unfinished phrase
/// ("... the", "... and", "... in") so trailing noise or a breath never splits one sentence.
pub const ENDPOINT_GRACE_FRAMES: usize = 8;
/// Hard cap on a single utterance (~28.8 s at 32 ms frames) so nonstop speech still flushes.
pub const MAX_UTTERANCE_FRAMES: usize = 900;

fn effective_endpoint_silence_ms(configured: u64) -> u64 {
    configured.clamp(MIN_ENDPOINT_SILENCE_MS, MAX_ENDPOINT_SILENCE_MS)
}

/// End-of-utterance decision with a short grace window for unfinished phrases.
#[derive(Debug, Clone)]
struct EndpointGate {
    grace_frames: usize,
    extra_quiet: usize,
}

impl EndpointGate {
    fn new() -> Self {
        Self {
            grace_frames: ENDPOINT_GRACE_FRAMES,
            extra_quiet: 0,
        }
    }

    fn reset(&mut self) {
        self.extra_quiet = 0;
    }

    /// `over_silence` is true once VAD ended or silence reached the configured limit.
    fn should_finalize(&mut self, over_silence: bool, voiced: bool, unfinished: bool) -> bool {
        if voiced {
            self.extra_quiet = 0;
            return false;
        }
        if !over_silence {
            self.extra_quiet = 0;
            return false;
        }
        if unfinished && self.extra_quiet < self.grace_frames {
            self.extra_quiet += 1;
            return false;
        }
        self.extra_quiet = 0;
        true
    }
}

/// Live partials steer an already-running task only when a run is active and the text is a
/// control signal or carries a command cue. While no run is active, partials stay display-only.
fn partial_may_steer(run_active: bool, text: &str) -> bool {
    if !run_active {
        return false;
    }
    let signal = classify_speech_signal(text);
    matches!(
        signal,
        SteerSignal::Stop | SteerSignal::Hold | SteerSignal::PrepareSession
    ) || has_command_cue(text)
}

#[derive(Debug, Clone, Default)]
pub struct VoiceUiState {
    pub ready: bool,
    pub listening: bool,
    /// True when the local STT model was automatically unloaded after inactivity to free RAM.
    /// Pressing the mic shortcut reloads it seamlessly on demand.
    pub unloaded_idle: bool,
    /// True during the brief ~500ms window while an unloaded STT model is reloading into RAM.
    pub reloading: bool,
    pub mic_name: String,
    pub backend_label: String,
    pub partial_transcript: String,
    pub last_heard: String,
    pub rms_level: f32,
    pub waveform: [f32; 16],
    pub last_error: Option<String>,
}

enum VoiceCmd {
    Reload(VoiceConfig),
    StartListening,
    StopListening,
    SetDevice(Option<String>),
    Shutdown,
}

/// Enumerates all Windows WASAPI input microphones (deduplicated, with the system default listed first).
pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let mut names = Vec::new();
    if let Some(ref def) = default_name {
        names.push(def.clone());
    }
    if let Ok(devs) = host.input_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                if !name.trim().is_empty() && !names.iter().any(|existing| existing == &name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

fn select_input_device(preferred: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(devs) = host.input_devices() {
            for d in devs {
                if d.name().ok().as_deref() == Some(target) {
                    return Ok(d);
                }
            }
        }
        tracing::warn!(
            "Preferred microphone {:?} not found; falling back to system default",
            target
        );
    }
    host.default_input_device()
        .ok_or_else(|| anyhow!("no default microphone found"))
}

/// Manages true always-listening local WASAPI microphone capture, anti-aliased 16 kHz resampling,
/// Moonshine Medium / local streaming STT (`transcribe.dll`), pre-speech buffered VAD,
/// and live ~3-word mid-flight steering into `SteeringHub`.
#[derive(Clone)]
pub struct VoiceEngine {
    tx: mpsc::Sender<VoiceCmd>,
    ui_state: Arc<RwLock<VoiceUiState>>,
    listening_flag: Arc<AtomicBool>,
    confirm_intercept: Arc<AtomicBool>,
    confirm_transcript: Arc<RwLock<String>>,
    corrector: ContextSpeechCorrector,
    speech_guard: SpeechFeedbackGuard,
    agent_running: Arc<AtomicBool>,
}

impl VoiceEngine {
    pub fn start(cfg: VoiceConfig, hub: SteeringHub) -> Self {
        let (tx, rx) = mpsc::channel::<VoiceCmd>();
        let ui_state = Arc::new(RwLock::new(VoiceUiState {
            backend_label: "Initializing local STT...".into(),
            ..Default::default()
        }));
        let listening_flag = Arc::new(AtomicBool::new(false));
        let confirm_intercept = Arc::new(AtomicBool::new(false));
        let confirm_transcript = Arc::new(RwLock::new(String::new()));
        let corrector = ContextSpeechCorrector::new();
        let speech_guard = SpeechFeedbackGuard::new(cfg.feedback_mode);
        let agent_running = Arc::new(AtomicBool::new(false));

        let ui_bg = Arc::clone(&ui_state);
        let flag_bg = Arc::clone(&listening_flag);
        let confirm_flag_bg = Arc::clone(&confirm_intercept);
        let confirm_text_bg = Arc::clone(&confirm_transcript);
        let corr_bg = corrector.clone();
        let guard_bg = speech_guard.clone();
        let running_bg = Arc::clone(&agent_running);
        std::thread::Builder::new()
            .name("rashy-voice-worker".into())
            .spawn(move || {
                run_voice_worker(
                    cfg,
                    hub,
                    rx,
                    ui_bg,
                    flag_bg,
                    confirm_flag_bg,
                    confirm_text_bg,
                    corr_bg,
                    guard_bg,
                    running_bg,
                );
            })
            .ok();

        Self {
            tx,
            ui_state,
            listening_flag,
            confirm_intercept,
            confirm_transcript,
            corrector,
            speech_guard,
            agent_running,
        }
    }

    /// Tells the voice worker whether an agent run is currently active. Live 3-word partial
    /// steers are only published while a run is active, so a new run always starts from a
    /// completed (VAD/stop-flushed), quality-gated utterance. Defaults to `false` until wired.
    pub fn set_agent_running(&self, running: bool) {
        self.agent_running.store(running, Ordering::SeqCst);
    }

    pub fn agent_running(&self) -> bool {
        self.agent_running.load(Ordering::SeqCst)
    }

    /// Shared flag the app can wire to its run lifecycle instead of calling `set_agent_running`.
    pub fn agent_running_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.agent_running)
    }

    /// Routes live STT transcripts into the human confirmation popup without sending
    /// `"yes"` / `"no"` as a new agent task into `SteeringHub`.
    pub fn set_confirm_intercept(&self, active: bool) {
        self.confirm_transcript.write().clear();
        self.confirm_intercept.store(active, Ordering::SeqCst);
    }

    pub fn confirm_transcript(&self) -> String {
        self.confirm_transcript.read().clone()
    }

    pub fn corrector(&self) -> &ContextSpeechCorrector {
        &self.corrector
    }

    pub fn speech_guard(&self) -> &SpeechFeedbackGuard {
        &self.speech_guard
    }

    pub fn reload(&self, config: VoiceConfig) {
        let _ = self.tx.send(VoiceCmd::Reload(config));
    }

    pub fn start_listening(&self) {
        self.listening_flag.store(true, Ordering::SeqCst);
        let _ = self.tx.send(VoiceCmd::StartListening);
    }

    pub fn stop_listening(&self) {
        self.listening_flag.store(false, Ordering::SeqCst);
        let _ = self.tx.send(VoiceCmd::StopListening);
    }

    /// Preserve the current listening state when selecting an input device.
    pub fn set_input_device(&self, device_name: Option<String>) {
        let _ = self.tx.send(VoiceCmd::SetDevice(device_name));
    }

    pub fn toggle_listening(&self) -> bool {
        if self.is_listening() {
            self.stop_listening();
            false
        } else {
            self.start_listening();
            true
        }
    }

    pub fn is_listening(&self) -> bool {
        self.listening_flag.load(Ordering::SeqCst)
    }

    pub fn ui_state(&self) -> VoiceUiState {
        self.ui_state.read().clone()
    }

    pub fn shutdown(&self) {
        self.listening_flag.store(false, Ordering::SeqCst);
        let _ = self.tx.send(VoiceCmd::Shutdown);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_voice_worker(
    cfg: VoiceConfig,
    hub: SteeringHub,
    cmd_rx: mpsc::Receiver<VoiceCmd>,
    ui: Arc<RwLock<VoiceUiState>>,
    listening_flag: Arc<AtomicBool>,
    confirm_intercept: Arc<AtomicBool>,
    confirm_transcript: Arc<RwLock<String>>,
    corrector: ContextSpeechCorrector,
    speech_guard: SpeechFeedbackGuard,
    agent_running: Arc<AtomicBool>,
) {
    let mut cfg = cfg;
    loop {
        let Some(next) = run_with_config(
            &cfg,
            &hub,
            &cmd_rx,
            &ui,
            &listening_flag,
            &confirm_intercept,
            &confirm_transcript,
            &corrector,
            &speech_guard,
            &agent_running,
        ) else {
            break;
        };
        cfg = next;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_with_config(
    cfg: &VoiceConfig,
    hub: &SteeringHub,
    cmd_rx: &mpsc::Receiver<VoiceCmd>,
    ui: &Arc<RwLock<VoiceUiState>>,
    listening_flag: &Arc<AtomicBool>,
    confirm_intercept: &Arc<AtomicBool>,
    confirm_transcript: &Arc<RwLock<String>>,
    corrector: &ContextSpeechCorrector,
    speech_guard: &SpeechFeedbackGuard,
    agent_running: &Arc<AtomicBool>,
) -> Option<VoiceConfig> {
    speech_guard.set_mode(cfg.feedback_mode);
    let profile = SpeakerProfile::load(&SpeakerProfile::default_path());
    let speaker_verifier = SpeakerVerifier::new(
        cfg.speaker_filter_enabled,
        cfg.speaker_threshold,
        profile,
    );
    let mut engine: Option<TranscribeEngine> = None;
    let mut active_backend_label = String::new();
    let mut unloaded_for_idle = false;
    if cfg.enabled {
        match TranscribeEngine::load(
            Path::new(&cfg.transcribe_dll_path),
            Path::new(&cfg.stt_model_path),
            cfg.n_threads,
            cfg.use_vulkan,
        ) {
            Ok(eng) => {
                let label = format!("{} (transcribe.cpp {})", eng.model_label(), eng.version());
                tracing::info!("Local STT ready: {}", label);
                active_backend_label = label.clone();
                let mut st = ui.write();
                st.ready = true;
                st.unloaded_idle = false;
                st.reloading = false;
                st.backend_label = label;
                st.last_error = None;
                engine = Some(eng);
            }
            Err(e) => {
                tracing::warn!("Local STT unavailable (text steering still active): {e:#}");
                let mut st = ui.write();
                st.ready = false;
                st.unloaded_idle = false;
                st.reloading = false;
                st.backend_label = "Text mode (local speech model unavailable)".into();
                st.last_error = Some(format!("{e:#}"));
            }
        }
    } else {
        let mut st = ui.write();
        st.unloaded_idle = false;
        st.reloading = false;
        st.backend_label = "Voice disabled in settings".into();
    }

    let mut steerer = IncrementalWordSteerer::new(cfg.steer_word_stride);
    let mut coalescer = UtteranceCoalescer::new();
    let coalesce_clock = Instant::now();
    let mut vad: Option<VadEngine> = Some(VadEngine::load_or_fallback(
        Path::new(&cfg.vad_model_path),
        effective_endpoint_silence_ms(cfg.vad_silence_ms),
        AUDIO_FRAME_MS,
    ));

    let mut selected_device: Option<String> = cfg.input_device.clone();
    let mut idle_since = Instant::now();

    #[cfg(target_os = "macos")]
    let mut quiet_mic = None;
    #[cfg(target_os = "macos")]
    if engine.is_some() && crate::echo::microphone_allowed() {
        if let Ok(name) = select_input_device(selected_device.as_deref()).and_then(|d| Ok(d.name()?)) {
            prepare_quiet_mic(&mut quiet_mic, &name);
        }
    }

    // Auto-start true always-listening mode as soon as local STT is ready!
    if engine.is_some() && cfg.always_listening {
        listening_flag.store(true, Ordering::SeqCst);
    }

    loop {
        if listening_flag.load(Ordering::SeqCst) {
            // If the STT model was unloaded during idle standby, reload it seamlessly on demand!
            if engine.is_none() && unloaded_for_idle && cfg.enabled {
                {
                    let mut st = ui.write();
                    st.reloading = true;
                    st.backend_label = "Loading speech model…".into();
                    st.last_error = None;
                }
                match TranscribeEngine::load(
                    Path::new(&cfg.transcribe_dll_path),
                    Path::new(&cfg.stt_model_path),
                    cfg.n_threads,
                    cfg.use_vulkan,
                ) {
                    Ok(eng) => {
                        let label = format!("{} (transcribe.cpp {})", eng.model_label(), eng.version());
                        tracing::info!("Reloaded local STT on shortcut wake: {}", label);
                        active_backend_label = label.clone();
                        engine = Some(eng);
                        vad = Some(VadEngine::load_or_fallback(
                            Path::new(&cfg.vad_model_path),
                            effective_endpoint_silence_ms(cfg.vad_silence_ms),
                            AUDIO_FRAME_MS,
                        ));
                        unloaded_for_idle = false;
                        let mut st = ui.write();
                        st.ready = true;
                        st.unloaded_idle = false;
                        st.reloading = false;
                        st.backend_label = label;
                    }
                    Err(e) => {
                        tracing::error!("Failed to reload STT model on wake: {e:#}");
                        listening_flag.store(false, Ordering::SeqCst);
                        let mut st = ui.write();
                        st.ready = false;
                        st.reloading = false;
                        st.unloaded_idle = false;
                        st.last_error = Some(format!("Speech reload failed: {e:#}"));
                        continue;
                    }
                }
            }

            let Some(ref mut stt) = engine else {
                listening_flag.store(false, Ordering::SeqCst);
                continue;
            };
            let vad_ref = vad.get_or_insert_with(|| {
                VadEngine::load_or_fallback(
                    Path::new(&cfg.vad_model_path),
                    effective_endpoint_silence_ms(cfg.vad_silence_ms),
                    AUDIO_FRAME_MS,
                )
            });

            steerer.reset();
            vad_ref.reset();
            {
                let mut st = ui.write();
                st.listening = true;
                st.partial_transcript.clear();
                st.last_error = None;
            }

            let res = run_continuous_listening(
                stt,
                &mut steerer,
                vad_ref,
                &hub,
                &ui,
                &listening_flag,
                &confirm_intercept,
                &confirm_transcript,
                &cmd_rx,
                &mut selected_device,
                cfg.contextual_correction,
                corrector,
                &speaker_verifier,
                speech_guard,
                &mut coalescer,
                coalesce_clock,
                agent_running,
                #[cfg(target_os = "macos")]
                &mut quiet_mic,
            );

            stt.reset();
            idle_since = Instant::now();
            match res {
                Ok(ListenExit::Reload(cfg)) => return Some(cfg),
                Ok(ListenExit::Shutdown) => {
                    let mut st = ui.write();
                    st.listening = false;
                    st.rms_level = 0.0;
                    st.waveform = [0.0; 16];
                    break;
                }
                Ok(ListenExit::SwitchDevice) => {
                    // Immediately re-enter the loop with the newly selected microphone!
                    continue;
                }
                Ok(ListenExit::Muted) => {
                    let mut st = ui.write();
                    st.listening = false;
                    st.rms_level = 0.0;
                    st.waveform = [0.0; 16];
                }
                Err(e) => {
                    #[cfg(target_os = "macos")]
                    {
                        quiet_mic = None;
                    }
                    tracing::error!("Always-listening mic stream error: {e:#}");
                    {
                        let mut st = ui.write();
                        st.listening = false;
                        st.rms_level = 0.0;
                        st.waveform = [0.0; 16];
                        st.last_error = Some(format!("Mic error: {e:#}"));
                    }
                    // If user did not mute, retry cleanly after a short backoff (e.g. USB mic reconnect)
                    if listening_flag.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
            continue;
        }

        // Idle / muted: block on commands with 0% CPU usage; if `idle_unload_secs > 0` and
        // the STT model is still loaded in RAM, wake once when the timeout expires to free it!
        let cmd_res = if cfg.idle_unload_secs > 0 && engine.is_some() {
            let limit = Duration::from_secs(cfg.idle_unload_secs);
            let remaining = limit.saturating_sub(idle_since.elapsed());
            if remaining.is_zero() {
                Err(mpsc::RecvTimeoutError::Timeout)
            } else {
                cmd_rx.recv_timeout(remaining)
            }
        } else {
            cmd_rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };

        match cmd_res {
            Ok(VoiceCmd::Reload(cfg)) => return Some(cfg),
            Ok(VoiceCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if engine.take().is_some() {
                    vad = None;
                    unloaded_for_idle = true;
                    tracing::info!(
                        "Unloaded local STT model after {}s of inactivity to save RAM (will reload on shortcut)",
                        cfg.idle_unload_secs
                    );
                    let mut st = ui.write();
                    st.ready = true;
                    st.unloaded_idle = true;
                    st.reloading = false;
                    st.backend_label = if active_backend_label.is_empty() {
                        "Standby (model unloaded to save RAM)".into()
                    } else {
                        format!("{} · Standby (unloaded)", active_backend_label)
                    };
                }
            }
            Ok(VoiceCmd::StartListening) => {
                if engine.is_some() || (unloaded_for_idle && cfg.enabled) {
                    listening_flag.store(true, Ordering::SeqCst);
                } else {
                    listening_flag.store(false, Ordering::SeqCst);
                }
            }
            Ok(VoiceCmd::SetDevice(dev)) => {
                selected_device = dev;
            }
            Ok(VoiceCmd::StopListening) => {
                idle_since = Instant::now();
                listening_flag.store(false, Ordering::SeqCst);
                let mut st = ui.write();
                st.listening = false;
                st.rms_level = 0.0;
                st.waveform = [0.0; 16];
            }
        }
    }
    None
}

/// Sets up the microphone that leaves out the Mac's own sound. Without it the plain one is used.
#[cfg(target_os = "macos")]
fn prepare_quiet_mic(mic: &mut Option<crate::echo::QuietMic>, name: &str) {
    if mic.as_ref().is_none_or(|m| !m.fits(name)) {
        *mic = None;
        *mic = crate::echo::QuietMic::new(name)
            .inspect_err(|e| tracing::warn!("The Mac's own sound can't be left out of the microphone: {e:#}"))
            .ok();
    }
}

enum ListenExit {
    Reload(VoiceConfig),
    Muted,
    SwitchDevice,
    Shutdown,
}

/// Always use Windows WASAPI's native `default_input_config()` (e.g. 44.1 kHz or 48 kHz)
/// and resample cleanly with `Resampler16k`. Never override rate/channels on WASAPI shared mode!
fn open_default_input_config(
    device: &cpal::Device,
) -> Result<(cpal::StreamConfig, cpal::SampleFormat)> {
    let def = device.default_input_config()?;
    let fmt = def.sample_format();
    Ok((def.into(), fmt))
}

fn build_resampled_input_stream(
    device: &cpal::Device,
    stream_cfg: &cpal::StreamConfig,
    sample_fmt: cpal::SampleFormat,
    pcm_tx: mpsc::SyncSender<Vec<f32>>,
) -> Result<cpal::Stream> {
    let src_rate = stream_cfg.sample_rate.0;
    let channels = stream_cfg.channels as usize;
    let err_fn = |err| tracing::warn!("cpal audio input error: {err}");

    let stream = match sample_fmt {
        cpal::SampleFormat::F32 => {
            let mut resampler = Resampler16k::new(src_rate, channels);
            device.build_input_stream(
                stream_cfg,
                move |data: &[f32], _| {
                    let mono16 = resampler.push_interleaved(data);
                    if !mono16.is_empty() {
                        let _ = pcm_tx.try_send(mono16);
                    }
                },
                err_fn,
                None,
            )?
        }
        cpal::SampleFormat::I16 => {
            let mut resampler = Resampler16k::new(src_rate, channels);
            device.build_input_stream(
                stream_cfg,
                move |data: &[i16], _| {
                    let f32s: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                    let mono16 = resampler.push_interleaved(&f32s);
                    if !mono16.is_empty() {
                        let _ = pcm_tx.try_send(mono16);
                    }
                },
                err_fn,
                None,
            )?
        }
        cpal::SampleFormat::U16 => {
            let mut resampler = Resampler16k::new(src_rate, channels);
            device.build_input_stream(
                stream_cfg,
                move |data: &[u16], _| {
                    let f32s: Vec<f32> = data
                        .iter()
                        .map(|&s| (s as f32 - 32768.0) / 32768.0)
                        .collect();
                    let mono16 = resampler.push_interleaved(&f32s);
                    if !mono16.is_empty() {
                        let _ = pcm_tx.try_send(mono16);
                    }
                },
                err_fn,
                None,
            )?
        }
        other => return Err(anyhow!("unsupported mic sample format {:?}", other)),
    };
    Ok(stream)
}

/// Starts the microphone as it is, with whatever it hears.
fn start_plain_mic(device: &cpal::Device, dev_name: &str) -> Result<(cpal::Stream, mpsc::Receiver<Vec<f32>>)> {
    let (stream_cfg, sample_fmt) = open_default_input_config(device)?;
    let src_rate = stream_cfg.sample_rate.0;
    let channels = stream_cfg.channels as usize;

    tracing::info!(
        "Always-listening mic started: {} ({}Hz, {}ch, {:?})",
        dev_name,
        src_rate,
        channels,
        sample_fmt
    );
    // Audio arrives in chunks of about 10 ms and is dropped once this is full. Qwen3 can take seconds
    // to decode a long window on a slow CPU, so keep about 10 s.
    let (pcm_tx, pcm_rx) = mpsc::sync_channel::<Vec<f32>>(1024);
    let stream = build_resampled_input_stream(device, &stream_cfg, sample_fmt, pcm_tx)?;
    stream.play()?;
    Ok((stream, pcm_rx))
}

/// Runs ONE continuous always-listening mic session across unlimited utterances until muted, device-switched, or shutdown.
#[allow(clippy::too_many_arguments)]
fn run_continuous_listening(
    stt: &mut TranscribeEngine,
    steerer: &mut IncrementalWordSteerer,
    vad: &mut VadEngine,
    hub: &SteeringHub,
    ui: &Arc<RwLock<VoiceUiState>>,
    listening_flag: &Arc<AtomicBool>,
    confirm_intercept: &Arc<AtomicBool>,
    confirm_transcript: &Arc<RwLock<String>>,
    cmd_rx: &mpsc::Receiver<VoiceCmd>,
    selected_device: &mut Option<String>,
    contextual_correction: bool,
    corrector: &ContextSpeechCorrector,
    speaker_verifier: &SpeakerVerifier,
    speech_guard: &SpeechFeedbackGuard,
    coalescer: &mut UtteranceCoalescer,
    coalesce_clock: Instant,
    agent_running: &Arc<AtomicBool>,
    #[cfg(target_os = "macos")] quiet_mic: &mut Option<crate::echo::QuietMic>,
) -> Result<ListenExit> {
    let device = select_input_device(selected_device.as_deref())?;
    let dev_name = device.name().unwrap_or_else(|_| "Default Mic".into());
    #[cfg(target_os = "macos")]
    let quiet = {
        prepare_quiet_mic(quiet_mic, &dev_name);
        quiet_mic.as_mut().map(|mic| mic.listen()).transpose()?
    };
    #[cfg(target_os = "macos")]
    let plain = if quiet.is_none() { Some(start_plain_mic(&device, &dev_name)?) } else { None };
    #[cfg(not(target_os = "macos"))]
    let plain = Some(start_plain_mic(&device, &dev_name)?);
    let pcm_rx = plain.as_ref().map(|(_, rx)| rx);
    #[cfg(target_os = "macos")]
    let pcm_rx = quiet.as_ref().map(|mic| mic.audio()).or(pcm_rx);
    let pcm_rx = pcm_rx.ok_or_else(|| anyhow!("no microphone started"))?;
    ui.write().mic_name = dev_name;

    let mut acc: Vec<f32> = Vec::with_capacity(4096);
    // Ephemeral timestamped ring buffer (~1.5s) replays only unconsumed frames across barge-in boundaries
    let mut ring = AudioRingBuffer::new(48);
    let mut utterance_pcm: Vec<f32> = Vec::with_capacity(16_000);
    let session_clock = Instant::now();
    let session = crate::steerer::next_session();
    let mut utterance = session;
    let mut utterance_onset_ms: Option<u64> = None;
    let mut last_voiced_ms: Option<u64> = None;
    let mut session_samples_16k: u64 = 0;
    let mut speech_epoch = hub.cancel_epoch();
    let mut stream_active = false;
    let mut last_partial = String::new();
    let mut speech_frames = 0usize;
    let mut quiet_frames = 0usize;
    let mut endpoint_gate = EndpointGate::new();
    let mut exit_reason = ListenExit::Muted;
    let silence_limit = vad.silence_limit_frames();
    let fuzzy_names = stt.allows_fuzzy_names();
    let mut missed = 0;
    #[cfg(target_os = "macos")]
    let mut output_checked = Instant::now();

    while listening_flag.load(Ordering::SeqCst) {
        let mut switch_now = false;
        while let Ok(c) = cmd_rx.try_recv() {
            match c {
                VoiceCmd::Reload(cfg) => return Ok(ListenExit::Reload(cfg)),
                VoiceCmd::Shutdown => {
                    exit_reason = ListenExit::Shutdown;
                    listening_flag.store(false, Ordering::SeqCst);
                }
                VoiceCmd::StopListening => {
                    exit_reason = ListenExit::Muted;
                    listening_flag.store(false, Ordering::SeqCst);
                }
                VoiceCmd::SetDevice(dev) => {
                    *selected_device = dev;
                    exit_reason = ListenExit::SwitchDevice;
                    switch_now = true;
                }
                VoiceCmd::StartListening => {}
            }
        }
        if switch_now || !listening_flag.load(Ordering::SeqCst) {
            break;
        }

        #[cfg(target_os = "macos")]
        if let Some(mic) = &quiet {
            if !stream_active && output_checked.elapsed() >= Duration::from_secs(1) {
                output_checked = Instant::now();
                if !mic.output_unchanged() {
                    exit_reason = ListenExit::SwitchDevice;
                    break;
                }
            }
        }

        let chunk = match pcm_rx.recv_timeout(Duration::from_millis(35)) {
            Ok(c) => {
                missed = 0;
                c
            }
            // Sound arrives even in a silent room, so a long gap means the microphone is gone.
            Err(mpsc::RecvTimeoutError::Timeout) if cfg!(target_os = "macos") && missed >= 100 => {
                return Err(anyhow!("the microphone stopped sending sound"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                missed += 1;
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        acc.extend_from_slice(&chunk);
        while acc.len() >= 512 {
            let frame: Vec<f32> = acc.drain(..512).collect();
            session_samples_16k = session_samples_16k.saturating_add(512);
            let (voiced, rms, _prob, ended) = vad.process(&frame);
            let now_ms = session_clock.elapsed().as_millis() as u64;
            if voiced {
                last_voiced_ms = Some(now_ms);
            }
            let frame_seq = ring.push(now_ms, rms, voiced, frame.clone());

            {
                let mut st = ui.write();
                st.rms_level = rms;
                st.waveform.rotate_left(1);
                st.waveform[15] = (rms * 32.0).clamp(0.06, 1.0);
            }

            if !stream_active {
                if voiced {
                    // Cancel any active spoken feedback immediately on user barge-in!
                    speech_guard.cancel_on_barge_in();
                    stt.begin_stream()?;
                    stream_active = true;
                    utterance = crate::steerer::next_session();
                    utterance_onset_ms = Some(now_ms);
                    last_voiced_ms = Some(now_ms);
                    utterance_pcm.clear();
                    speech_epoch = hub.cancel_epoch();
                    steerer.reset();
                    last_partial.clear();
                    speech_frames = 0;
                    quiet_frames = 0;
                    endpoint_gate.reset();

                    // Replay ONLY unconsumed ring frames (up to 14 frames / ~448ms) so opening
                    // interruption syllables ("no, Ahmed") are never clipped or double-fed!
                    let lead = ring.take_unconsumed_pcm(14);
                    if !lead.is_empty() {
                        if utterance_pcm.len() < 48_000 {
                            utterance_pcm.extend_from_slice(&lead);
                        }
                        let _ = stt.feed_voiced(&lead, true);
                        // Current frame was included in `lead`, skip feeding it twice!
                        speech_frames += 1;
                        quiet_frames = 0;
                        continue;
                    }
                } else {
                    continue;
                }
            }

            speech_frames += 1;
            if voiced {
                quiet_frames = 0;
            } else {
                quiet_frames += 1;
            }
            ring.mark_consumed(frame_seq);
            if voiced && utterance_pcm.len() < 48_000 {
                utterance_pcm.extend_from_slice(&frame);
            }

            // Feed clean un-distorted 16kHz PCM directly to local STT (Moonshine's CMVN frontend
            // and Nemotron's log-mel frontend handle low-RMS mics cleanly without pumping AGC).
            if let Ok(text) = stt.feed_voiced(&frame, voiced) {
                // D4.1 §2: Preserve trailing decoder boundary information BEFORE trimming!
                let had_trailing_ws = text.ends_with(char::is_whitespace);
                let trimmed = text.trim();
                if !trimmed.is_empty() && trimmed != last_partial {
                    last_partial = trimmed.to_string();
                    ui.write().partial_transcript = last_partial.clone();

                    // While the confirmation card is waiting for a spoken Yes/No, route speech
                    // exclusively to the confirm prompt without launching a separate agent task.
                    if confirm_intercept.load(Ordering::Relaxed) {
                        *confirm_transcript.write() = last_partial.clone();
                    } else if is_cancel_command(&last_partial) {
                        tracing::info!("Voice cancel keyword detected: {:?}", last_partial);
                        hub.request_cancel();
                        coalescer.clear();
                    } else if speech_guard.is_likely_self_echo(&last_partial, false) {
                        // Ignore our own spoken playback echo
                    } else if speech_epoch != hub.cancel_epoch() {
                        // Discard the rest of an utterance interrupted by Stop.
                    } else if !agent_running.load(Ordering::Relaxed) {
                        // Final-utterance gate: no run is active, so the live transcript stays
                        // display-only (`partial_transcript` above) and cannot start a run until
                        // the utterance is flushed by VAD silence or the voice key release.
                    } else {
                        let corrected_out = if contextual_correction {
                            corrector.correct_with(&last_partial, fuzzy_names)
                        } else {
                            crate::corrector::CorrectionOutcome {
                                raw_transcript: last_partial.clone(),
                                corrected: last_partial.clone(),
                                applied_replacements: Vec::new(),
                            }
                        };
                        let steerer_input = if had_trailing_ws
                            && !corrected_out.corrected.ends_with(char::is_whitespace)
                        {
                            format!("{} ", corrected_out.corrected)
                        } else {
                            corrected_out.corrected.clone()
                        };
                        if partial_may_steer(true, &steerer_input) {
                            loop {
                                let (decision, signal) =
                                    steerer.on_partial_adaptive(&steerer_input, false);
                                match decision {
                                    SteerDecision::Stop { .. } => {
                                        hub.request_cancel();
                                        coalescer.clear();
                                        break;
                                    }
                                    SteerDecision::Hold { raw } => {
                                        hub.set_paused(true);
                                        let mut ev = SteerEvent::voice_partial(raw.clone(), raw, 1)
                                            .in_session(session)
                                            .in_utterance(utterance)
                                            .with_revision(steerer.revision())
                                            .with_intent_generation(hub.intent_generation())
                                            .with_audio_sample_offset(session_samples_16k)
                                            .with_signal(SteerSignal::Hold)
                                            .with_raw_transcript(corrected_out.raw_transcript.clone());
                                        if let Some(onset) = utterance_onset_ms {
                                            ev = ev.with_speech_onset_ms(onset);
                                        }
                                        if let Some(lv) = last_voiced_ms {
                                            ev = ev.with_last_voiced_ms(lv);
                                        }
                                        hub.send(ev);
                                        break;
                                    }
                                    SteerDecision::PrepareSession { raw } => {
                                        let mut ev = SteerEvent::prepare_session(raw)
                                            .in_session(session)
                                            .in_utterance(utterance)
                                            .with_audio_sample_offset(session_samples_16k);
                                        if let Some(onset) = utterance_onset_ms {
                                            ev = ev.with_speech_onset_ms(onset);
                                        }
                                        hub.send(ev);
                                        break;
                                    }
                                    SteerDecision::EmitPartial {
                                        full,
                                        delta,
                                        word_count,
                                        ..
                                    } => {
                                        tracing::info!(
                                            "Voice steer ({} words, {:?}, rev={}): full={:?} delta={:?}",
                                            word_count,
                                            signal,
                                            steerer.revision(),
                                            full,
                                            delta
                                        );
                                        let mut ev = SteerEvent::voice_partial(full, delta, word_count)
                                            .in_session(session)
                                            .in_utterance(utterance)
                                            .with_revision(steerer.revision())
                                            .with_intent_generation(hub.intent_generation())
                                            .with_prefix_tail(
                                                steerer.stable_prefix(),
                                                steerer.provisional_tail(),
                                            )
                                            .with_audio_sample_offset(session_samples_16k)
                                            .with_signal(signal)
                                            .with_raw_transcript(corrected_out.raw_transcript.clone());
                                        if let Some(onset) = utterance_onset_ms {
                                            ev = ev.with_speech_onset_ms(onset);
                                        }
                                        if let Some(lv) = last_voiced_ms {
                                            ev = ev.with_last_voiced_ms(lv);
                                        }
                                        hub.send(ev);
                                    }
                                    SteerDecision::None | SteerDecision::Finalize { .. } => break,
                                }
                            }
                        }
                    }
                }
            }

            // Wall-clock gaps between recognizer updates are not pauses. On a
            // loaded CPU, several voiced frames can share the same transcript.
            // A dangling transcript ("... the", "... and") gets a short grace window so a
            // breath or trailing noise does not split one sentence into two utterances.
            let over_silence = ended || quiet_frames >= silence_limit;
            let unfinished = looks_unfinished(&last_partial);
            let vad_done = endpoint_gate.should_finalize(over_silence, voiced, unfinished);
            let max_len = speech_frames >= MAX_UTTERANCE_FRAMES;
            if vad_done || max_len {
                finalize_utterance(
                    stt,
                    steerer,
                    hub,
                    ui,
                    confirm_intercept,
                    confirm_transcript,
                    contextual_correction,
                    corrector,
                    speaker_verifier,
                    speech_guard,
                    coalescer,
                    coalesce_clock,
                    session,
                    utterance,
                    session_samples_16k,
                    &utterance_pcm,
                    utterance_onset_ms,
                    last_voiced_ms,
                    &last_partial,
                    speech_epoch,
                    fuzzy_names,
                );

                // Reset ONLY this utterance and STAY ALWAYS LISTENING!
                stt.reset();
                steerer.reset();
                vad.reset_utterance();
                utterance_pcm.clear();
                utterance_onset_ms = None;
                last_voiced_ms = None;
                last_partial.clear();
                stream_active = false;
                speech_frames = 0;
                quiet_frames = 0;
                endpoint_gate.reset();
            }
        }
    }

    // StopListening / releasing the voice key can arrive mid-utterance: flush the words in
    // progress through the same finalize path as VAD silence so they still reach the hub.
    if flushes_on_stop(stream_active, &exit_reason) {
        finalize_utterance(
            stt,
            steerer,
            hub,
            ui,
            confirm_intercept,
            confirm_transcript,
            contextual_correction,
            corrector,
            speaker_verifier,
            speech_guard,
            coalescer,
            coalesce_clock,
            session,
            utterance,
            session_samples_16k,
            &utterance_pcm,
            utterance_onset_ms,
            last_voiced_ms,
            &last_partial,
            speech_epoch,
            fuzzy_names,
        );
    }

    Ok(exit_reason)
}

/// The final transcript of a flushed utterance: the recognizer's final text when it produced
/// one, otherwise the last streaming partial heard before the voice key was released.
fn flushed_utterance_text(final_text: &str, last_partial: &str) -> String {
    let final_text = final_text.trim();
    if final_text.is_empty() {
        last_partial.trim().to_string()
    } else {
        final_text.to_string()
    }
}

/// Releasing the voice key (StopListening) or switching microphones while an utterance is still
/// in progress must not drop the spoken words; only shutdown and config reloads skip the flush.
fn flushes_on_stop(stream_active: bool, exit_reason: &ListenExit) -> bool {
    stream_active && matches!(exit_reason, ListenExit::Muted | ListenExit::SwitchDevice)
}

/// What a finalized voice utterance becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FinalRoute {
    /// Immediate cancellation ("stop", "cancel", ...).
    Cancel,
    /// Commands for Rashy itself ("hide the notch", "mute", ...).
    AppCommands(Vec<rashy_core::AppCommand>),
    /// Likely ASR noise or fragment: held, never dispatched as a new run.
    Hold(UtteranceVerdict),
    /// A completed utterance ready to dispatch as a new run (possibly coalesced into the
    /// session of a rapid previous utterance).
    Dispatch {
        text: String,
        session: u64,
        merged: bool,
    },
}

/// Routes a finalized utterance: exact local commands always run, likely noise is held, and
/// rapid follow-ups merge into the previous session through the coalescer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_final_utterance(
    corrected: &str,
    is_cancel: bool,
    app_commands: Option<Vec<rashy_core::AppCommand>>,
    mean_confidence: Option<f32>,
    coalescer: &mut UtteranceCoalescer,
    session: u64,
    now_ms: u64,
) -> FinalRoute {
    if is_cancel {
        coalescer.clear();
        return FinalRoute::Cancel;
    }
    if let Some(commands) = app_commands {
        coalescer.clear();
        return FinalRoute::AppCommands(commands);
    }
    if let Some(merged) = coalescer.preview_merge(corrected, now_ms) {
        let quality = assess_utterance(&merged.text, mean_confidence);
        if quality.accepted() {
            let committed = coalescer.commit(corrected, session, now_ms);
            return FinalRoute::Dispatch {
                text: committed.text,
                session: committed.session,
                merged: committed.merged,
            };
        }
        return FinalRoute::Hold(quality.verdict);
    }
    let quality = assess_utterance(corrected, mean_confidence);
    if !quality.accepted() {
        return FinalRoute::Hold(quality.verdict);
    }
    let committed = coalescer.commit(corrected, session, now_ms);
    FinalRoute::Dispatch {
        text: committed.text,
        session: committed.session,
        merged: committed.merged,
    }
}

/// Turns the utterance in progress into its final transcript and publishes it to the hub:
/// Stop cancels, app commands run, live-steered utterances publish their final steer, and
/// every new run starts only from a completed, quality-gated utterance (rapid follow-ups
/// coalesce into the previous session instead of starting another run).
#[allow(clippy::too_many_arguments)]
fn finalize_utterance(
    stt: &mut TranscribeEngine,
    steerer: &mut IncrementalWordSteerer,
    hub: &SteeringHub,
    ui: &Arc<RwLock<VoiceUiState>>,
    confirm_intercept: &Arc<AtomicBool>,
    confirm_transcript: &Arc<RwLock<String>>,
    contextual_correction: bool,
    corrector: &ContextSpeechCorrector,
    speaker_verifier: &SpeakerVerifier,
    speech_guard: &SpeechFeedbackGuard,
    coalescer: &mut UtteranceCoalescer,
    coalesce_clock: Instant,
    session: u64,
    utterance: u64,
    session_samples_16k: u64,
    utterance_pcm: &[f32],
    utterance_onset_ms: Option<u64>,
    last_voiced_ms: Option<u64>,
    last_partial: &str,
    speech_epoch: u64,
    fuzzy_names: bool,
) {
    let final_text = stt.finalize().unwrap_or_default();
    let chosen_raw = flushed_utterance_text(&final_text, last_partial);

    if confirm_intercept.load(Ordering::Relaxed) {
        if !chosen_raw.is_empty() {
            *confirm_transcript.write() = chosen_raw.clone();
            let mut st = ui.write();
            st.last_heard = chosen_raw;
            st.partial_transcript.clear();
        } else {
            ui.write().partial_transcript.clear();
        }
        return;
    }
    if chosen_raw.is_empty() || is_filler_noise(&chosen_raw) {
        ui.write().partial_transcript.clear();
        return;
    }
    let is_stop = is_cancel_command(&chosen_raw);
    let spk = speaker_verifier.verify(utterance_pcm, is_stop);
    let echo = speech_guard.is_likely_self_echo(&chosen_raw, is_stop);
    let corr = if contextual_correction {
        corrector.correct_with(&chosen_raw, fuzzy_names)
    } else {
        crate::corrector::CorrectionOutcome {
            raw_transcript: chosen_raw.clone(),
            corrected: chosen_raw.clone(),
            applied_replacements: Vec::new(),
        }
    };
    let chosen = corr.corrected;
    tracing::info!(
        "Voice utterance finalized: {:?} (speaker={:?}, echo={})",
        chosen,
        spk,
        echo
    );
    {
        let mut st = ui.write();
        st.last_heard = chosen.clone();
        st.partial_transcript.clear();
    }
    if is_stop {
        hub.request_cancel();
        coalescer.clear();
        return;
    }
    if echo || !spk.should_accept_for_capture() {
        tracing::debug!("Ignored utterance (echo={} speaker={:?})", echo, spk);
        return;
    }
    if let Some(commands) =
        rashy_core::app_command::parse(&chosen_raw).filter(|_| !steerer.has_started())
    {
        // Before the check for a cancel, because "Stop" may be heard before "listening".
        tracing::info!("App commands: {commands:?}");
        coalescer.clear();
        hub.send_app_commands(&commands);
        return;
    }
    if speech_epoch != hub.cancel_epoch() {
        // Stop must also suppress a late confirmation after cancellation.
        return;
    }
    if steerer.has_started() {
        // Live partials of this utterance already steered the running task: emit its final
        // steer (or UtteranceEnd when the last partial matched the final verbatim).
        if let Some(fin) = steerer.finalize_utterance(&chosen) {
            // D4.1 §3: Revision was allocated BEFORE reset. Even if final text
            // equals the last emitted partial (`!fin.text_changed`), emit one
            // explicit UtteranceEnd event so pending states wake immediately without
            // scheduling duplicate work.
            let mut ev = if fin.text_changed {
                let sig = classify_speech_signal(&fin.full);
                SteerEvent::voice_final(fin.full, fin.word_count)
                    .with_revision(fin.revision)
                    .with_signal(sig)
            } else {
                SteerEvent::utterance_end(fin.full, fin.word_count, fin.revision)
            };
            ev = ev
                .in_session(session)
                .in_utterance(utterance)
                .with_intent_generation(hub.intent_generation())
                .with_audio_sample_offset(session_samples_16k)
                .with_raw_transcript(corr.raw_transcript);
            if let Some(onset) = utterance_onset_ms {
                ev = ev.with_speech_onset_ms(onset);
            }
            if let Some(lv) = last_voiced_ms {
                ev = ev.with_last_voiced_ms(lv);
            }
            hub.send(ev);
        }
        return;
    }
    // A new run always starts from the finalized, quality-gated utterance. Rapid follow-ups
    // within the coalescing window merge into the session that was just dispatched.
    let now_ms = coalesce_clock.elapsed().as_millis() as u64;
    match route_final_utterance(&chosen, false, None, None, coalescer, session, now_ms) {
        FinalRoute::Hold(verdict) => {
            steerer.reset();
            tracing::info!(
                "Voice utterance held by quality gate ({:?}): {:?}",
                verdict,
                chosen
            );
        }
        FinalRoute::Dispatch {
            text,
            session: dispatch_session,
            merged,
        } => {
            let fin = steerer.finalize_utterance(&text);
            let words = fin
                .as_ref()
                .map(|f| f.word_count)
                .unwrap_or_else(|| text.split_whitespace().count());
            let revision = fin.as_ref().map(|f| f.revision).unwrap_or(1);
            if merged {
                tracing::info!(
                    "Voice follow-up coalesced into session {}: {:?}",
                    dispatch_session,
                    text
                );
            }
            let sig = classify_speech_signal(&text);
            let mut ev = SteerEvent::voice_final(text, words)
                .with_revision(revision)
                .with_signal(sig);
            ev = ev
                .in_session(dispatch_session)
                .in_utterance(utterance)
                .with_intent_generation(hub.intent_generation())
                .with_audio_sample_offset(session_samples_16k)
                .with_raw_transcript(corr.raw_transcript);
            if let Some(onset) = utterance_onset_ms {
                ev = ev.with_speech_onset_ms(onset);
            }
            if let Some(lv) = last_voiced_ms {
                ev = ev.with_last_voiced_ms(lv);
            }
            hub.send(ev);
        }
        FinalRoute::Cancel | FinalRoute::AppCommands(_) => {}
    }
}

fn is_cancel_command(text: &str) -> bool {
    let clean: String = text
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .trim()
        .to_ascii_lowercase();
    let clean = rashy_core::russian::command(&clean)
        .or_else(|| rashy_core::arabic::command(&clean))
        .or_else(|| rashy_core::indonesian::command(text).map(Into::into))
        .unwrap_or(clean);
    let mut command = clean.as_str();
    while let Some(rest) = ["okay ", "ok ", "hey ", "no ", "wait ", "please ", "just "].iter().find_map(|p| command.strip_prefix(p)) {
        command = rest.trim_start();
    }
    let command = command.strip_suffix(" please").unwrap_or(command);
    matches!(command, "stop" | "cancel" | "abort" | "stop now" | "cancel that" | "stop it" | "stop that" | "stop this"
        | "stop stop" | "stop stop stop" | "stop drawing" | "stop typing" | "stop clicking" | "cancel it" | "cancel this")
}

#[test]
fn natural_stop_phrases_cancel_but_other_uses_of_stop_do_not() {
    for text in ["Stop.", "Okay, stop.", "No, wait, stop it!", "Stop please", "stop drawing"] {
        assert!(is_cancel_command(text), "{text}");
    }
    for text in ["Stop the music", "Don't stop", "Open the bus stop page", "Okay"] {
        assert!(!is_cancel_command(text), "{text}");
    }
}

#[test]
fn indonesian_stop_words_cancel_but_requests_that_contain_them_do_not() {
    for text in ["Berhenti.", "Berhenti, berhenti!", "Oke, stop dulu.", "Tolong hentikan", "Batal."] {
        assert!(is_cancel_command(text), "{text}");
    }
    for text in ["Jangan berhenti", "Jangan tutup jendela", "Batalkan", "Batalkan pesanan ini", "Berhenti berlangganan", "Tunggu"] {
        assert!(!is_cancel_command(text), "{text}");
    }
}

#[cfg(test)]
fn same_transcript(a: &str, b: &str) -> bool {
    let normalized = |s: &str| s.trim().trim_end_matches(['.', '?', '!', ',']).to_lowercase();
    normalized(a) == normalized(b)
}

#[test]
fn confirmation_and_stray_speech_do_not_redirect_a_command() {
    assert!(same_transcript("Like this video.", "like this video"));
    assert!(!same_transcript("play this video", "pause this video"));
    assert!(is_filler_noise("I."));
    assert!(is_filler_noise("Uh, can you"));
    assert!(is_filler_noise("And you know"));
    assert!(!is_filler_noise("Pause."));
    assert!(!is_filler_noise("Open Google Docs"));
    assert!(is_filler_noise("Ну, эм"));
    assert!(!is_filler_noise("Да."));
    assert!(is_cancel_command("Стоп.") && is_cancel_command("Отмена."));
    // The start of "отмени последнее действие" must not cancel the run.
    assert!(!is_cancel_command("Отмени.") && !is_cancel_command("Отмени последнее действие"));
}

fn is_filler_noise(text: &str) -> bool {
    !crate::steerer::has_actionable_text(text)
}

#[test]
fn final_utterance_gate_holds_noise_and_routes_only_completed_commands() {
    let mut coalescer = UtteranceCoalescer::new();
    // Stop cancels immediately and clears any pending coalescing state.
    assert_eq!(
        route_final_utterance("Open YouTube", true, None, None, &mut coalescer, 1, 0),
        FinalRoute::Cancel
    );
    assert!(coalescer.last_text().is_none());
    // App commands are exact and never coalesced into a model run.
    let cmds = rashy_core::app_command::parse("Hide the notch").unwrap();
    assert_eq!(
        route_final_utterance("Hide the notch", false, Some(cmds.clone()), None, &mut coalescer, 2, 100),
        FinalRoute::AppCommands(cmds)
    );
    assert!(coalescer.last_text().is_none());
    // Noisy ASR from the real trace is held instead of becoming a run.
    for noise in [
        "Okay, from the",
        "Hello, hello.",
        "Welcome to the",
        "This is what's happening to all of you.",
        "Stay from WhatsApp and me.",
    ] {
        let route = route_final_utterance(noise, false, None, None, &mut coalescer, 3, 200);
        assert!(matches!(route, FinalRoute::Hold(_)), "{noise} -> {route:?}");
    }
    assert!(coalescer.last_text().is_none());
    // A completed command is dispatched as a new run in its own session.
    assert_eq!(
        route_final_utterance("Open WhatsApp", false, None, None, &mut coalescer, 4, 1_000),
        FinalRoute::Dispatch { text: "Open WhatsApp".into(), session: 4, merged: false }
    );
    // Exact commands pass even with low recognizer confidence.
    assert_eq!(
        route_final_utterance("Mute", false, None, Some(0.10), &mut coalescer, 5, 5_000),
        FinalRoute::Dispatch { text: "Mute".into(), session: 5, merged: false }
    );
    // A longer command with low confidence is held.
    let low = route_final_utterance(
        "Minimize the YouTube screen and make it left-side down.",
        false,
        None,
        Some(0.15),
        &mut coalescer,
        6,
        5_100,
    );
    assert_eq!(low, FinalRoute::Hold(UtteranceVerdict::LowConfidence));
}

#[test]
fn rapid_follow_up_merges_into_previous_session_through_final_route() {
    let mut coalescer = UtteranceCoalescer::new();
    let first = route_final_utterance("Open YouTube", false, None, None, &mut coalescer, 10, 0);
    assert_eq!(first, FinalRoute::Dispatch { text: "Open YouTube".into(), session: 10, merged: false });
    let follow = route_final_utterance("and search for lofi", false, None, None, &mut coalescer, 11, 400);
    assert_eq!(
        follow,
        FinalRoute::Dispatch { text: "Open YouTube and search for lofi".into(), session: 10, merged: true }
    );
    // Beyond the coalescing window the next utterance is its own run.
    let later = route_final_utterance(
        "Open Telegram",
        false,
        None,
        None,
        &mut coalescer,
        12,
        400 + crate::steerer::COALESCE_WINDOW_MS + 1,
    );
    assert_eq!(later, FinalRoute::Dispatch { text: "Open Telegram".into(), session: 12, merged: false });
    // A noise follow-up inside the window is held and does not overwrite the pending goal.
    let mut c2 = UtteranceCoalescer::new();
    route_final_utterance("Play some tamil songs on youtube", false, None, None, &mut c2, 20, 0);
    let noise = route_final_utterance("Hello, hello.", false, None, None, &mut c2, 21, 300);
    assert_eq!(noise, FinalRoute::Hold(UtteranceVerdict::NoCommandCue));
    assert_eq!(c2.last_text(), Some("Play some tamil songs on youtube"));
}

#[test]
fn partial_steers_only_fire_for_a_running_task_with_a_command_cue() {
    // While idle no partial may steer or start a run.
    assert!(!partial_may_steer(false, "Open YouTube and"));
    // Running task: command-cue partials and control signals steer, chatter does not.
    assert!(partial_may_steer(true, "Minimize the you"));
    assert!(partial_may_steer(true, "click full screen it is"));
    assert!(partial_may_steer(true, "Stop"));
    assert!(partial_may_steer(true, "Wait, pause it"));
    assert!(partial_may_steer(true, "Uh, can you"));
    assert!(!partial_may_steer(true, "Stay from WhatsApp and me."));
    assert!(!partial_may_steer(true, "This is what's happening to all of you."));
}

#[test]
fn endpoint_gate_gives_unfinished_phrases_a_grace_window() {
    let mut gate = EndpointGate::new();
    // Before the silence limit nothing finalizes.
    assert!(!gate.should_finalize(false, false, true));
    // Complete utterance finalizes as soon as the silence limit hits.
    assert!(gate.should_finalize(true, false, false));
    // Unfinished phrase gets exactly ENDPOINT_GRACE_FRAMES extra frames.
    for i in 0..ENDPOINT_GRACE_FRAMES {
        assert!(!gate.should_finalize(true, false, true), "grace frame {i}");
    }
    assert!(gate.should_finalize(true, false, true));
    // Speech resuming during grace cancels the finalize and keeps one utterance.
    for _ in 0..4 {
        assert!(!gate.should_finalize(true, false, true));
    }
    assert!(!gate.should_finalize(false, true, true)); // voiced frame resumes speech
    assert!(!gate.should_finalize(false, false, true)); // silence before the limit
    assert!(gate.should_finalize(true, false, false));
}

#[test]
fn endpoint_silence_config_is_clamped_to_the_sane_window() {
    assert_eq!(effective_endpoint_silence_ms(380), MIN_ENDPOINT_SILENCE_MS);
    assert_eq!(effective_endpoint_silence_ms(MIN_ENDPOINT_SILENCE_MS), MIN_ENDPOINT_SILENCE_MS);
    assert_eq!(effective_endpoint_silence_ms(780), 780);
    assert_eq!(effective_endpoint_silence_ms(5_000), MAX_ENDPOINT_SILENCE_MS);
    assert_eq!(AUDIO_FRAME_MS, 32);
}

#[test]
fn flushing_on_stop_uses_the_final_text_or_the_last_partial() {
    assert_eq!(flushed_utterance_text("Open YouTube.", "open youtube"), "Open YouTube.");
    assert_eq!(flushed_utterance_text("", "  open youtube and search for music  "), "open youtube and search for music");
    assert_eq!(flushed_utterance_text("   ", "open calculator"), "open calculator");
    assert_eq!(flushed_utterance_text("", "  "), "");
}

#[test]
fn stop_listening_flushes_an_utterance_in_progress() {
    // Releasing the voice key (Muted) or switching mics flushes; shutdown and reload do not.
    assert!(flushes_on_stop(true, &ListenExit::Muted));
    assert!(flushes_on_stop(true, &ListenExit::SwitchDevice));
    assert!(!flushes_on_stop(false, &ListenExit::Muted));
    assert!(!flushes_on_stop(true, &ListenExit::Shutdown));
    assert!(!flushes_on_stop(true, &ListenExit::Reload(VoiceConfig::default())));
}

#[test]
fn releasing_mid_utterance_finalizes_the_spoken_words() {
    // Simulates the StopListening flush path without audio: the partial already steered three
    // words, and the flush produces the final transcript as a user-intent `voice_final` event.
    let mut steerer = IncrementalWordSteerer::new(3);
    let (decision, _) = steerer.on_partial_adaptive("open youtube and ", false);
    assert!(matches!(decision, SteerDecision::EmitPartial { .. }));
    let text = flushed_utterance_text("", "open youtube and go to mrbeast");
    let fin = steerer.finalize_utterance(&text).expect("flushed final utterance");
    assert_eq!(fin.full, "open youtube and go to mrbeast");
    assert_eq!(fin.delta.as_deref(), Some("go to mrbeast"));
    assert!(fin.text_changed);
    let ev = SteerEvent::voice_final(fin.full.clone(), fin.word_count)
        .with_revision(fin.revision)
        .with_signal(classify_speech_signal(&fin.full));
    assert!(ev.is_user_intent());
    assert_eq!(ev.text, "open youtube and go to mrbeast");
}

/// Live diagnostic probe for `rashy test-mic`: opens default WASAPI input, records `duration_ms`,
/// resamples to 16 kHz, and reports device info, sample count, ambient/peak RMS, and Silero neural VAD probabilities.
/// Asks macOS for microphone access by briefly opening the default input stream.
/// The system prompt appears on the first call; returns whether access was already granted.
#[cfg(target_os = "macos")]
pub fn request_microphone_access() -> bool {
    if crate::echo::microphone_allowed() {
        return true;
    }
    std::thread::spawn(|| {
        let result = (|| -> Result<()> {
            let host = cpal::default_host();
            let device = host
                .default_input_device()
                .ok_or_else(|| anyhow!("no default microphone found"))?;
            let (stream_cfg, sample_fmt) = open_default_input_config(&device)?;
            let (pcm_tx, _pcm_rx) = mpsc::sync_channel::<Vec<f32>>(64);
            let stream = build_resampled_input_stream(&device, &stream_cfg, sample_fmt, pcm_tx)?;
            stream.play()?;
            std::thread::sleep(Duration::from_millis(900));
            Ok(())
        })();
        if let Err(e) = result {
            tracing::warn!("Microphone permission request failed: {e:#}");
        }
    });
    false
}

pub fn probe_microphone(duration_ms: u64) -> Result<String> {
    let cfg = rashy_core::VoiceConfig::default();
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow!("no default microphone found"))?;
    let dev_name = device.name().unwrap_or_else(|_| "Default Mic".into());
    let (stream_cfg, sample_fmt) = open_default_input_config(&device)?;
    let (pcm_tx, pcm_rx) = mpsc::sync_channel::<Vec<f32>>(256);
    let stream = build_resampled_input_stream(&device, &stream_cfg, sample_fmt, pcm_tx)?;
    stream.play()?;

    let mut vad = VadEngine::load_or_fallback(Path::new(&cfg.vad_model_path), 512, 32);
    let mut acc = Vec::new();
    let mut total_samples = 0usize;
    let mut peak_rms = 0.0f32;
    let mut min_rms = f32::MAX;
    let mut peak_prob = 0.0f32;
    let mut voiced_frames = 0usize;
    let mut total_frames = 0usize;
    let started = Instant::now();
    let target = Duration::from_millis(duration_ms.max(300));

    while started.elapsed() < target {
        if let Ok(chunk) = pcm_rx.recv_timeout(Duration::from_millis(40)) {
            total_samples += chunk.len();
            acc.extend_from_slice(&chunk);
            while acc.len() >= 512 {
                let frame: Vec<f32> = acc.drain(..512).collect();
                let (voiced, rms, prob, _) = vad.process(&frame);
                peak_rms = peak_rms.max(rms);
                min_rms = min_rms.min(rms);
                peak_prob = peak_prob.max(prob);
                if voiced {
                    voiced_frames += 1;
                }
                total_frames += 1;
            }
        }
    }
    drop(stream);

    Ok(format!(
        "Device: {} | Native: {}Hz {}ch {:?} | VAD: {} | 16kHz samples: {} ({} frames) | min_rms={:.5} peak_rms={:.5} | peak_speech_prob={:.3} | voiced_frames={}/{}",
        dev_name,
        stream_cfg.sample_rate.0,
        stream_cfg.channels,
        sample_fmt,
        vad.label(),
        total_samples,
        total_frames,
        if min_rms == f32::MAX { 0.0 } else { min_rms },
        peak_rms,
        peak_prob,
        voiced_frames,
        total_frames
    ))
}
