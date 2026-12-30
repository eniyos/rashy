use rashy_core::SteerSignal;
use std::sync::atomic::{AtomicU64, Ordering};

pub fn next_session() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Minimum words for a new run unless the whole utterance is an exact command
/// ("stop", "mute", "pause", ...) or a known app/site name ("WhatsApp").
pub const MIN_COMMAND_WORDS: usize = 2;
/// Minimum alphanumeric characters for any dispatched utterance.
pub const MIN_COMMAND_CHARS: usize = 3;
/// Mean recognizer confidence below which an utterance is held instead of dispatched.
/// Only enforced when the recognizer reports confidence; exact commands bypass it.
/// (The transcribe.cpp ABI used by `ffi.rs` exposes no token scores yet, so capture passes `None`.)
pub const MIN_MEAN_CONFIDENCE: f32 = 0.45;
/// A follow-up utterance arriving within this window (ms) of the previously dispatched
/// final merges into that session instead of starting a separate run.
pub const COALESCE_WINDOW_MS: u64 = 1_500;
/// Shared-token ratio (percent of the longer utterance) that marks a rapid follow-up as a
/// re-statement of the previous goal ("Play some tumble songs on YouTube" -> "Play some tamil songs on youtube").
pub const COALESCE_RESTATE_OVERLAP_PCT: usize = 60;

/// Single-word utterances that are complete commands on their own and must never be held.
pub const EXACT_SINGLE_WORD_COMMANDS: &[&str] = &[
    "stop", "cancel", "abort", "pause", "resume", "play", "mute", "unmute", "wait", "hold",
    "scroll", "minimize", "minimise", "maximize", "maximise", "restore", "fullscreen",
    "screenshot", "refresh", "reload", "back", "forward", "enter", "escape", "close", "quit",
    "send", "next", "previous", "skip", "record", "up", "down", "left", "right", "yes", "no",
    "yeah", "yep", "yup", "nope",
];

/// Action verbs that mark an utterance as a command worth a model run. Includes Indonesian
/// verbs and the local window/media/volume recipes so new local commands are never held.
pub const COMMAND_VERBS: &[&str] = &[
    "open", "launch", "start", "run", "close", "quit", "exit", "click", "tap", "press", "hit",
    "type", "write", "search", "find", "look", "play", "pause", "resume", "unpause", "watch",
    "listen", "stop", "cancel", "abort", "wait", "hold", "scroll", "drag", "drop", "copy", "cut",
    "paste", "send", "text", "message", "tell", "reply", "comment", "post", "share", "like",
    "subscribe", "follow", "upload", "download", "save", "delete", "remove", "clear", "erase",
    "undo", "redo", "refresh", "reload", "back", "forward", "zoom", "select", "choose", "pick",
    "go", "visit", "navigate", "browse", "switch", "toggle", "turn", "mute", "unmute", "increase",
    "decrease", "raise", "lower", "set", "change", "make", "move", "resize", "minimize",
    "minimise", "maximize", "maximise", "restore", "fullscreen", "hide", "show", "display",
    "put", "get", "add", "fill", "enter", "submit", "draw", "sketch", "paint", "create", "build",
    "highlight", "annotate", "focus", "ring", "call", "email", "read", "check", "verify",
    "summarize", "translate", "explain", "remember", "forget", "skip", "next", "previous",
    "snap", "tile", "center", "centre", "bring", "take", "give", "sleep", "wake", "lock", "use",
    "unlock", "record", "print", "bookmark", "pin", "attach", "join", "leave",
    // Indonesian
    "buka", "tutup", "cari", "ketik", "tulis", "balas", "putar", "hentikan", "berhenti",
    "matikan", "nyalakan", "sembunyikan", "tampilkan", "tampilin", "pindah", "geser", "klik",
    "tekan", "gulir", "buat", "buatkan", "tambah", "hapus", "simpan", "kirim", "unduh", "unggah",
];

/// Multi-word local phrases that act as a command even without a verb.
pub const COMMAND_PHRASES: &[&str] = &[
    "full screen",
    "fullscreen",
    "new tab",
    "new window",
    "next tab",
    "previous tab",
    "close tab",
    "volume up",
    "volume down",
    "next track",
    "previous track",
    "page up",
    "page down",
    "select all",
    "zoom in",
    "zoom out",
    "go back",
    "go forward",
    "split screen",
    "mute mic",
];

const GRAMMAR_WORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "to", "in", "on", "at", "of", "for", "with", "from",
    "by", "my", "your", "our", "this", "that", "these", "those", "please", "now", "hey", "ok",
    "okay", "then", "just", "me", "it", "is",
];

/// Lowercase tokens that identify a built-in app or site (used for brand-only shorthand
/// such as "Google Docs" or "WhatsApp").
const KNOWN_APP_TOKENS: &[&str] = &[
    "whatsapp", "telegram", "youtube", "chrome", "safari", "firefox", "brave", "edge",
    "excalidraw", "figma", "notion", "spotify", "discord", "slack", "zoom", "teams", "code",
    "terminal", "iterm", "finder", "gmail", "calendar", "google", "docs", "drive", "sheets",
    "slides", "maps", "meet", "github", "gitlab", "chatgpt", "claude", "openai", "anthropic",
    "linkedin", "instagram", "tiktok", "twitter", "netflix", "reddit", "amazon", "flipkart",
    "canva", "miro", "obsidian", "cursor", "warp", "raycast", "linear", "jira", "trello",
    "photoshop", "illustrator", "blender", "outlook", "messages", "mail", "notes", "music",
    "photos", "settings", "calculator", "paint", "visual", "studio", "microsoft", "vs",
];

/// Trailing words that leave a sentence unfinished ("... the", "... and", "... in").
const UNFINISHED_TAIL_WORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "to", "in", "on", "of", "for", "with", "from", "at", "by",
    "my", "your", "our", "their", "this", "that", "these", "those", "is", "are", "was", "were",
    "into", "onto", "about", "as", "then", "than", "but", "if", "where", "when", "which", "what",
    "who", "how",
    // Indonesian
    "dan", "ke", "di", "yang", "untuk", "dengan",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtteranceVerdict {
    Accept,
    Empty,
    TooShort,
    LowConfidence,
    NoCommandCue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UtteranceQuality {
    pub verdict: UtteranceVerdict,
    pub word_count: usize,
    pub char_count: usize,
    pub mean_confidence: Option<f32>,
    pub exact_command: bool,
}

impl UtteranceQuality {
    pub fn accepted(&self) -> bool {
        self.verdict == UtteranceVerdict::Accept
    }
}

fn clean_for_matching(text: &str) -> String {
    text.trim()
        .trim_end_matches(['.', '!', '?', ','])
        .to_ascii_lowercase()
        .replace('’', "'")
}

fn alnum_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

/// True when the utterance is an exact local command that must always work, regardless of
/// length or recognizer confidence ("stop", "mute", "hide the notch", "pause it", ...).
pub fn is_exact_command(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if rashy_core::app_command::parse(trimmed).is_some() {
        return true;
    }
    if matches!(
        classify_speech_signal(trimmed),
        SteerSignal::Stop | SteerSignal::Hold | SteerSignal::DirectLocal
    ) {
        return true;
    }
    let clean = clean_for_matching(trimmed);
    let translated = rashy_core::to_english(&clean).unwrap_or(clean);
    let tokens: Vec<&str> = translated.split_whitespace().collect();
    tokens.len() == 1 && EXACT_SINGLE_WORD_COMMANDS.contains(&tokens[0])
}

fn is_brand_only(text: &str) -> bool {
    let clean = clean_for_matching(text);
    let tokens = alnum_tokens(&clean);
    let Some(first) = tokens.first() else {
        return false;
    };
    let meaningful: Vec<&String> = tokens
        .iter()
        .filter(|t| !GRAMMAR_WORDS.contains(&t.as_str()))
        .collect();
    !meaningful.is_empty()
        && meaningful.len() <= 3
        && KNOWN_APP_TOKENS.contains(&first.as_str())
        && meaningful
            .iter()
            .all(|t| KNOWN_APP_TOKENS.contains(&t.as_str()))
}

/// True when the text carries a recognizable command cue: an exact local command, an action
/// verb, a local phrase ("full screen"), a spoken app command ("hide the notch") or a known
/// app/site name on its own. Conversational chatter with no cue is rejected.
pub fn has_command_cue(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if is_exact_command(trimmed) {
        return true;
    }
    let clean = clean_for_matching(trimmed);
    let translated = rashy_core::to_english(&clean);
    let working = translated.clone().unwrap_or_else(|| clean.clone());
    // Foreign-script sentences we cannot check against an English verb list are never dropped.
    if working.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
        return true;
    }
    let tokens = alnum_tokens(&working);
    if tokens.is_empty() {
        return false;
    }
    if tokens.iter().any(|t| COMMAND_VERBS.contains(&t.as_str())) {
        return true;
    }
    let padded = format!(" {} ", tokens.join(" "));
    if COMMAND_PHRASES
        .iter()
        .any(|phrase| padded.contains(&format!(" {phrase} ")))
    {
        return true;
    }
    is_brand_only(&working)
}

/// Deterministic transcript-quality gate used before a new run is dispatched.
///
/// The local recognizers do not expose per-token confidence through the transcribe.cpp ABI,
/// so the gate relies on transcript shape (minimum words/characters + a command cue) and
/// enforces `mean_confidence` when a future recognizer supplies one. Exact local commands
/// ("stop", "hide the notch", "mute") always pass.
pub fn assess_utterance(text: &str, mean_confidence: Option<f32>) -> UtteranceQuality {
    let trimmed = text.trim();
    let word_count = trimmed.split_whitespace().count();
    let char_count = trimmed.chars().filter(|c| c.is_alphanumeric()).count();
    let exact_command = is_exact_command(trimmed);
    let mut quality = UtteranceQuality {
        verdict: UtteranceVerdict::Accept,
        word_count,
        char_count,
        mean_confidence,
        exact_command,
    };
    if trimmed.is_empty() || char_count == 0 {
        quality.verdict = UtteranceVerdict::Empty;
        return quality;
    }
    if exact_command {
        return quality;
    }
    if char_count < MIN_COMMAND_CHARS {
        quality.verdict = UtteranceVerdict::TooShort;
        return quality;
    }
    if word_count < MIN_COMMAND_WORDS && !is_brand_only(trimmed) {
        quality.verdict = UtteranceVerdict::TooShort;
        return quality;
    }
    if mean_confidence.is_some_and(|c| c < MIN_MEAN_CONFIDENCE) {
        quality.verdict = UtteranceVerdict::LowConfidence;
        return quality;
    }
    if !has_command_cue(trimmed) {
        quality.verdict = UtteranceVerdict::NoCommandCue;
    }
    quality
}

/// True when the transcript ends mid-phrase ("... the", "... and", "... in") so a short
/// silence may just be a breath and should get the endpoint grace window before finalizing.
pub fn looks_unfinished(text: &str) -> bool {
    if rashy_core::russian::is_unfinished(text) || rashy_core::arabic::is_unfinished(text) {
        return true;
    }
    let clean = clean_for_matching(text);
    let Some(last) = clean.split_whitespace().last() else {
        return false;
    };
    let last: String = last.chars().filter(|c| c.is_alphanumeric()).collect();
    !last.is_empty() && UNFINISHED_TAIL_WORDS.contains(&last.as_str())
}

fn normalized_word_tokens(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Merges a rapid follow-up into the previous utterance when it is a continuation, an
/// extension, a shortened repeat, or a high-overlap restatement; returns `None` when the
/// follow-up is an independent command that deserves its own run.
fn merge_rapid_utterance(prev_text: &str, new_text: &str) -> Option<String> {
    let prev = prev_text.trim();
    let new = new_text.trim();
    let prev_tokens = normalized_word_tokens(prev);
    let new_tokens = normalized_word_tokens(new);
    if prev_tokens.is_empty() || new_tokens.is_empty() {
        return None;
    }
    // A deliberate exact repeat is a fresh command.
    if prev_tokens == new_tokens {
        return None;
    }
    // Extension: "Play some tamil" -> "Play some tamil songs on youtube".
    if new_tokens.len() > prev_tokens.len() && new_tokens[..prev_tokens.len()] == prev_tokens[..] {
        return Some(new.to_string());
    }
    // Shortened repeat: "Make it full screen" -> "It full screen".
    if new_tokens.len() >= 2
        && new_tokens.len() < prev_tokens.len()
        && prev_tokens.windows(new_tokens.len()).any(|w| w == new_tokens.as_slice())
    {
        return Some(prev.to_string());
    }
    // High-overlap restatement: the newer (usually corrected) attempt wins.
    let shared = new_tokens.iter().filter(|t| prev_tokens.contains(t)).count();
    let longer = prev_tokens.len().max(new_tokens.len());
    if new_tokens.len() >= 2 && shared * 100 >= longer * COALESCE_RESTATE_OVERLAP_PCT {
        return Some(new.to_string());
    }
    // Continuation on the same breath.
    let new_first = new_tokens.first().map(String::as_str).unwrap_or("");
    let connector_new = matches!(
        new_first,
        "and" | "then" | "also" | "but" | "in" | "on" | "to" | "from" | "with" | "at" | "for"
            | "of" | "left" | "right" | "top" | "bottom" | "up" | "down" | "please" | "now"
    );
    if looks_unfinished(prev) || connector_new {
        return Some(format!("{prev} {new}"));
    }
    None
}

/// Result of routing a finalized utterance through the coalescer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedFinal {
    pub text: String,
    /// The session the final belongs to; reused from the previous dispatch when merged.
    pub session: u64,
    pub merged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DispatchedUtterance {
    text: String,
    at_ms: u64,
    session: u64,
}

/// Coalesces rapid successive utterances into the session that was just dispatched.
/// Time is passed in explicitly so tests can drive it with a controllable clock.
#[derive(Debug, Clone, Default)]
pub struct UtteranceCoalescer {
    last: Option<DispatchedUtterance>,
}

impl UtteranceCoalescer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the previous dispatch (Stop, app command, or a fresh listening session).
    pub fn clear(&mut self) {
        self.last = None;
    }

    pub fn last_text(&self) -> Option<&str> {
        self.last.as_ref().map(|d| d.text.as_str())
    }

    /// What `commit` would produce for `text` at `now_ms`, without changing state.
    pub fn preview_merge(&self, text: &str, now_ms: u64) -> Option<CoalescedFinal> {
        let prev = self.last.as_ref()?;
        if now_ms.saturating_sub(prev.at_ms) > COALESCE_WINDOW_MS {
            return None;
        }
        let merged = merge_rapid_utterance(&prev.text, text)?;
        Some(CoalescedFinal {
            text: merged,
            session: prev.session,
            merged: true,
        })
    }

    /// Record a dispatched final at `now_ms`. Rapid related follow-ups merge into the
    /// previous session; anything else starts a fresh entry in `session`.
    pub fn commit(&mut self, text: &str, session: u64, now_ms: u64) -> CoalescedFinal {
        if let Some(merged) = self.preview_merge(text, now_ms) {
            self.last = Some(DispatchedUtterance {
                text: merged.text.clone(),
                at_ms: now_ms,
                session: merged.session,
            });
            return merged;
        }
        let text = text.trim().to_string();
        self.last = Some(DispatchedUtterance {
            text: text.clone(),
            at_ms: now_ms,
            session,
        });
        CoalescedFinal {
            text,
            session,
            merged: false,
        }
    }
}

/// Incremental ~3-word mid-flight steerer shared by BOTH local streaming voice and live notch text input.
///
/// Example:
/// - User speaks `"open youtube and"` (3 words) -> immediately fires `SteerDecision::StartOrSteer`
///   so the agent starts opening YouTube while the user is still talking!
/// - User continues `"... go to mrbeast"` (6 words) -> fires `SteerDecision::StartOrSteer`
///   with `delta = "go to mrbeast"`, `full = "open youtube and go to mrbeast"`.
/// - On VAD silence / Enter -> fires `SteerDecision::Finalize` with the complete utterance.
#[derive(Debug, Clone)]
pub struct IncrementalWordSteerer {
    stride: usize,
    last_steered_words: Vec<String>,
    prev_hypothesis_words: Vec<String>,
    stable_prefix_words: Vec<String>,
    has_started: bool,
    revision: u64,
    prepared_emitted: bool,
}

/// Complete final utterance result carrying the strictly monotonic revision allocated
/// *before* the steerer resets for the next utterance (D4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalizedSpeech {
    pub full: String,
    pub delta: Option<String>,
    pub word_count: usize,
    pub is_initial: bool,
    pub revision: u64,
    /// False when final transcript matches the last emitted partial verbatim; callers
    /// still emit an explicit `UtteranceEnd` event without scheduling duplicate work.
    pub text_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteerDecision {
    None,
    /// Filler speech detected ("Uh, can you...") -> prepare readiness & screen concurrently with 0 LLM turns.
    PrepareSession {
        raw: String,
    },
    /// User said "Wait" / "Hold on" / "Actually..." -> pause pending actions while resolving intent.
    Hold {
        raw: String,
    },
    /// Immediate local cancellation ("Stop" / "Cancel" / "Abort").
    Stop {
        raw: String,
    },
    /// Fired every `stride` (~3) new words while speaking/typing, or earlier on stable 2-word commands.
    EmitPartial {
        full: String,
        delta: String,
        word_count: usize,
        is_initial: bool,
    },
    /// Fired on VAD silence or Enter
    Finalize {
        full: String,
        delta: Option<String>,
        word_count: usize,
        is_initial: bool,
    },
}

impl IncrementalWordSteerer {
    pub fn new(stride: usize) -> Self {
        Self {
            stride: stride.max(1),
            last_steered_words: Vec::new(),
            prev_hypothesis_words: Vec::new(),
            stable_prefix_words: Vec::new(),
            has_started: false,
            revision: 0,
            prepared_emitted: false,
        }
    }

    pub fn reset(&mut self) {
        self.last_steered_words.clear();
        self.prev_hypothesis_words.clear();
        self.stable_prefix_words.clear();
        self.has_started = false;
        self.revision = 0;
        self.prepared_emitted = false;
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn has_started(&self) -> bool {
        self.has_started
    }

    /// Stable normalized prefix shared across successive hypotheses of this utterance.
    pub fn stable_prefix(&self) -> String {
        self.stable_prefix_words.join(" ")
    }

    /// Active provisional tail following `stable_prefix`.
    pub fn provisional_tail(&self) -> String {
        if self.last_steered_words.len() <= self.stable_prefix_words.len() {
            return String::new();
        }
        self.last_steered_words[self.stable_prefix_words.len()..].join(" ")
    }

    /// Adaptive Dive 2 steering policy (DIVE2.md §Voice):
    /// - "Stop" -> immediate Stop without waiting for word count
    /// - "Wait" / "Actually..." -> Hold pending action
    /// - "Uh, can you..." -> PrepareSession once per utterance (0 planning turns!)
    /// - Complete 2-word local commands ("Open Calculator ", "Scroll down.") -> dispatch early!
    /// - Ordinary speech -> stride (~3 words) with clean revision numbering.
    pub fn on_partial_adaptive(&mut self, raw_text: &str, require_word_boundary: bool) -> (SteerDecision, SteerSignal) {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return (SteerDecision::None, SteerSignal::Speech);
        }
        let signal = classify_speech_signal(trimmed);
        match signal {
            SteerSignal::Stop => {
                self.revision += 1;
                return (SteerDecision::Stop { raw: trimmed.to_string() }, SteerSignal::Stop);
            }
            SteerSignal::Hold => {
                self.revision += 1;
                return (SteerDecision::Hold { raw: trimmed.to_string() }, SteerSignal::Hold);
            }
            SteerSignal::PrepareSession => {
                if !self.prepared_emitted && !self.has_started {
                    self.prepared_emitted = true;
                    return (
                        SteerDecision::PrepareSession { raw: trimmed.to_string() },
                        SteerSignal::PrepareSession,
                    );
                }
                return (SteerDecision::None, SteerSignal::PrepareSession);
            }
            SteerSignal::DirectLocal if !self.has_started => {
                let has_boundary = raw_text.ends_with(char::is_whitespace)
                    || raw_text.ends_with(['.', '!', '?', ',']);
                let words: Vec<String> = trimmed.split_whitespace().map(|s| s.to_string()).collect();
                let agreed_twice = !words.is_empty()
                    && normalized_tokens_eq(&words, &self.prev_hypothesis_words);
                if (has_boundary || agreed_twice) && words.len() >= 2 && words.len() < self.stride {
                    self.prev_hypothesis_words = words.clone();
                    self.stable_prefix_words = words.clone();
                    self.last_steered_words = words.clone();
                    self.has_started = true;
                    self.revision += 1;
                    let full = words.join(" ");
                    return (
                        SteerDecision::EmitPartial {
                            full: full.clone(),
                            delta: full,
                            word_count: words.len(),
                            is_initial: true,
                        },
                        SteerSignal::DirectLocal,
                    );
                }
            }
            _ => {}
        }

        let decision = self.on_partial(raw_text, require_word_boundary);
        if matches!(decision, SteerDecision::EmitPartial { .. }) {
            self.revision += 1;
        }
        (decision, signal)
    }

    /// Feed a live streaming partial transcript or live text-box buffer (with `trailing_space` true when
    /// a word boundary was just completed, or `is_voice = true` for STT output).
    pub fn on_partial(&mut self, raw_text: &str, require_word_boundary: bool) -> SteerDecision {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return SteerDecision::None;
        }
        // "Don't do the ..." or "Okay okay scratch this ..." can refer to a paused task.
        // Strip leading conversational filler before checking control phrases so a partial
        // never spawns a zombie discard fragment onto the task stack.
        let lower = trimmed.to_ascii_lowercase().replace('’', "'");
        let lower = rashy_core::to_english(&lower).unwrap_or(lower);
        let mut command = lower.as_str();
        loop {
            let before = command;
            for filler in [
                "please ", "okay ", "ok ", "alright ", "uh ", "um ", "so ", "no ", "bro ",
            ] {
                if let Some(rest) = command.strip_prefix(filler) {
                    command = rest.trim_start_matches([' ', ',']);
                }
            }
            if command == before {
                break;
            }
        }
        if !self.has_started
            && [
                "scratch ",
                "cancel ",
                "forget ",
                "drop ",
                "skip ",
                "don't ",
                "do not ",
                "never mind",
                "nevermind",
                "stop ",
            ]
            .iter()
            .any(|p| command.starts_with(p))
        {
            return SteerDecision::None;
        }
        // "Hide the notch" is for the app, not the agent. Wait until it is clear which one is meant.
        if !self.has_started && rashy_core::app_command::may_become(trimmed) {
            return SteerDecision::None;
        }
        let all_words: Vec<String> = trimmed.split_whitespace().map(|s| s.to_string()).collect();

        // Update longest common stable prefix across successive raw hypotheses.
        let agreed_len = common_normalized_prefix_len(&self.prev_hypothesis_words, &all_words);
        self.stable_prefix_words = all_words[..agreed_len].to_vec();
        let prev_hyp_eq = normalized_tokens_eq(&self.prev_hypothesis_words, &all_words);
        self.prev_hypothesis_words = all_words.clone();

        // Exclude the trailing potentially-incomplete token when typing without trailing space
        // OR when streaming subword ASR partials (e.g. "Open Google Do" -> wait until "Docs" completes!).
        // If two successive hypotheses agreed verbatim on the full token list, treat the final
        // token as closed too (D4.1 §2).
        let has_boundary = raw_text.ends_with(char::is_whitespace)
            || raw_text.ends_with(['.', '!', '?', ',']);
        let hold_trailing = !has_boundary && (require_word_boundary || !prev_hyp_eq);
        let complete_words: &[String] = if hold_trailing {
            if all_words.len() <= 1 {
                return SteerDecision::None;
            }
            &all_words[..all_words.len() - 1]
        } else {
            &all_words
        };

        let prev_len = self.last_steered_words.len();

        // D4.1 §1: Compare normalized tokens BEFORE the stride check!
        // Any equal-length target replacement ("Go to X." -> "Go to Excalidraw."),
        // changed qualifier/negation, or shortened hypothesis emits a revision IMMEDIATELY!
        if self.has_started && !complete_words.is_empty() {
            let lcp = common_normalized_prefix_len(&self.last_steered_words, complete_words);
            let diverged = lcp < prev_len;
            let exact_same = lcp == prev_len && complete_words.len() == prev_len;
            if exact_same {
                return SteerDecision::None;
            }
            if diverged {
                let delta = complete_words[lcp..].join(" ");
                let full = complete_words.join(" ");
                let wc = complete_words.len();
                self.last_steered_words = complete_words.to_vec();
                return SteerDecision::EmitPartial {
                    full,
                    delta,
                    word_count: wc,
                    is_initial: false,
                };
            }
        }

        if complete_words.len() < prev_len + self.stride {
            return SteerDecision::None;
        }

        // Nemotron often releases 2–5 words at once. Keep the stride anchored
        // to the utterance, even when one decoder update crosses two boundaries.
        let complete_words = if require_word_boundary {
            complete_words
        } else if !self.has_started && !has_actionable_starter(&complete_words[..prev_len + self.stride]) {
            // Skip pure conversational filler ("Uh, can you") AND bare objectless verbs
            // ("Can you open", "Can you draw") so Turn 1 always fires with the first real target!
            if !has_actionable_starter(complete_words) {
                return SteerDecision::None;
            }
            complete_words
        } else {
            &complete_words[..prev_len + self.stride]
        };
        let delta_words = &complete_words[prev_len..];
        let delta = delta_words.join(" ");
        let full = complete_words.join(" ");
        let is_initial = !self.has_started;

        self.last_steered_words = complete_words.to_vec();
        self.has_started = true;

        SteerDecision::EmitPartial {
            full,
            delta,
            word_count: complete_words.len(),
            is_initial,
        }
    }

    /// Allocates the strictly monotonic final revision BEFORE resetting the steerer (D4.1 §3).
    /// Always returns `Some(FinalizedSpeech)` for non-empty utterances — even when final text
    /// matches the last partial verbatim (`text_changed: false`) — so callers emit one explicit
    /// end-of-utterance event without scheduling duplicate actions.
    pub fn finalize_utterance(&mut self, raw_text: &str) -> Option<FinalizedSpeech> {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            self.reset();
            return None;
        }
        let words: Vec<String> = trimmed.split_whitespace().map(|s| s.to_string()).collect();
        let prev_len = self.last_steered_words.len();
        let exact_match = words == self.last_steered_words
            || (self.has_started && normalized_tokens_eq(&words, &self.last_steered_words));
        let final_rev = self.revision + 1;
        let is_initial = !self.has_started;
        let full = words.join(" ");
        let word_count = words.len();
        let delta = if exact_match {
            None
        } else if words.len() > prev_len
            && common_normalized_prefix_len(&self.last_steered_words, &words) == prev_len
        {
            Some(words[prev_len..].join(" "))
        } else {
            Some(full.clone())
        };
        self.reset();
        Some(FinalizedSpeech {
            full,
            delta,
            word_count,
            is_initial,
            revision: final_rev,
            text_changed: !exact_match,
        })
    }

    /// Finalize the utterance on VAD end-of-speech or Enter press.
    pub fn on_final(&mut self, raw_text: &str) -> SteerDecision {
        let Some(fin) = self.finalize_utterance(raw_text) else {
            return SteerDecision::None;
        };
        if !fin.text_changed {
            return SteerDecision::None;
        }
        SteerDecision::Finalize {
            full: fin.full,
            delta: fin.delta,
            word_count: fin.word_count,
            is_initial: fin.is_initial,
        }
    }
}

fn norm_token(w: &str) -> String {
    w.trim()
        .trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | '"' | '“' | '”'))
        .replace('’', "'")
        .to_ascii_lowercase()
}

fn common_normalized_prefix_len(a: &[String], b: &[String]) -> usize {
    a.iter()
        .zip(b.iter())
        .take_while(|(x, y)| norm_token(x) == norm_token(y))
        .count()
}

fn normalized_tokens_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && common_normalized_prefix_len(a, b) == a.len()
}

/// Initial partial starter check: in addition to skipping filler words, also waits 1 more word
/// if the ONLY non-filler token so far is a bare transitive verb with no target yet
/// (e.g. `"Can you open"` -> waits ~250ms for `"Can you open Paint"`!).
fn has_actionable_starter(words: &[String]) -> bool {
    let meaningful: Vec<String> = words
        .iter()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|clean| !clean.is_empty() && !is_filler_word(clean))
        .collect();
    if meaningful.is_empty() {
        return false;
    }
    if meaningful.len() == 1
        && (rashy_core::russian::is_bare_verb(&meaningful[0])
            || rashy_core::arabic::is_bare_verb(&meaningful[0]))
    {
        return false;
    }
    if meaningful.len() == 1
        && matches!(
            meaningful[0].as_str(),
            "open"
                | "launch"
                | "start"
                | "close"
                | "draw"
                | "build"
                | "built"
                | "create"
                | "add"
                | "click"
                | "press"
                | "type"
                | "write"
                | "search"
                | "find"
                | "play"
                | "watch"
                | "highlight"
                | "annotate"
                | "scroll"
                | "drag"
                | "drop"
                | "copy"
                | "paste"
                | "send"
                | "text"
                | "message"
                | "see"
                | "cant"
                | "dont"
                | "first"
                | "sure"
                | "going"
                | "good"
                | "enough"
                | "easier"
                | "bro"
                | "app"
                | "then"
                | "which"
        )
    {
        return false;
    }
    true
}

pub fn has_actionable_text(raw: &str) -> bool {
    let words: Vec<String> = raw.split_whitespace().map(|s| s.to_string()).collect();
    has_actionable_content(&words)
}

/// Classifies an utterance or partial transcript into its Dive 2 steering signal.
pub fn classify_speech_signal(raw: &str) -> SteerSignal {
    let clean = raw
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .to_ascii_lowercase()
        .replace('’', "'");
    let clean = rashy_core::to_english(&clean).unwrap_or(clean);
    let text = clean.strip_prefix("please ").unwrap_or(&clean).trim();

    if matches!(
        text,
        "stop" | "cancel" | "abort" | "stop now" | "stop everything" | "cancel all"
    ) {
        return SteerSignal::Stop;
    }

    if matches!(text, "wait" | "hold on" | "wait a second" | "hold up" | "actually")
        || [
            "wait,",
            "wait ",
            "hold on",
            "actually,",
            "actually ",
            "no, wait",
            "no wait",
        ]
        .iter()
        .any(|p| text.starts_with(p))
    {
        return SteerSignal::Hold;
    }

    if ["while that loads", "while it loads", "while that's loading", "while that is loading", "in the meantime"]
        .iter()
        .any(|p| text.starts_with(p) || text.contains(&format!(" {p}")))
    {
        return SteerSignal::ParallelPrep;
    }

    if ["and then ", "after that ", "after that, ", "then after that "]
        .iter()
        .any(|p| text.starts_with(p) || text.contains(&format!(" {p}")))
    {
        return SteerSignal::AppendDependency;
    }

    let words: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
    if !has_actionable_starter(&words) {
        return SteerSignal::PrepareSession;
    }

    if is_complete_two_word_local(text)
        && !rashy_core::russian::may_continue(raw)
        && !rashy_core::arabic::may_continue(raw)
    {
        return SteerSignal::DirectLocal;
    }

    SteerSignal::Speech
}

fn is_complete_two_word_local(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let (Some(v), Some(target), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if matches!(v, "open" | "launch" | "start") {
        return matches!(
            target,
            "calculator"
                | "calc"
                | "notepad"
                | "youtube"
                | "docs"
                | "gmail"
                | "whatsapp"
                | "github"
                | "spotify"
                | "discord"
                | "paint"
                | "blender"
                | "excalidraw"
                | "figma"
                | "settings"
                | "terminal"
                | "explorer"
                | "downloads"
                | "desktop"
                | "documents"
                | "dia"
        );
    }
    if v == "scroll" && matches!(target, "up" | "down" | "left" | "right") {
        return true;
    }
    matches!((v, target), ("pause", "it") | ("pause", "video") | ("play", "it"))
}

pub(crate) fn has_actionable_content(words: &[String]) -> bool {
    words.iter().any(|w| {
        let clean: String = w
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        !clean.is_empty() && !is_filler_word(&clean)
    })
}

fn is_filler_word(clean: &str) -> bool {
    rashy_core::russian::is_filler(clean)
        || rashy_core::arabic::is_filler(clean)
        || matches!(
        clean,
        "uh" | "um"
            | "erm"
            | "ah"
            | "oh"
            | "hmm"
            | "hm"
            | "like"
            | "can"
            | "could"
            | "would"
            | "you"
            | "please"
            | "hey"
            | "and"
            | "so"
            | "well"
            | "know"
            | "i"
            | "youre"
            | "were"
            | "just"
            | "want"
            | "to"
            | "what"
            | "whats"
            | "how"
            | "okay"
            | "ok"
            | "actually"
            | "the"
            | "a"
            | "an"
            | "on"
            | "in"
            | "at"
            | "of"
            | "as"
            | "is"
            | "it"
            | "have"
            | "my"
            | "this"
            | "that"
            | "thats"
            | "also"
            | "here"
            | "there"
            | "theres"
            | "but"
            | "if"
            | "or"
            | "for"
            | "with"
            | "nah"
            | "mean"
            | "meant"
            | "didnt"
            | "without"
            | "put"
            | "go"
            | "get"
            | "make"
            | "take"
            | "one"
            | "no"
            | "now"
            | "let"
            | "me"
            | "us"
            | "we"
            | "do"
            | "does"
            | "did"
            | "some"
            | "then"
            | "its"
            | "im"
            | "cool"
            | "nice"
            | "great"
            | "alright"
            | "all"
            | "right"
            | "yeah"
            | "yes"
            | "yep"
            | "yup"
            | "bro"
            | "man"
            | "yo"
            | "wait"
    )
}

/// DIVE3 §3.4: Grammar-guarded dormant wake-word classifier (inspired by Benson).
/// Distinguishes direct address (`"Rashy, open YouTube"`, `"Hey Rashy pause"`) from
/// third-person side-talk (`"the Rashy repo"`, `"this is Rashy"`, `"about Rashy"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DormantWakeDecision {
    /// Side talk or no wake word — remain dormant.
    None,
    /// Clear direct address with command payload ready to dispatch.
    Direct { command: String },
    /// Bare wake word alone (`"Rashy"`, `"Hey Rashy"`) — prompt/listen briefly without acting.
    AmbiguousBare,
}

pub fn classify_dormant_wake(transcript: &str, wake_word: &str) -> DormantWakeDecision {
    let wake = wake_word.trim().to_ascii_lowercase();
    if wake.is_empty() {
        return DormantWakeDecision::None;
    }
    let clean = transcript.trim().replace('’', "'");
    if clean.is_empty() {
        return DormantWakeDecision::None;
    }
    let low = clean.to_ascii_lowercase();
    let tokens: Vec<&str> = low.split_whitespace().collect();
    if tokens.is_empty() {
        return DormantWakeDecision::None;
    }

    // Strip optional polite vocative greeting ONLY at the very start of the utterance
    let mut start_idx = 0usize;
    if matches!(tokens[0].trim_matches([',', '.', '!', '?']), "hey" | "ok" | "okay" | "yo" | "hi" | "hello") {
        start_idx = 1;
    }
    let Some(candidate) = tokens.get(start_idx) else {
        return DormantWakeDecision::None;
    };
    let cand_word = candidate.trim_matches([',', '.', '!', '?', ':', ';', '"', '\'']);
    if cand_word != wake {
        // Wake word mentioned mid-sentence (e.g. "open the Rashy repo", "this is Rashy") -> side talk!
        return DormantWakeDecision::None;
    }

    // Bare wake word ("Rashy", "Hey Rashy.") -> AmbiguousBare
    if start_idx + 1 >= tokens.len() {
        return DormantWakeDecision::AmbiguousBare;
    }

    // Reject possessive or noun-compound side talk right after the wake word ("Rashy's repo", "Rashy repo is...")
    let next_tok = tokens[start_idx + 1].trim_matches([',', '.', '!', '?']);
    if candidate.ends_with("'s")
        || matches!(
            next_tok,
            "is" | "was" | "has" | "repo" | "project" | "app" | "branch" | "code" | "version" | "build"
        )
    {
        return DormantWakeDecision::None;
    }

    // Extract original-casing command payload after the wake token
    let orig_tokens: Vec<&str> = clean.split_whitespace().collect();
    let cmd = orig_tokens[start_idx + 1..]
        .join(" ")
        .trim_start_matches([',', ':', '-', ' '])
        .trim()
        .to_string();
    if cmd.is_empty() {
        DormantWakeDecision::AmbiguousBare
    } else {
        DormantWakeDecision::Direct { command: cmd }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_commands_do_not_start_a_task_while_they_are_spoken() {
        let mut steerer = IncrementalWordSteerer::new(3);
        for text in ["Could you ask the app to", "Could you ask the app to stop listening and hide the notch."] {
            assert!(!matches!(steerer.on_partial_adaptive(text, false).0, SteerDecision::EmitPartial { .. }), "{text}");
        }
        assert!(!steerer.has_started());
        // The rest of the sentence turned out to be a task.
        let (decision, _) = steerer.on_partial_adaptive("Hide the notch and open YouTube please.", false);
        assert!(matches!(decision, SteerDecision::EmitPartial { .. }), "{decision:?}");
    }

    #[test]
    fn wait_for_the_target_before_discarding_a_task() {
        let mut s = IncrementalWordSteerer::new(3);
        for text in ["don't do the ", "don't do the previous task ", "scratch that and "] {
            assert_eq!(s.on_partial(text, true), SteerDecision::None);
        }
        assert!(matches!(s.on_final("don't do the previous task"), SteerDecision::Finalize { .. }));
    }

    #[test]
    fn skips_pure_filler_initial_partial_and_fires_on_first_real_word() {
        let mut s = IncrementalWordSteerer::new(3);
        assert_eq!(s.on_partial("Uh, can you", false), SteerDecision::None);
        assert_eq!(s.on_partial("And you know", false), SteerDecision::None);
        assert_eq!(s.on_partial("And put this ", false), SteerDecision::None);
        assert_eq!(s.on_partial("Can you go ", false), SteerDecision::None);
        assert_eq!(s.on_partial("No one or ", false), SteerDecision::None);
        // Bare objectless verb waits 1 word for target ("Can you open" -> waits for "Paint")!
        assert_eq!(s.on_partial("Can you open ", false), SteerDecision::None);
        assert_eq!(s.on_partial("But can you open ", false), SteerDecision::None);
        assert_eq!(s.on_partial("Cool so can ", false), SteerDecision::None);
        assert_eq!(s.on_partial("Oh, can you ", false), SteerDecision::None);
        assert_eq!(s.on_partial("Okay, cool, cool. ", false), SteerDecision::None);
        // Subword "Do" is held until the next word starts ("Docs and")!
        assert_eq!(s.on_partial("Open Google Do", false), SteerDecision::None);
        let d = s.on_partial("Uh, can you open YouTube and", false);
        assert!(matches!(
            d,
            SteerDecision::EmitPartial {
                is_initial: true,
                word_count: 5,
                ..
            }
        ));

        // Drawing command fires immediately once real shape word appears!
        let mut s2 = IncrementalWordSteerer::new(3);
        assert_eq!(s2.on_partial("And put this ", false), SteerDecision::None);
        let d2 = s2.on_partial("And put this inside a circle ", false);
        assert!(matches!(
            d2,
            SteerDecision::EmitPartial {
                is_initial: true,
                word_count: 6,
                ..
            }
        ));
    }

    #[test]
    fn uneven_decoder_bursts_keep_three_word_boundaries() {
        let mut s = IncrementalWordSteerer::new(3);
        let mut parts = Vec::new();
        for text in ["Open", "Open YouTube and go to", "Open YouTube and go to his channel and find music"] {
            while let SteerDecision::EmitPartial { word_count, delta, .. } = s.on_partial(text, false) {
                parts.push((word_count, delta));
            }
        }
        assert_eq!(parts, vec![(3,"Open YouTube and".into()),(6,"go to his".into()),(9,"channel and find".into())]);
        assert!(matches!(s.on_final("Open YouTube and go to his channel and find music"),
            SteerDecision::Finalize { delta: Some(tail), .. } if tail == "music"));
    }

    #[test]
    fn steers_every_three_words_like_open_youtube_and_go_to_mrbeast() {
        let mut s = IncrementalWordSteerer::new(3);
        assert_eq!(s.on_partial("open", false), SteerDecision::None);
        assert_eq!(s.on_partial("open youtube", false), SteerDecision::None);
        // Without trailing word/punctuation, "and" may still be a subword stem -> waits for next token
        assert_eq!(s.on_partial("open youtube and", false), SteerDecision::None);

        let d1 = s.on_partial("open youtube and go", false);
        assert_eq!(
            d1,
            SteerDecision::EmitPartial {
                full: "open youtube and".into(),
                delta: "open youtube and".into(),
                word_count: 3,
                is_initial: true,
            }
        );

        assert_eq!(s.on_partial("open youtube and go to", false), SteerDecision::None);
        assert_eq!(s.on_partial("open youtube and go to mrbeast", false), SteerDecision::None);

        let d2 = s.on_partial("open youtube and go to mrbeast videos", false);
        assert_eq!(
            d2,
            SteerDecision::EmitPartial {
                full: "open youtube and go to mrbeast".into(),
                delta: "go to mrbeast".into(),
                word_count: 6,
                is_initial: false,
            }
        );

        let fin = s.on_final("open youtube and go to mrbeast videos");
        assert_eq!(
            fin,
            SteerDecision::Finalize {
                full: "open youtube and go to mrbeast videos".into(),
                delta: Some("videos".into()),
                word_count: 7,
                is_initial: false,
            }
        );
    }

    #[test]
    fn enter_confirms_once_but_a_second_command_still_runs() {
        let mut s = IncrementalWordSteerer::new(3);
        s.on_partial("open the browser ", true);
        assert_eq!(s.on_final("open the browser"), SteerDecision::None);
        assert!(matches!(s.on_final("open the browser"), SteerDecision::Finalize { is_initial: true, .. }));
    }

    #[test]
    fn arabic_speech_follows_the_same_policy() {
        for (text, signal) in [
            ("توقف.", SteerSignal::Stop),
            ("انتظر، ليس هذا", SteerSignal::Hold),
            ("وبعدين افتح WhatsApp", SteerSignal::AppendDependency),
            ("بينما يتحمل افتح Spotify", SteerSignal::ParallelPrep),
            ("يعني ممكن", SteerSignal::PrepareSession),
            ("افتح", SteerSignal::PrepareSession),
            ("افتح الحاسبة.", SteerSignal::DirectLocal),
            ("انزل لتحت.", SteerSignal::DirectLocal),
            ("افتح الإعدادات.", SteerSignal::Speech),
            ("ارسم بيت", SteerSignal::Speech),
        ] {
            assert_eq!(classify_speech_signal(text), signal, "{text}");
        }
        let mut s = IncrementalWordSteerer::new(3);
        assert_eq!(s.on_partial("انسى المهمة السابقة، ", false), SteerDecision::None);
    }

    #[test]
    fn russian_speech_follows_the_same_policy() {
        for (text, signal) in [
            ("Стоп.", SteerSignal::Stop),
            ("Подожди, не то", SteerSignal::Hold),
            ("А потом открой WhatsApp", SteerSignal::AppendDependency),
            ("Пока грузится, открой Spotify", SteerSignal::ParallelPrep),
            ("Ну, можешь", SteerSignal::PrepareSession),
            ("Можешь открыть... открой", SteerSignal::Speech),
            ("Открой", SteerSignal::PrepareSession),
            ("Открой калькулятор.", SteerSignal::DirectLocal),
            ("Прокрути вниз.", SteerSignal::DirectLocal),
            ("Открой настройки.", SteerSignal::Speech),
            ("Нарисуй дом", SteerSignal::Speech),
        ] {
            assert_eq!(classify_speech_signal(text), signal, "{text}");
        }
        let mut s = IncrementalWordSteerer::new(3);
        assert_eq!(s.on_partial("Забудь предыдущую задачу, ", false), SteerDecision::None);
        assert_eq!(s.on_partial("Не надо закрывать окно ", false), SteerDecision::None);
        // The model still gets the original words.
        assert!(matches!(s.on_partial("Нарисуй дом с красной ", false),
            SteerDecision::EmitPartial { full, .. } if full == "Нарисуй дом с"));
    }

    #[test]
    fn indonesian_stop_phrases_follow_the_same_policy() {
        for (text, signal) in [
            ("Berhenti.", SteerSignal::Stop),
            ("Batal", SteerSignal::Stop),
            ("Hentikan semuanya!", SteerSignal::Stop),
            ("Tunggu dulu", SteerSignal::Hold),
            ("Jangan tutup jendela ini", SteerSignal::Speech),
            ("Berhenti berlangganan channel ini", SteerSignal::Speech),
        ] {
            assert_eq!(classify_speech_signal(text), signal, "{text}");
        }
        let mut s = IncrementalWordSteerer::new(3);
        assert_eq!(s.on_partial("Batalkan tugas sebelumnya, ", false), SteerDecision::None);
        // The model gets the user's own words, including "jangan".
        assert!(matches!(s.on_partial("Jangan tutup jendela ini ", false),
            SteerDecision::EmitPartial { full, .. } if full == "Jangan tutup jendela"));
    }

    #[test]
    fn typing_mode_waits_for_word_boundary() {
        let mut s = IncrementalWordSteerer::new(3);
        // "open youtube an" has only 2 complete words until space is pressed
        assert_eq!(s.on_partial("open youtube an", true), SteerDecision::None);
        let d = s.on_partial("open youtube and ", true);
        assert!(matches!(d, SteerDecision::EmitPartial { word_count: 3, .. }));
    }

    #[test]
    fn adaptive_policy_handles_stop_hold_filler_prep_two_word_launch_and_dependencies() {
        let mut s = IncrementalWordSteerer::new(3);
        // Filler triggers PrepareSession once without spending a planning turn
        let (d0, sig0) = s.on_partial_adaptive("Uh, can you ", false);
        assert_eq!(sig0, SteerSignal::PrepareSession);
        assert!(matches!(d0, SteerDecision::PrepareSession { .. }));
        // Second filler update coalesces cleanly
        let (d0b, _) = s.on_partial_adaptive("Uh, can you please ", false);
        assert_eq!(d0b, SteerDecision::None);

        // Complete 2-word local command dispatches BEFORE 3 words once boundary arrives!
        let mut s2 = IncrementalWordSteerer::new(3);
        let (d1, sig1) = s2.on_partial_adaptive("Open Calculator.", false);
        assert_eq!(sig1, SteerSignal::DirectLocal);
        assert!(matches!(
            d1,
            SteerDecision::EmitPartial {
                word_count: 2,
                is_initial: true,
                ..
            }
        ));

        // Stop & Hold bypass word stride immediately
        assert_eq!(classify_speech_signal("Stop"), SteerSignal::Stop);
        assert_eq!(classify_speech_signal("Wait, pause it"), SteerSignal::Hold);
        assert_eq!(classify_speech_signal("Actually use Chrome"), SteerSignal::Hold);
        assert_eq!(
            classify_speech_signal("And then open WhatsApp"),
            SteerSignal::AppendDependency
        );
        assert_eq!(
            classify_speech_signal("While that loads open Spotify"),
            SteerSignal::ParallelPrep
        );

        // Conversational filler before scratch/discard or incomplete clause starters must NOT fire premature partials!
        let mut s3 = IncrementalWordSteerer::new(3);
        assert_eq!(s3.on_partial("Okay okay scratch this ", false), SteerDecision::None);
        assert_eq!(s3.on_partial("Make sure the ", false), SteerDecision::None);
        assert_eq!(s3.on_partial("Okay now built ", false), SteerDecision::None);
        let d_real = s3.on_partial("Okay now built two boxes ", false);
        assert!(matches!(d_real, SteerDecision::EmitPartial { .. }));
    }

    #[test]
    fn dormant_wake_guard_distinguishes_direct_address_from_side_talk() {
        assert_eq!(
            classify_dormant_wake("Rashy, open YouTube", "rashy"),
            DormantWakeDecision::Direct {
                command: "open YouTube".into()
            }
        );
        assert_eq!(
            classify_dormant_wake("Hey Rashy pause the video", "rashy"),
            DormantWakeDecision::Direct {
                command: "pause the video".into()
            }
        );
        assert_eq!(
            classify_dormant_wake("Hey Rashy.", "rashy"),
            DormantWakeDecision::AmbiguousBare
        );
        // Side talk & third-person references stay dormant!
        for side in [
            "push the Rashy repo to GitHub",
            "this is Rashy running",
            "Rashy is really fast now",
            "Rashy branch has twenty commits",
            "what about Rashy",
        ] {
            assert_eq!(
                classify_dormant_wake(side, "rashy"),
                DormantWakeDecision::None,
                "should ignore side talk: {side}"
            );
        }
    }

    #[test]
    fn d41_emits_equal_length_and_shortened_replacements_and_monotonic_final_revision() {
        let mut s = IncrementalWordSteerer::new(3);
        let (d1, _) = s.on_partial_adaptive("Go to X.", false);
        assert!(matches!(d1, SteerDecision::EmitPartial { ref full, .. } if full == "Go to X."));
        assert_eq!(s.revision(), 1);

        // Equal-length target replacement emits immediately with strictly higher revision!
        let (d2, _) = s.on_partial_adaptive("Go to Excalidraw.", false);
        assert!(matches!(d2, SteerDecision::EmitPartial { ref full, .. } if full == "Go to Excalidraw."));
        assert_eq!(s.revision(), 2);

        // Shortened hypothesis also emits immediately!
        let (d3, _) = s.on_partial_adaptive("Open Docs.", false);
        assert!(matches!(d3, SteerDecision::EmitPartial { ref full, .. } if full == "Open Docs."));
        assert_eq!(s.revision(), 3);

        // Unchanged final still allocates revision 4 BEFORE resetting, with text_changed = false!
        let fin_same = s.finalize_utterance("Open Docs.").unwrap();
        assert_eq!(fin_same.revision, 4);
        assert!(!fin_same.text_changed);
        assert_eq!(s.revision(), 0); // reset happened AFTER revision allocation

        // Changed final after multiple partials allocates strictly higher revision too!
        let mut s2 = IncrementalWordSteerer::new(3);
        let _ = s2.on_partial_adaptive("Open YouTube and show", false);
        let _ = s2.on_partial_adaptive("Open YouTube and show my channels", false);
        let rev_before_final = s2.revision();
        assert!(rev_before_final >= 1);
        let fin_chg = s2
            .finalize_utterance("Open YouTube and show my channels list")
            .unwrap();
        assert_eq!(fin_chg.revision, rev_before_final + 1);
        assert!(fin_chg.text_changed);
    }

    #[test]
    fn d41_agreement_across_hypotheses_releases_short_local_scroll_without_punctuation() {
        let mut s = IncrementalWordSteerer::new(3);
        // First time without trailing space/punct: waits one frame to confirm closed clause
        let (d1, _) = s.on_partial_adaptive("Scroll down", false);
        assert_eq!(d1, SteerDecision::None);
        // Second identical hypothesis confirms agreement -> dispatches early!
        let (d2, sig2) = s.on_partial_adaptive("Scroll down", false);
        assert_eq!(sig2, SteerSignal::DirectLocal);
        assert!(matches!(d2, SteerDecision::EmitPartial { ref full, .. } if full == "Scroll down"));
    }

    #[test]
    fn quality_gate_holds_asr_noise_but_keeps_clear_commands() {
        for noise in [
            "Okay, from the",
            "Hello, hello.",
            "Welcome to the",
            "This is what's happening to all of you.",
            "Stay from WhatsApp and me.",
            "Thank you.",
            "from telegram",
            "Okay",
            "I.",
        ] {
            let q = assess_utterance(noise, None);
            assert!(!q.accepted(), "noise must be held: {noise} ({:?})", q.verdict);
        }
        for command in [
            "Stop",
            "stop",
            "Stop.",
            "Hide the notch",
            "Mute",
            "mute",
            "Pause it",
            "Scroll down",
            "Open WhatsApp",
            "Open whatsapp in doc",
            "Open your tube",
            "Open Google Docs",
            "Minimize the YouTube screen and make it left-side down.",
            "Make it full screen",
            "Play some tamil songs on youtube",
            "Type who is this",
            "click full screen it is YouTube",
            "WhatsApp",
            "No, use blue instead",
            "Да.",
            "Открой калькулятор.",
            "Buka YouTube",
        ] {
            let q = assess_utterance(command, None);
            assert!(q.accepted(), "clear command must pass: {command} ({:?})", q.verdict);
        }
        assert_eq!(assess_utterance("Okay, from the", None).verdict, UtteranceVerdict::NoCommandCue);
        assert_eq!(assess_utterance("Hello, hello.", None).verdict, UtteranceVerdict::NoCommandCue);
        assert_eq!(assess_utterance("Okay", None).verdict, UtteranceVerdict::TooShort);
        assert_eq!(assess_utterance("I.", None).verdict, UtteranceVerdict::TooShort);
        assert_eq!(assess_utterance("", None).verdict, UtteranceVerdict::Empty);
    }

    #[test]
    fn quality_gate_enforces_optional_confidence_but_never_drops_exact_commands() {
        let low = assess_utterance("Minimize the YouTube screen and make it left-side down.", Some(0.20));
        assert_eq!(low.verdict, UtteranceVerdict::LowConfidence);
        assert!(!low.accepted());
        let confident = assess_utterance("Minimize the YouTube screen and make it left-side down.", Some(0.80));
        assert!(confident.accepted());
        for exact in ["Stop", "Hide the notch", "Mute", "Pause it", "Scroll down", "Open WhatsApp", "Wait"] {
            let q = assess_utterance(exact, Some(0.05));
            assert!(q.accepted(), "exact command must bypass confidence: {exact}");
            assert!(q.exact_command, "{exact}");
        }
    }

    #[test]
    fn looks_unfinished_flags_dangling_phrases_only() {
        for unfinished in [
            "Open the",
            "Minimize the YouTube screen and",
            "Search for",
            "open whatsapp in",
            "Show me where",
            "Открой",
        ] {
            assert!(looks_unfinished(unfinished), "{unfinished}");
        }
        for complete in [
            "Open WhatsApp",
            "Stop",
            "Scroll down",
            "Play some tamil songs on youtube",
            "Make it full screen",
        ] {
            assert!(!looks_unfinished(complete), "{complete}");
        }
    }

    #[test]
    fn coalescer_merges_rapid_follow_ups_into_the_same_session_with_a_controllable_clock() {
        let mut c = UtteranceCoalescer::new();
        let first = c.commit("Open YouTube", 10, 1_000);
        assert_eq!(
            first,
            CoalescedFinal { text: "Open YouTube".into(), session: 10, merged: false }
        );
        // 400 ms later: continuation extends the same session.
        let merged = c.commit("and search for lofi", 11, 1_400);
        assert_eq!(
            merged,
            CoalescedFinal { text: "Open YouTube and search for lofi".into(), session: 10, merged: true }
        );
        // Inside the window but an independent command (even a repeat) stays separate.
        let repeat = c.commit("Open YouTube and search for lofi", 12, 1_600);
        assert!(!repeat.merged);
        assert_eq!(repeat.session, 12);
        let other = c.commit("Minimize the YouTube window", 13, 1_900);
        assert!(!other.merged);
        assert_eq!(other.session, 13);
        // After the window a follow-up always starts a fresh session.
        let late = c.commit("and play music", 14, 1_900 + COALESCE_WINDOW_MS + 1);
        assert!(!late.merged);
        assert_eq!(late.session, 14);
    }

    #[test]
    fn coalescer_handles_restatements_extensions_shortened_repeats_and_fragments() {
        // Re-statement after mis-hearing: newer (corrected) attempt wins, same session.
        let mut restate = UtteranceCoalescer::new();
        assert!(!restate.commit("Play some tumble songs on YouTube.", 21, 0).merged);
        let fixed = restate.commit("Play some tamil songs on youtube", 22, 700);
        assert!(fixed.merged);
        assert_eq!(fixed.text, "Play some tamil songs on youtube");
        assert_eq!(fixed.session, 21);

        // Extension.
        let mut ext = UtteranceCoalescer::new();
        assert!(!ext.commit("Play some tamil", 40, 0).merged);
        let extended = ext.commit("Play some tamil songs on youtube", 41, 600);
        assert!(extended.merged);
        assert_eq!(extended.text, "Play some tamil songs on youtube");

        // Shortened repeat of the previous goal.
        let mut short = UtteranceCoalescer::new();
        assert!(!short.commit("Make it full screen", 30, 0).merged);
        let shortened = short.commit("It full screen", 31, 500);
        assert!(shortened.merged);
        assert_eq!(shortened.text, "Make it full screen");
        assert_eq!(shortened.session, 30);

        // Dangling previous goal + continuation fragment.
        let mut dangling = UtteranceCoalescer::new();
        assert!(!dangling.commit("Minimize the YouTube screen and", 50, 0).merged);
        let cont = dangling.commit("make it left-side down", 51, 400);
        assert!(cont.merged);
        assert_eq!(cont.text, "Minimize the YouTube screen and make it left-side down");

        // Short fragment without a command verb appends; a verb-starting fragment stays separate.
        let mut frag = UtteranceCoalescer::new();
        assert!(!frag.commit("Open WhatsApp", 60, 0).merged);
        let in_docs = frag.commit("in docs", 61, 300);
        assert!(in_docs.merged);
        assert_eq!(in_docs.text, "Open WhatsApp in docs");
        let unrelated_verb = frag.commit("open telegram", 62, 700);
        assert!(!unrelated_verb.merged);
        assert_eq!(unrelated_verb.session, 62);

        // preview_merge never mutates; clear() resets after Stop / app commands.
        let mut c = UtteranceCoalescer::new();
        c.commit("Open YouTube", 70, 0);
        assert!(c.preview_merge("and open docs", 300).is_some());
        assert_eq!(c.last_text(), Some("Open YouTube"));
        c.clear();
        let after_clear = c.commit("play some music", 71, 350);
        assert!(!after_clear.merged);
        assert_eq!(after_clear.session, 71);
    }
}
