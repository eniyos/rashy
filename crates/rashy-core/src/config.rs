use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Antigravity,
    Codex,
    Claude,
    Cursor,
    OpenCode,
    Grok,
    Kiro,
    Pi,
    OpenAiByok,
    AnthropicByok,
    GeminiByok,
}

impl ProviderKind {
    pub fn all_byos() -> &'static [ProviderKind] {
        &[
            ProviderKind::Antigravity,
            ProviderKind::Codex,
            ProviderKind::Claude,
            ProviderKind::Cursor,
            ProviderKind::OpenCode,
            ProviderKind::Grok,
            ProviderKind::Kiro,
            ProviderKind::Pi,
        ]
    }

    pub fn all() -> &'static [ProviderKind] {
        &[
            ProviderKind::Antigravity,
            ProviderKind::Codex,
            ProviderKind::Claude,
            ProviderKind::Cursor,
            ProviderKind::OpenCode,
            ProviderKind::Grok,
            ProviderKind::Kiro,
            ProviderKind::Pi,
            ProviderKind::OpenAiByok,
            ProviderKind::AnthropicByok,
            ProviderKind::GeminiByok,
        ]
    }

    pub fn id(&self) -> &'static str {
        match self {
            ProviderKind::Antigravity => "antigravity",
            ProviderKind::Codex => "codex",
            ProviderKind::Claude => "claude",
            ProviderKind::Cursor => "cursor",
            ProviderKind::OpenCode => "opencode",
            ProviderKind::Grok => "grok",
            ProviderKind::Kiro => "kiro",
            ProviderKind::Pi => "pi",
            ProviderKind::OpenAiByok => "openai-byok",
            ProviderKind::AnthropicByok => "anthropic-byok",
            ProviderKind::GeminiByok => "gemini-byok",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            ProviderKind::Antigravity => "Antigravity (Gemini)",
            ProviderKind::Codex => "ChatGPT / Codex",
            ProviderKind::Claude => "Claude Code",
            ProviderKind::Cursor => "Cursor",
            ProviderKind::OpenCode => "OpenCode",
            ProviderKind::Grok => "Grok",
            ProviderKind::Kiro => "Kiro",
            ProviderKind::Pi => "Pi",
            ProviderKind::OpenAiByok => "OpenAI (BYOK)",
            ProviderKind::AnthropicByok => "Anthropic (BYOK)",
            ProviderKind::GeminiByok => "Gemini (BYOK)",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            ProviderKind::Antigravity => "Antigravity",
            ProviderKind::Codex => "Codex",
            ProviderKind::Claude => "Claude",
            ProviderKind::Cursor => "Cursor",
            ProviderKind::OpenCode => "OpenCode",
            ProviderKind::Grok => "Grok",
            ProviderKind::Kiro => "Kiro",
            ProviderKind::Pi => "Pi",
            ProviderKind::OpenAiByok => "OpenAI",
            ProviderKind::AnthropicByok => "Anthropic",
            ProviderKind::GeminiByok => "Gemini",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "antigravity" | "agy" => Some(ProviderKind::Antigravity),
            "codex" => Some(ProviderKind::Codex),
            "claude" => Some(ProviderKind::Claude),
            "cursor" => Some(ProviderKind::Cursor),
            "opencode" => Some(ProviderKind::OpenCode),
            "grok" => Some(ProviderKind::Grok),
            "kiro" => Some(ProviderKind::Kiro),
            "pi" => Some(ProviderKind::Pi),
            "openai" | "openai-byok" => Some(ProviderKind::OpenAiByok),
            "anthropic" | "anthropic-byok" => Some(ProviderKind::AnthropicByok),
            "gemini" | "gemini-byok" => Some(ProviderKind::GeminiByok),
            _ => None,
        }
    }

    pub fn is_byok(&self) -> bool {
        matches!(
            self,
            ProviderKind::OpenAiByok | ProviderKind::AnthropicByok | ProviderKind::GeminiByok
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    XHigh,
}

impl ReasoningEffort {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
            ReasoningEffort::XHigh => "xhigh",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ReasoningEffort::Low => "Low",
            ReasoningEffort::Medium => "Medium",
            ReasoningEffort::High => "High",
            ReasoningEffort::XHigh => "XHigh",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" | "minimal" => Some(ReasoningEffort::Low),
            "medium" | "med" => Some(ReasoningEffort::Medium),
            "high" => Some(ReasoningEffort::High),
            "xhigh" | "max" | "extra" => Some(ReasoningEffort::XHigh),
            _ => None,
        }
    }
}

fn default_lens_hotkey() -> String {
    "Alt+Shift+L".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyConfig {
    /// Default: "Alt+Shift+Space" (non-conflicting with Handy's Alt+Space & Ctrl+Shift+Space)
    pub toggle_notch: String,
    /// Emergency stop key (always Escape during active execution)
    pub emergency_stop: String,
    /// Hold-to-select Dive Lens visual selection hotkey (default: "Alt+Shift+L")
    #[serde(default = "default_lens_hotkey")]
    pub dive_lens: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            toggle_notch: "Alt+Shift+Space".to_string(),
            emergency_stop: "Escape".to_string(),
            dive_lens: default_lens_hotkey(),
        }
    }
}

fn default_false() -> bool {
    false
}

fn default_true() -> bool {
    true
}

fn default_speaker_threshold() -> f32 {
    0.72
}

fn default_readiness_ttl_secs() -> u64 {
    120
}

fn default_voice_idle_unload_secs() -> u64 {
    300
}

/// Notch overlay size slider bounds (percent of the base 300 pt / +28 pt design).
pub const NOTCH_SCALE_MIN_PCT: u8 = 85;
pub const NOTCH_SCALE_MAX_PCT: u8 = 125;
pub const NOTCH_SCALE_STEP_PCT: u8 = 5;

pub fn default_notch_scale_pct() -> u8 {
    100
}

/// Clamps to 85–125% and snaps to the nearest 5% step.
pub fn normalize_notch_scale_pct(pct: i32) -> u8 {
    let clamped = pct.clamp(NOTCH_SCALE_MIN_PCT as i32, NOTCH_SCALE_MAX_PCT as i32);
    let step = NOTCH_SCALE_STEP_PCT as i32;
    let snapped = NOTCH_SCALE_MIN_PCT as i32
        + ((clamped - NOTCH_SCALE_MIN_PCT as i32 + step / 2) / step) * step;
    snapped.clamp(NOTCH_SCALE_MIN_PCT as i32, NOTCH_SCALE_MAX_PCT as i32) as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceFeedbackMode {
    #[default]
    Silent,
    Brief,
    Conversational,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotchMode {
    /// Sleek single-row monotone Dynamic Island pill with expandable/hideable output drawer.
    #[default]
    Compact,
    /// Full original multi-row notch showing live speech, plan, tools, and reply.
    Detailed,
}

impl NotchMode {
    pub fn label(self) -> &'static str {
        match self {
            NotchMode::Compact => "Compact",
            NotchMode::Detailed => "Detailed",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            NotchMode::Compact => NotchMode::Detailed,
            NotchMode::Detailed => NotchMode::Compact,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub enabled: bool,
    /// Auto-start always-on mic on app launch (pressing Alt+Shift+Space always toggles always-on mic ON/OFF)
    #[serde(default = "default_false")]
    pub always_listening: bool,
    /// Preferred microphone device name (`None` = system default input device)
    #[serde(default)]
    pub input_device: Option<String>,
    pub transcribe_dll_path: String,
    pub stt_model_path: String,
    pub vad_model_path: String,
    /// Number of new words before firing an incremental mid-flight steer
    pub steer_word_stride: usize,
    pub vad_silence_ms: u64,
    pub n_threads: i32,
    pub use_vulkan: bool,
    /// Context-aware phonetic normalization for app names & visible controls (never rewrites quoted/dictated text)
    #[serde(default = "default_true")]
    pub contextual_correction: bool,
    /// Opt-in on-device speaker filtering (off by default; Stop always bypasses speaker checks)
    #[serde(default = "default_false")]
    pub speaker_filter_enabled: bool,
    /// Cosine similarity threshold for enrolled speaker verification (0.50..0.95)
    #[serde(default = "default_speaker_threshold")]
    pub speaker_threshold: f32,
    /// Optional spoken feedback mode (defaults to Silent)
    #[serde(default)]
    pub feedback_mode: VoiceFeedbackMode,
    /// Automatically unload the local STT model from RAM after this many idle seconds (0 = never unload)
    #[serde(default = "default_voice_idle_unload_secs")]
    pub idle_unload_secs: u64,
}

/// Speech library, speech model and voice detector.
#[cfg(not(windows))]
fn default_voice_paths() -> [String; 3] {
    let pack = crate::paths::local_data_root()
        .unwrap_or_default()
        .join("Rashy-Computer")
        .join("voice-0.6");
    let file = |name: &str| pack.join(name).to_string_lossy().into_owned();
    [
        file(crate::paths::TRANSCRIBE_LIB),
        find_moonshine_medium().unwrap_or_else(|| file("moonshine-streaming-medium-Q8_0.gguf")),
        file("silero_vad.onnx"),
    ]
}

/// Speech library, speech model and voice detector.
#[cfg(windows)]
fn default_voice_paths() -> [String; 3] {
        let local_app_data = std::env::var("LOCALAPPDATA")
            .unwrap_or_else(|_| r"C:\Users\rashy\AppData\Local".to_string());
        let pack = PathBuf::from(&local_app_data).join(r"Rashy-Computer\voice-0.6");
        let cohere_pack = pack.join("cohere-transcribe-2.0-nano-Q4_K_M.gguf");
        let moonshine_pack = pack.join("moonshine-streaming-medium-Q8_0.gguf");
        let legacy_model = pack.join("nemotron-3.5-asr-streaming-0.6b-Q5_K_M.gguf");
        let vad = pack.join("silero_vad.onnx");
        let dll = pack.join("transcribe.dll");
        let pack_runtime = dll.is_file() && vad.is_file() && pack.join("onnxruntime.dll").is_file();
        let installed =
            pack_runtime && (cohere_pack.is_file() || moonshine_pack.is_file() || legacy_model.is_file());
        let candidates = [
            r"C:\AppsNew\LocalJarvis\.venv\Lib\site-packages\transcribe_cpp_native\_native\transcribe.dll".to_string(),
            r"C:\AppsNew\LocalJarvis\.runtime\verify\Lib\site-packages\transcribe_cpp_native\_native\transcribe.dll".to_string(),
            format!(r"{local_app_data}\Handy\transcribe.dll"),
        ];
        let transcribe_dll_path = candidates
            .iter()
            .find(|p| std::path::Path::new(p).is_file())
            .cloned()
            .unwrap_or_else(|| candidates[2].clone());
        let stt_model_path = if let Some(cohere) = find_cohere_2_nano() {
            cohere
        } else if let Some(ms) = find_moonshine_medium() {
            ms
        } else if let Some(q8) = find_handy_q8_nemotron() {
            q8
        } else if installed && legacy_model.is_file() {
            legacy_model.to_string_lossy().into_owned()
        } else {
            cohere_pack.to_string_lossy().into_owned()
        };
        [
            if pack_runtime { dll.to_string_lossy().into_owned() } else { transcribe_dll_path },
            stt_model_path,
            if pack_runtime { vad.to_string_lossy().into_owned() } else { r"C:\AppsNew\LocalJarvis\models\silero_vad.onnx".to_string() },
        ]
}

impl Default for VoiceConfig {
    fn default() -> Self {
        let [transcribe_dll_path, stt_model_path, vad_model_path] = default_voice_paths();
        Self {
            enabled: true,
            always_listening: false,
            input_device: None,
            transcribe_dll_path,
            stt_model_path,
            vad_model_path,
            steer_word_stride: 3,
            vad_silence_ms: 780,
            n_threads: 4,
            use_vulkan: false,
            contextual_correction: true,
            speaker_filter_enabled: false,
            speaker_threshold: default_speaker_threshold(),
            feedback_mode: VoiceFeedbackMode::Silent,
            idle_unload_secs: default_voice_idle_unload_secs(),
        }
    }
}

/// Speech models offered in Settings. The configured `stt_model_path` decides which one is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeechModel {
    #[default]
    Cohere2Nano,
    Moonshine,
    GigaAm,
    Qwen3Asr,
}

impl SpeechModel {
    pub const ALL: [Self; 4] = [Self::Cohere2Nano, Self::Moonshine, Self::GigaAm, Self::Qwen3Asr];

    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
        if name.contains("cohere") {
            Self::Cohere2Nano
        } else if name.contains("gigaam") {
            Self::GigaAm
        } else if name.contains("qwen3-asr") {
            Self::Qwen3Asr
        } else if name.contains("moonshine") {
            Self::Moonshine
        } else {
            Self::Cohere2Nano
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cohere2Nano => "Cohere Transcribe 2 Nano",
            Self::Moonshine => "Moonshine Medium",
            Self::GigaAm => "GigaAM v4",
            Self::Qwen3Asr => "Qwen3-ASR",
        }
    }

    pub fn languages(self) -> &'static str {
        match self {
            Self::Cohere2Nano => "Cohere 2 (14 lang)",
            Self::Moonshine => "Moonshine (EN)",
            Self::GigaAm => "GigaAM (RU+EN)",
            Self::Qwen3Asr => "Qwen3 (ID+EN)",
        }
    }

    pub fn quant_label(self) -> &'static str {
        match self {
            Self::Cohere2Nano | Self::Qwen3Asr => "Q4_K_M",
            Self::Moonshine | Self::GigaAm => "Q8_0",
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Cohere2Nano => "cohere-transcribe-2.0-nano-Q4_K_M.gguf",
            Self::Moonshine => "moonshine-streaming-medium-Q8_0.gguf",
            Self::GigaAm => "gigaam-v4-e2e-rnnt-Q8_0.gguf",
            Self::Qwen3Asr => "Qwen3-ASR-0.6B-Q4_K_M.gguf",
        }
    }

    pub fn installed_path(self) -> Option<String> {
        match self {
            Self::Cohere2Nano => find_cohere_2_nano(),
            Self::Moonshine => find_moonshine_medium(),
            Self::GigaAm | Self::Qwen3Asr => {
                let base = crate::paths::local_data_root()?.join("Rashy-Computer");
                ["models", "voice-0.6"]
                    .iter()
                    .map(|dir| base.join(dir).join(self.file_name()))
                    .find(|p| p.is_file())
                    .map(|p| p.to_string_lossy().into_owned())
            }
        }
    }
}

pub fn find_cohere_2_nano() -> Option<String> {
    if let Some(local) = crate::paths::local_data_root() {
        let base = local.join("Rashy-Computer");
        for rel in [
            "models/cohere-transcribe-2.0-nano-Q4_K_M.gguf",
            "voice-0.6/cohere-transcribe-2.0-nano-Q4_K_M.gguf",
            "models/cohere-transcribe-2.0-nano-Q8_0.gguf",
            "voice-0.6/cohere-transcribe-2.0-nano-Q8_0.gguf",
            r"models\cohere-transcribe-2.0-nano-Q5_K_M.gguf",
            r"models\cohere-transcribe-2.0-nano-Q6_K.gguf",
        ] {
            let p = base.join(rel);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    let profile = std::env::var("USERPROFILE").ok()?;
    let snapshots = PathBuf::from(profile)
        .join(r".cache\huggingface\hub\models--handy-computer--cohere-transcribe-2.0-nano-gguf\snapshots");
    let entries = std::fs::read_dir(snapshots).ok()?;
    for entry in entries.flatten() {
        for fname in [
            "cohere-transcribe-2.0-nano-Q4_K_M.gguf",
            "cohere-transcribe-2.0-nano-Q8_0.gguf",
        ] {
            let candidate = entry.path().join(fname);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

pub fn find_moonshine_medium() -> Option<String> {
    if let Some(local) = crate::paths::local_data_root() {
        let base = local.join("Rashy-Computer");
        for (folder, file) in [
            ("models", "moonshine-streaming-medium-Q8_0.gguf"),
            ("voice-0.6", "moonshine-streaming-medium-Q8_0.gguf"),
            ("models", "moonshine-streaming-medium-F16.gguf"),
        ] {
            let p = base.join(folder).join(file);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    let snapshots = huggingface_snapshots("models--handy-computer--moonshine-streaming-medium-gguf")?;
    let entries = std::fs::read_dir(snapshots).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("moonshine-streaming-medium-Q8_0.gguf");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn huggingface_snapshots(repo: &str) -> Option<PathBuf> {
    Some(crate::paths::home_dir()?.join(".cache").join("huggingface").join("hub").join(repo).join("snapshots"))
}

pub fn moonshine_medium_installed() -> bool {
    find_moonshine_medium().is_some()
}

fn find_handy_q8_nemotron() -> Option<String> {
    let snapshots = huggingface_snapshots("models--handy-computer--nemotron-3.5-asr-streaming-0.6b-gguf")?;
    let entries = std::fs::read_dir(snapshots).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

/// Fast-step model measured fastest on the default OpenAI-BYOK endpoint (`api.gmi-serving.com`,
/// RASA-21 probe: 3-run median TTFT/total on a tool-ish streaming turn). Used only when
/// `fast_step_model` is empty, the provider is OpenAI-BYOK, and live endpoint discovery listed
/// this exact model id; otherwise fast-step routing keeps the configured model.
pub const MEASURED_FAST_STEP_MODEL: &str = "deepseek-ai/deepseek-v4.1-flash-1214";

static DISCOVERED_ENDPOINT_MODELS: LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, Vec<String>>>,
> = LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

fn endpoint_models_key(kind: &ProviderKind, base_url: &str) -> String {
    format!(
        "{}|{}",
        kind.id(),
        base_url.trim().trim_end_matches('/').to_ascii_lowercase()
    )
}

/// Remembers the model IDs returned by a BYOK endpoint's live `/models` discovery so
/// [`AppConfig::effective_fast_step_model`] only picks a model that endpoint actually serves.
pub fn remember_endpoint_models(kind: &ProviderKind, base_url: &str, model_ids: &[String]) {
    if base_url.trim().is_empty() {
        return;
    }
    let mut ids: Vec<String> = model_ids
        .iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return;
    }
    ids.sort();
    ids.dedup();
    let mut cache = DISCOVERED_ENDPOINT_MODELS
        .write()
        .unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(endpoint_models_key(kind, base_url), ids);
}

/// Whether the last live discovery for this endpoint listed `model_id`.
pub fn endpoint_lists_model(kind: &ProviderKind, base_url: &str, model_id: &str) -> bool {
    let model = model_id.trim();
    if model.is_empty() || base_url.trim().is_empty() {
        return false;
    }
    let cache = DISCOVERED_ENDPOINT_MODELS
        .read()
        .unwrap_or_else(|e| e.into_inner());
    cache
        .get(&endpoint_models_key(kind, base_url))
        .is_some_and(|ids| ids.iter().any(|id| id.eq_ignore_ascii_case(model)))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ByokConfig {
    #[serde(default)]
    pub openai_api_key: String,
    #[serde(default)]
    pub openai_base_url: String,
    #[serde(default)]
    pub anthropic_api_key: String,
    #[serde(default)]
    pub anthropic_base_url: String,
    #[serde(default)]
    pub gemini_api_key: String,
    #[serde(default)]
    pub gemini_base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAccount {
    pub id: uuid::Uuid,
    pub name: String,
    pub kind: ProviderKind,
    pub selected: bool,
    pub model: String,
    pub effort: ReasoningEffort,
    #[serde(default)]
    pub api: ByokConfig,
}

/// Opt-in Dive 4 Phase D4.6 experimental optimizations — ALL default OFF until paired
/// measurements beat D4.5 without regressions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dive4ExperimentsConfig {
    /// Opt-in compact RIL action dialect (`«click!e12>scroll!down,4»`); JSON remains default.
    #[serde(default)]
    pub compact_ril_dialect: bool,
    /// Opt-in guarded streaming draft text into verified local scratch editors only.
    #[serde(default)]
    pub streaming_draft_text: bool,
    /// Opt-in watermarked visual history downscaling / omission on replacement sessions.
    #[serde(default)]
    pub visual_history_compaction: bool,
    /// Shadow-mode rollout logging without duplicate provider calls or inputs.
    #[serde(default)]
    pub shadow_routing_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub accounts: Vec<ProviderAccount>,
    #[serde(default)]
    pub default_models: std::collections::HashMap<ProviderKind, (String, ReasoningEffort)>,
    pub provider: ProviderKind,
    pub model: String,
    pub reasoning_effort: ReasoningEffort,
    /// Zero uses the no-progress guard. Positive custom values remain hard turn limits.
    pub max_steps: usize,
    pub animate_cursor: bool,
    pub cursor_glide_ms: u64,
    pub dom_event_steering: bool,
    pub dom_debounce_ms: u64,
    pub human_override_enabled: bool,
    /// Execute validated streamed actions incrementally as tokens arrive (can be toggled off per-user)
    #[serde(default = "default_true")]
    pub streaming_execution: bool,
    /// Strict pointer-independent mode: never move the physical OS cursor; explain when foreground pointer is required
    #[serde(default = "default_false")]
    pub pointer_independent_mode: bool,
    /// Log local decision controller choices alongside the planner without double-dispatching
    #[serde(default = "default_false")]
    pub controller_observation_mode: bool,
    /// Short TTL for scoped provider readiness cache (seconds)
    #[serde(default = "default_readiness_ttl_secs")]
    pub readiness_ttl_secs: u64,
    /// Monitor network reachability & latency to distinguish weak internet from slow providers
    #[serde(default = "default_true")]
    pub network_health_monitoring: bool,
    /// Dynamic Notch presentation style (`compact` animated pill or `detailed` 4-row HUD)
    #[serde(default)]
    pub notch_mode: NotchMode,
    /// Notch overlay size in percent (85–125, 5% steps, default 100). Scales the overlay's
    /// width/height/icon/waveform/spacing around the fixed physical notch.
    #[serde(default = "default_notch_scale_pct")]
    pub notch_scale_pct: u8,
    /// Keep the notch off screen. Shortcuts, the tray icon and Esc keep working.
    #[serde(default)]
    pub hide_notch: bool,
    /// Write replies on a blank part of the screen instead of in the notch (macOS)
    #[serde(default)]
    pub answers_on_screen: bool,
    /// Closing the companion window hides it to the system tray and keeps the Dynamic Notch & hotkeys active
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Launch Rashy quietly in the background (notch + tray) when Windows starts
    #[serde(default)]
    pub launch_at_startup: bool,
    /// Apps excluded from UIA reads and screenshot capture for privacy (password managers, etc.)
    #[serde(default = "default_excluded_apps")]
    pub excluded_apps: Vec<String>,
    /// Stamp crisp `#1..#48` Set-of-Mark badges onto model-bound screenshots for accurate picking
    #[serde(default = "default_true")]
    pub set_of_mark_enabled: bool,
    /// Optional deep-model ID to escalate to for ONE recovery turn after repeated stuck/stale errors
    #[serde(default)]
    pub stuck_escalation_model: String,
    /// Automatically spend one recovery turn at higher effort after repeated stuck/no-effect turns
    /// for low-effort models (no extra model configuration needed).
    #[serde(default = "default_true")]
    pub auto_escalate_on_stuck: bool,
    /// Route routine single-step tool turns (established plan, no vision dependency, no recent
    /// no-effect) to the configured fast model or the lowest reasoning effort. Auto-escalates back
    /// to the configured model/effort on stalls, no-effect turns or vision-hard steps.
    #[serde(default = "default_true")]
    pub fast_step_routing: bool,
    /// Also use the effective fast model for the first planning turn when it is safe: final
    /// speech, fresh text DOM, no images/vision/canvas/game surface, modest goal length, and an
    /// effective fast model that differs from the configured model. A failed or rejected fast
    /// turn escalates the next turn back to the configured strong model (bounded per run).
    #[serde(default = "default_true")]
    pub fast_first_turn: bool,
    /// Optional faster/cheaper model id used for routine steps when fast-step routing is on
    /// (empty = keep the configured model and lower reasoning effort only).
    #[serde(default)]
    pub fast_step_model: String,
    /// `run_plan`: skip the post-click snapshot and settle wait between consecutive unchecked
    /// element clicks, re-reading and re-resolving the next target right before clicking it.
    #[serde(default = "default_true")]
    pub plan_quick_clicks: bool,
    /// Offer the `watch_and_click` repeat-click watcher (control mode) to the model.
    #[serde(default = "default_true")]
    pub watch_click_enabled: bool,
    /// Show a native un-bypassable Windows Confirm dialog before consequential actions
    #[serde(default = "default_true")]
    pub confirm_dialog_enabled: bool,
    /// Opt-in Dive 4 Phase D4.6 experiments (all default OFF)
    #[serde(default)]
    pub dive4_experiments: Dive4ExperimentsConfig,
    pub hotkeys: HotkeyConfig,
    pub voice: VoiceConfig,
    pub byok: ByokConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            default_models: Default::default(),
            provider: ProviderKind::Antigravity,
            model: "gemini-helium".to_string(),
            reasoning_effort: ReasoningEffort::Low,
            max_steps: 0,
            animate_cursor: true,
            cursor_glide_ms: 180,
            dom_event_steering: true,
            dom_debounce_ms: 85,
            human_override_enabled: false,
            streaming_execution: true,
            pointer_independent_mode: false,
            controller_observation_mode: false,
            readiness_ttl_secs: default_readiness_ttl_secs(),
            network_health_monitoring: true,
            notch_mode: NotchMode::Compact,
            notch_scale_pct: default_notch_scale_pct(),
            hide_notch: false,
            answers_on_screen: false,
            close_to_tray: true,
            launch_at_startup: false,
            excluded_apps: default_excluded_apps(),
            set_of_mark_enabled: true,
            stuck_escalation_model: String::new(),
            auto_escalate_on_stuck: true,
            fast_step_routing: true,
            fast_first_turn: true,
            fast_step_model: String::new(),
            plan_quick_clicks: true,
            watch_click_enabled: true,
            confirm_dialog_enabled: true,
            dive4_experiments: Dive4ExperimentsConfig::default(),
            hotkeys: HotkeyConfig::default(),
            voice: VoiceConfig::default(),
            byok: ByokConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn shows_answers_on_screen(&self) -> bool {
        cfg!(target_os = "macos") && self.answers_on_screen
    }

    pub fn is_app_excluded(&self, process_name: &str, window_title: &str) -> bool {
        is_excluded_app(&self.excluded_apps, process_name, window_title)
    }

    pub fn account(&self, kind: &ProviderKind) -> Option<&ProviderAccount> {
        self.accounts.iter().find(|a| &a.kind == kind && a.selected)
    }

    pub fn account_id(&self, kind: &ProviderKind) -> Option<uuid::Uuid> {
        self.account(kind).map(|a| a.id)
    }

    pub fn api(&self) -> &ByokConfig {
        self.account(&self.provider).filter(|a| a.kind.is_byok()).map_or(&self.byok, |a| &a.api)
    }

    /// Model used for routine fast-step turns: an explicit `fast_step_model` always wins;
    /// otherwise, for the OpenAI-compatible BYOK provider, the measured winner is used only
    /// when live endpoint discovery listed it; otherwise empty (`fast_step_routing` still
    /// lowers reasoning effort on routine turns when the configured effort is above Low).
    pub fn effective_fast_step_model(&self) -> String {
        let explicit = self.fast_step_model.trim();
        if !explicit.is_empty() {
            return explicit.to_string();
        }
        if self.provider == ProviderKind::OpenAiByok
            && endpoint_lists_model(
                &ProviderKind::OpenAiByok,
                &self.api().openai_base_url,
                MEASURED_FAST_STEP_MODEL,
            )
        {
            return MEASURED_FAST_STEP_MODEL.to_string();
        }
        String::new()
    }

    /// Normalized overlay size percentage (85–125, 5% steps).
    pub fn notch_scale_percent(&self) -> u8 {
        normalize_notch_scale_pct(self.notch_scale_pct as i32)
    }

    /// Overlay size multiplier (`0.85`–`1.25`) used by the notch geometry.
    pub fn notch_scale(&self) -> f32 {
        self.notch_scale_percent() as f32 / 100.0
    }

    pub fn save_model(&mut self) {
        if let Some(a) = self.accounts.iter_mut().find(|a| a.kind == self.provider && a.selected) {
            a.model = self.model.clone();
            a.effort = self.reasoning_effort;
        } else {
            self.default_models.insert(self.provider.clone(), (self.model.clone(), self.reasoning_effort));
        }
    }

    pub fn select_account(&mut self, kind: ProviderKind, id: Option<uuid::Uuid>, fallback: &str) {
        self.save_model();
        for a in self.accounts.iter_mut().filter(|a| a.kind == kind) {
            a.selected = Some(a.id) == id;
        }
        let (model, effort) = self.account(&kind).map(|a| (a.model.clone(), a.effort))
            .or_else(|| self.default_models.get(&kind).cloned())
            .unwrap_or((fallback.to_string(), self.reasoning_effort));
        self.provider = kind;
        self.model = model;
        self.reasoning_effort = effort;
    }

    pub fn add_account(&mut self, kind: ProviderKind, name: &str, model: &str) -> Result<()> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty() && name.chars().count() <= 40, "Enter a name of up to 40 characters.");
        anyhow::ensure!(!name.eq_ignore_ascii_case("Default") && !self.accounts.iter()
            .any(|a| a.kind == kind && a.name.eq_ignore_ascii_case(name)), "Choose another account name.");
        let id = uuid::Uuid::new_v4();
        self.accounts.push(ProviderAccount {
            id, name: name.into(), kind: kind.clone(), selected: false, model: model.into(),
            effort: self.reasoning_effort, api: ByokConfig::default(),
        });
        self.select_account(kind, Some(id), model);
        Ok(())
    }

    pub fn config_path() -> PathBuf {
        crate::paths::config_root().join("Rashy-Computer").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                cfg.normalize_model_variant();
                cfg.notch_scale_pct = normalize_notch_scale_pct(cfg.notch_scale_pct as i32);
                // Retire the original 24-round default for existing installations.
                if cfg.max_steps == 24 { cfg.max_steps = 0; }
                // Upgrade legacy 512ms VAD silence (which chopped natural sentences mid-clause)
                if cfg.voice.vad_silence_ms <= 512 {
                    cfg.voice.vad_silence_ms = 780;
                }
                // Auto-upgrade legacy Nemotron GGUF paths to Cohere 2 Nano (or Moonshine)
                let model_lower = cfg.voice.stt_model_path.to_ascii_lowercase();
                if model_lower.contains("nemotron-3.5-asr-streaming") {
                    if let Some(cohere) = find_cohere_2_nano() {
                        cfg.voice.stt_model_path = cohere;
                    } else if let Some(ms) = find_moonshine_medium() {
                        cfg.voice.stt_model_path = ms;
                    } else if model_lower.ends_with("q5_k_m.gguf") {
                        if let Some(q8) = find_handy_q8_nemotron() {
                            cfg.voice.stt_model_path = q8;
                        }
                    }
                }
                // Retire deleted OpenCode free model from saved Dive 2 configs so upgrading users
                // don't immediately hit "model not found" or free-tier limits.
                if let Some((m, _)) = cfg.default_models.get_mut(&ProviderKind::OpenCode) {
                    if m.eq_ignore_ascii_case("opencode/glm-5.3-flash-free") {
                        *m = "default".to_string();
                    }
                }
                if cfg.provider == ProviderKind::OpenCode
                    && cfg.model.eq_ignore_ascii_case("opencode/glm-5.3-flash-free")
                {
                    cfg.model = "default".to_string();
                }
                return cfg;
            }
        }
        Self::default()
    }

    /// Migrates legacy combined Antigravity IDs like `"gemini-helium-low"` into clean base model
    /// `"gemini-helium"` + `reasoning_effort = Low` so effort is never duplicated in the UI.
    pub fn normalize_model_variant(&mut self) {
        // Guard against cross-provider model mismatches (e.g. Antigravity + gpt-6.3-astra)
        let low = self.model.to_ascii_lowercase();
        match self.provider {
            ProviderKind::Antigravity if low.starts_with("gpt-") || low.is_empty() => {
                self.model = "gemini-helium".to_string();
            }
            ProviderKind::Codex if low.starts_with("gemini-") || low.starts_with("claude-") || low.is_empty() => {
                self.model = "gpt-6.3-astra".to_string();
            }
            ProviderKind::Claude if low.starts_with("gemini-") || low.starts_with("gpt-") || low.is_empty() => {
                self.model = "claude-sonnet-5-6".to_string();
            }
            _ => {}
        }
        if self.provider != ProviderKind::Antigravity {
            return;
        }
        for (suf, eff) in [
            ("-xhigh", ReasoningEffort::XHigh),
            ("-high", ReasoningEffort::High),
            ("-medium", ReasoningEffort::Medium),
            ("-low", ReasoningEffort::Low),
        ] {
            if let Some(base) = self.model.strip_suffix(suf) {
                self.model = base.to_string();
                self.reasoning_effort = eff;
                break;
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create config dir {}", parent.display()))?;
        }
        let body = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, body)
            .with_context(|| format!("failed to write config {}", path.display()))?;
        Ok(())
    }

    pub fn model_display_name(&self) -> String {
        match self.model.as_str() {
            "gemini-helium" => "Gemini Helium".to_string(),
            "gemini-4-neon" => "Gemini Neon".to_string(),
            "gemini-4-carbon" => "Gemini Carbon".to_string(),
            "gemini-4-hydrogen" => "Gemini Hydrogen".to_string(),
            "gemini-pro-orchestrator-neon" => "Orchestrator (Neon)".to_string(),
            "gemini-pro-orchestrator" => "Orchestrator (Carbon)".to_string(),
            "claude-opus-5-6" => "Claude Opus 5.6".to_string(),
            "claude-sonnet-5-6" => "Claude Sonnet 5.6".to_string(),
            "claude-fable-5-2" => "Claude Fable 5.2".to_string(),
            "claude-haiku-5-5" => "Claude Haiku 5.5".to_string(),
            "claude-opus-5-5" => "Claude Opus 5.5".to_string(),
            "claude-sonnet-5-5" => "Claude Sonnet 5.5".to_string(),
            "claude-fable-5-1" => "Claude Fable 5.1".to_string(),
            "claude-sonnet-4-6" => "Claude Sonnet 4.6".to_string(),
            other => other
                .replace("gemini-4-", "")
                .replace("gemini-", "")
                .replace('-', " "),
        }
    }

    /// Row 1 under Rashy in sidebar: model name + reasoning effort (e.g. "Gemini Helium · Low").
    pub fn model_effort_label(&self) -> String {
        let model_name = self.model_display_name();
        if self.model.contains("orchestrator") || self.provider.is_byok() {
            model_name
        } else {
            format!("{} · {}", model_name, self.reasoning_effort.label())
        }
    }

    pub fn model_pill_label(&self) -> String {
        format!("{} · {}", self.account(&self.provider).map_or(self.provider.short_name(), |a| a.name.as_str()), self.model_effort_label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_keep_separate_models_and_api_settings() {
        let mut c = AppConfig::default();
        c.provider = ProviderKind::Codex;
        c.model = "gpt-6-luna".into();
        c.add_account(ProviderKind::Codex, "Work", "gpt-6-astra").unwrap();
        assert!(c.add_account(ProviderKind::Codex, "work", "duplicate").is_err());
        let id = c.account_id(&ProviderKind::Codex);
        c.select_account(ProviderKind::Codex, None, "unused");
        assert_eq!(c.model, "gpt-6-luna");
        c.select_account(ProviderKind::Codex, id, "unused");
        assert_eq!(c.model, "gpt-6-astra");
        c.byok.openai_api_key = "default-only".into();
        c.add_account(ProviderKind::OpenAiByok, "Gateway", "custom").unwrap();
        let c: AppConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert!(c.api().openai_api_key.is_empty());
        assert_eq!(c.account_id(&ProviderKind::Codex), id);
    }

    #[test]
    fn default_config_uses_helium_low_and_safe_hotkey() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.provider, ProviderKind::Antigravity);
        assert_eq!(cfg.model, "gemini-helium");
        assert_eq!(cfg.reasoning_effort, ReasoningEffort::Low);
        assert_eq!(cfg.hotkeys.toggle_notch, "Alt+Shift+Space");
        assert_eq!(cfg.hotkeys.dive_lens, "Alt+Shift+L");
        assert_eq!(cfg.voice.steer_word_stride, 3);
        assert!(cfg.voice.contextual_correction);
        assert!(!cfg.voice.speaker_filter_enabled);
        assert_eq!(cfg.voice.feedback_mode, VoiceFeedbackMode::Silent);
        assert!(cfg.streaming_execution);
        assert!(!cfg.pointer_independent_mode);
        assert!(cfg.network_health_monitoring);
        assert_eq!(cfg.notch_mode, NotchMode::Compact);
        assert_eq!(cfg.notch_mode.toggled(), NotchMode::Detailed);
        assert_eq!(cfg.readiness_ttl_secs, 120);
        cfg.model = "gemini-4-neon-high".into();
        cfg.normalize_model_variant();
        assert_eq!(cfg.model, "gemini-4-neon");
        assert_eq!(cfg.reasoning_effort, ReasoningEffort::High);
    }

    #[test]
    fn notch_and_tray_preferences_are_independent_and_survive_a_reload() {
        // Configs written before these settings existed must still load cleanly:
        // close_to_tray defaults to true so closing keeps the Dynamic Notch & tray alive,
        // while hide_notch and launch_at_startup default to false.
        let mut old = serde_json::to_value(AppConfig::default()).unwrap();
        let fields = old.as_object_mut().unwrap();
        assert!(fields.remove("hide_notch").is_some());
        assert!(fields.remove("answers_on_screen").is_some());
        assert!(fields.remove("close_to_tray").is_some());
        assert!(fields.remove("launch_at_startup").is_some());
        let mut cfg: AppConfig = serde_json::from_value(old).unwrap();
        assert!(!cfg.hide_notch);
        assert!(!cfg.answers_on_screen);
        assert!(cfg.close_to_tray);
        assert!(!cfg.launch_at_startup);
        assert_eq!(cfg.voice.idle_unload_secs, 300);

        cfg.hide_notch = true;
        cfg.close_to_tray = false;
        let cfg: AppConfig = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert!(cfg.hide_notch);
        assert!(!cfg.close_to_tray, "the two settings are independent");
    }

    #[test]
    fn notch_scale_defaults_to_100_clamps_snaps_and_round_trips() {
        let fresh = AppConfig::default();
        assert_eq!(fresh.notch_scale_pct, 100);
        assert_eq!(fresh.notch_scale(), 1.0);

        // Older configs without the field load as 100%.
        let mut old = serde_json::to_value(AppConfig::default()).unwrap();
        assert!(old.as_object_mut().unwrap().remove("notch_scale_pct").is_some());
        let cfg: AppConfig = serde_json::from_value(old).unwrap();
        assert_eq!(cfg.notch_scale_pct, 100);
        assert_eq!(cfg.notch_scale(), 1.0);

        // 5% steps, clamped to 85–125.
        for (raw, want) in [
            (0, 85), (84, 85), (85, 85), (87, 85), (88, 90), (100, 100),
            (112, 110), (113, 115), (125, 125), (126, 125), (255, 125),
        ] {
            assert_eq!(normalize_notch_scale_pct(raw), want, "raw {raw}");
            let mut cfg = AppConfig::default();
            cfg.notch_scale_pct = raw as u8;
            assert_eq!(cfg.notch_scale_percent(), want);
            assert!((cfg.notch_scale() - want as f32 / 100.0).abs() < 1e-6);
        }
        // Persisted value survives a JSON round trip.
        let mut cfg = AppConfig::default();
        cfg.notch_scale_pct = 115;
        let saved = serde_json::to_string(&cfg).unwrap();
        assert!(saved.contains("\"notch_scale_pct\":115"));
        let reloaded: AppConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(reloaded.notch_scale_pct, 115);
        assert_eq!(reloaded.notch_scale_percent(), 115);
    }

    #[test]
    fn speech_model_follows_the_configured_file() {
        for model in SpeechModel::ALL {
            assert_eq!(SpeechModel::from_path(&format!(r"C:\gigaam\models\{}", model.file_name())), model);
        }
        assert_eq!(
            SpeechModel::from_path("nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf"),
            SpeechModel::Cohere2Nano
        );
    }

    #[test]
    fn provider_roundtrip() {
        for p in ProviderKind::all() {
            assert_eq!(ProviderKind::from_id(p.id()), Some(p.clone()));
        }
    }

    #[test]
    fn privacy_excluded_apps_block_password_managers_and_survive_old_configs() {
        let mut old = serde_json::to_value(AppConfig::default()).unwrap();
        assert!(old.as_object_mut().unwrap().remove("excluded_apps").is_some());
        let cfg: AppConfig = serde_json::from_value(old).unwrap();
        assert!(cfg.is_app_excluded("1Password.exe", "Personal Vault"));
        assert!(cfg.is_app_excluded("Bitwarden.exe", ""));
        assert!(cfg.is_app_excluded("KeePassXC.exe", "Passwords.kdbx"));
        assert!(cfg.is_app_excluded("chrome.exe", "1Password — Unlock Vault"));
        assert!(!cfg.is_app_excluded("chrome.exe", "YouTube"));
        assert!(!cfg.is_app_excluded("CalculatorApp.exe", "Calculator"));
    }
}

pub fn default_excluded_apps() -> Vec<String> {
    vec![
        "1password".into(),
        "bitwarden".into(),
        "keepass".into(),
        "keepassxc".into(),
        "lastpass".into(),
        "dashlane".into(),
        "protonpass".into(),
    ]
}

/// Checks whether a window's process name or title matches any configured privacy exclusion entry.
pub fn is_excluded_app(excluded: &[String], process_name: &str, window_title: &str) -> bool {
    let proc_low = process_name
        .trim()
        .strip_suffix(".exe")
        .or_else(|| process_name.trim().strip_suffix(".EXE"))
        .unwrap_or(process_name.trim())
        .to_ascii_lowercase();
    let title_low = window_title.trim().to_ascii_lowercase();
    for raw in excluded {
        let entry = raw
            .trim()
            .strip_suffix(".exe")
            .or_else(|| raw.trim().strip_suffix(".EXE"))
            .unwrap_or(raw.trim())
            .to_ascii_lowercase();
        if entry.is_empty() {
            continue;
        }
        if (!proc_low.is_empty() && (proc_low == entry || proc_low.contains(&entry)))
            || (!title_low.is_empty() && title_low.contains(&entry))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod speed_defaults_tests {
    use super::*;

    #[test]
    fn speed_settings_have_safe_defaults_and_serde_defaults() {
        let cfg = AppConfig::default();
        assert!(cfg.fast_step_routing);
        assert!(cfg.fast_first_turn);
        assert!(cfg.auto_escalate_on_stuck);
        assert!(cfg.plan_quick_clicks);
        assert!(cfg.watch_click_enabled);
        assert!(cfg.fast_step_model.is_empty());
        // Missing fields in older config.json files must deserialize with the same safe defaults.
        let mut value = serde_json::to_value(&cfg).unwrap();
        let obj = value.as_object_mut().unwrap();
        obj.remove("fast_step_routing");
        obj.remove("fast_first_turn");
        obj.remove("auto_escalate_on_stuck");
        obj.remove("fast_step_model");
        obj.remove("plan_quick_clicks");
        obj.remove("watch_click_enabled");
        let restored: AppConfig = serde_json::from_value(value).unwrap();
        assert!(restored.fast_step_routing);
        assert!(restored.fast_first_turn);
        assert!(restored.auto_escalate_on_stuck);
        assert!(restored.plan_quick_clicks);
        assert!(restored.watch_click_enabled);
        assert!(restored.fast_step_model.is_empty());
        let mut off = cfg.clone();
        off.fast_first_turn = false;
        off.plan_quick_clicks = false;
        off.watch_click_enabled = false;
        let round_trip: AppConfig = serde_json::from_value(serde_json::to_value(&off).unwrap()).unwrap();
        assert!(!round_trip.fast_first_turn);
        assert!(!round_trip.plan_quick_clicks);
        assert!(!round_trip.watch_click_enabled);
    }

    #[test]
    fn effective_fast_step_model_uses_explicit_else_measured_winner_only_when_endpoint_lists_it() {
        let mut cfg = AppConfig::default();
        cfg.provider = ProviderKind::OpenAiByok;
        cfg.model = "google/gemini-4-neon".into();
        cfg.byok.openai_base_url = "https://endpoint-rasa21-a.invalid/v1".into();
        // No live endpoint discovery yet: keep today's behaviour (empty fast model).
        assert_eq!(cfg.effective_fast_step_model(), "");
        // Discovery listed the measured winner: the fast route works out of the box.
        remember_endpoint_models(
            &ProviderKind::OpenAiByok,
            "https://endpoint-rasa21-a.invalid/v1/",
            &["google/gemini-4-neon".into(), MEASURED_FAST_STEP_MODEL.into()],
        );
        assert_eq!(cfg.effective_fast_step_model(), MEASURED_FAST_STEP_MODEL);
        // An explicit fast_step_model always wins.
        cfg.fast_step_model = "my/fast-model".into();
        assert_eq!(cfg.effective_fast_step_model(), "my/fast-model");
        cfg.fast_step_model.clear();
        // Other providers never auto-pick the OpenAI-BYOK winner.
        cfg.provider = ProviderKind::Codex;
        assert_eq!(cfg.effective_fast_step_model(), "");
        cfg.provider = ProviderKind::AnthropicByok;
        assert_eq!(cfg.effective_fast_step_model(), "");
        cfg.provider = ProviderKind::OpenAiByok;
        // An endpoint that does not list the winner stays empty.
        cfg.byok.openai_base_url = "https://endpoint-rasa21-b.invalid/v1".into();
        remember_endpoint_models(
            &ProviderKind::OpenAiByok,
            &cfg.byok.openai_base_url,
            &["some/other-model".into()],
        );
        assert_eq!(cfg.effective_fast_step_model(), "");
    }
}
