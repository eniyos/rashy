//! Dive 3 Phase 4 cache-safe per-model prompt profiles and opt-in 1-turn stuck escalation.
//!
//! Keeps the shared `SYSTEM_PROMPT` prefix byte-for-byte identical across turns so Anthropic /
//! OpenAI / Gemini prompt caches stay hot, while appending at most a concise (<= 220 token)
//! family addendum tuned for cheap low-reasoning models (`GPT-6 Luna Low`, `Gemini Helium Low`,
//! `Claude Haiku`, and local VLMs like `Qwen3-VL`).

use rashy_core::{ProviderKind, ReasoningEffort};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFamily {
    Gpt6LunaLow,
    GeminiHeliumLow,
    ClaudeHaiku,
    LocalVlm,
    Standard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPromptProfile {
    pub family: ModelFamily,
    pub label: &'static str,
    pub prefer_set_of_mark: bool,
    pub addendum: &'static str,
}

impl ModelPromptProfile {
    pub fn for_model(provider: &ProviderKind, model: &str, effort: ReasoningEffort) -> Self {
        let m = model.trim().to_ascii_lowercase();
        let is_low = effort == ReasoningEffort::Low;

        if m.contains("luna") || (matches!(provider, ProviderKind::Codex | ProviderKind::OpenAiByok) && is_low && (m.contains("mini") || m.contains("nano") || m.contains("gpt-6"))) {
            return Self {
                family: ModelFamily::Gpt6LunaLow,
                label: "GPT-6 Luna Low",
                prefer_set_of_mark: true,
                addendum: "\n[PROFILE: GPT-6 LUNA LOW]\n- Prefer compact multi-step JSON batches for deterministic sequences (menu paths, typing, hotkeys, known-id clicks); keep vision-dependent coordinate clicks one per turn. Attach optional `expect_text`/`expect_window` checks after risky clicks so failures stop immediately.\n- When asked to click, type, or operate an app on screen, ALWAYS emit the actual tool actions first — NEVER answer from mental math or claim done without executing the requested UI actions.\n- For visual fallbacks, pick numbered Set-of-Mark badges (`click {\"number\":7}`) or exact UIA IDs instead of estimating pixels.\n- Keep `thought` <= 12 words (or omit on trivial clicks/games).",
            };
        }

        if m.contains("helium") || (matches!(provider, ProviderKind::Antigravity | ProviderKind::GeminiByok) && is_low && m.contains("flash")) {
            return Self {
                family: ModelFamily::GeminiHeliumLow,
                label: "Gemini Helium Low",
                prefer_set_of_mark: true,
                addendum: "\n[PROFILE: GEMINI HELIUM LOW]\n- Output strictly ONE raw JSON object with valid double-quoted keys (no markdown fences, no commentary).\n- Always read `LAYER: Dialog/Sheet/Menu` nodes FIRST before touching underlying window controls.\n- Never repeat a failed click ID; use Set-of-Mark badge numbers (`click {\"number\":N}`) or `screenshot {\"resolution\":\"360p\",\"som\":true}` if a control is missing.",
            };
        }

        if m.contains("haiku") || (matches!(provider, ProviderKind::Claude | ProviderKind::AnthropicByok) && is_low) {
            return Self {
                family: ModelFamily::ClaudeHaiku,
                label: "Claude Haiku / Low",
                prefer_set_of_mark: true,
                addendum: "\n[PROFILE: CLAUDE HAIKU]\n- Keep plans crisp and batched; rely on live UIA IDs and Set-of-Mark badge numbers rather than coordinate math.\n- Stop and report truthfully if a control is missing or protected.",
            };
        }

        if m.contains("qwen") || m.contains("llava") || m.contains("internvl") || m.contains("local") || m.contains("ollama") {
            return Self {
                family: ModelFamily::LocalVlm,
                label: "Local VLM",
                prefer_set_of_mark: true,
                addendum: "\n[PROFILE: LOCAL VLM]\n- Emit ONE short JSON action object only. Prefer UIA `id` or Set-of-Mark `number` (`{\"tool\":\"click\",\"args\":{\"number\":3}}`) over raw x/y guesses.",
            };
        }

        Self {
            family: ModelFamily::Standard,
            label: "Standard",
            prefer_set_of_mark: false,
            addendum: "",
        }
    }

    /// Appends the model-specific addendum strictly AFTER the shared `base_prompt` so
    /// prefix-based KV/prompt caches remain 100% intact.
    pub fn build_system_prompt(&self, base_prompt: &str) -> String {
        if self.addendum.is_empty() {
            base_prompt.to_string()
        } else {
            let mut out = String::with_capacity(base_prompt.len() + self.addendum.len());
            out.push_str(base_prompt);
            out.push_str(self.addendum);
            out
        }
    }
}

/// Generous first-turn goal-length gate: the fast model takes the first planning turn only when
/// the final goal is at most this many characters (~50 words). Long dictations, essays and
/// complex multi-clause specs stay on the configured strong model.
pub const MAX_FAST_FIRST_TURN_GOAL_CHARS: usize = 280;

/// Inputs that decide whether a model turn can take the cheap/fast route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteContext<'a> {
    pub base_model: &'a str,
    pub base_effort: ReasoningEffort,
    pub fast_model: &'a str,
    pub enabled: bool,
    /// At least one model turn already happened for this task.
    pub plan_established: bool,
    /// A local fast-path action already executed with an observed effect and the task is
    /// continuing (e.g. a local launch followed by trailing work): the next model turn is a
    /// plain continuation, not first-turn planning.
    pub verified_local_action: bool,
    /// Routine single-step tool turn: final speech, no pending images, not a canvas/vision app.
    pub routine_single_step: bool,
    /// The next step needs fresh vision (canvas drawing, screenshots, unknown layout).
    pub needs_vision: bool,
    /// The previous action produced no observed effect (DOM, pixels, window state).
    pub recent_no_effect: bool,
    pub consecutive_stuck: usize,
    /// An escalation turn is already armed for this step.
    pub escalated: bool,
    /// `fast_first_turn` toggle is on: the first planning turn may take the fast model.
    pub fast_first_turn_enabled: bool,
    /// The user has finished speaking (never route partial speech to the fast model).
    pub input_is_final: bool,
    /// A fresh, non-excluded UIA DOM snapshot is available for text-only first-turn planning.
    pub fresh_dom: bool,
    /// The current snapshot is a game surface (chess/timed game) that needs strong planning.
    pub game_snapshot: bool,
    /// The final goal is within [`MAX_FAST_FIRST_TURN_GOAL_CHARS`].
    pub goal_within_fast_limit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRoute {
    pub model: String,
    pub effort: ReasoningEffort,
    pub is_fast: bool,
    /// True when the first planning turn took the fast model through the fast-first-turn gate.
    pub fast_first_turn: bool,
}

/// Routing decision table: fast only for routine, non-vision steps with no recent
/// no-effect/stall. Established plans and verified local continuations keep the existing
/// fast-step route; the first planning turn (plan not established, no verified local action)
/// may take the fast model only when `fast_first_turn_enabled`, the user finished speaking,
/// a fresh text DOM exists, the snapshot is not a game, the goal is within the generous length
/// gate, and an effective fast model differs from the configured model. Otherwise the
/// configured strong route serves the turn.
pub fn route_turn(ctx: &RouteContext<'_>) -> TurnRoute {
    let base = TurnRoute {
        model: ctx.base_model.trim().to_string(),
        effort: ctx.base_effort,
        is_fast: false,
        fast_first_turn: false,
    };
    let fast_model = ctx.fast_model.trim();
    let fast_model_differs = !fast_model.is_empty()
        && !fast_model.eq_ignore_ascii_case(ctx.base_model.trim());
    let planning_first_turn = !ctx.plan_established && !ctx.verified_local_action;
    let fast_first_turn = planning_first_turn
        && fast_model_differs
        && ctx.fast_first_turn_enabled
        && ctx.input_is_final
        && ctx.fresh_dom
        && !ctx.game_snapshot
        && ctx.goal_within_fast_limit;
    if !ctx.enabled
        || ctx.escalated
        || !ctx.routine_single_step
        || ctx.needs_vision
        || ctx.recent_no_effect
        || ctx.consecutive_stuck > 0
    {
        return base;
    }
    if planning_first_turn && !fast_first_turn {
        return base;
    }
    if fast_model_differs {
        return TurnRoute {
            model: fast_model.to_string(),
            effort: ctx.base_effort,
            is_fast: true,
            fast_first_turn,
        };
    }
    if ctx.base_effort != ReasoningEffort::Low {
        return TurnRoute {
            model: base.model,
            effort: ReasoningEffort::Low,
            is_fast: true,
            fast_first_turn: false,
        };
    }
    base
}

/// After this many failed/rejected fast turns in one run the fast route is disabled for the
/// rest of the run, so routing can never alternate fast↔strong indefinitely.
pub const MAX_FAST_FAILURES_PER_RUN: usize = 3;

/// Tracks consecutive stuck turns (`stale_target`, parse error, or repeated no-progress action)
/// and triggers **exactly one** recovery turn on `stuck_escalation_model` before returning
/// immediately to the cheap default model (DIVE3 §3.4). Also tracks failed fast turns so the
/// next turn returns to the configured strong route (bounded per run).
#[derive(Debug, Default, Clone)]
pub struct EscalationTracker {
    consecutive_stuck: usize,
    escalated_turns_used: usize,
    escalate_next: bool,
    max_escalations_per_run: usize,
    fast_failures: usize,
    fast_cooldown: bool,
    fast_exhausted: bool,
}

impl EscalationTracker {
    pub fn new(max_escalations_per_run: usize) -> Self {
        Self {
            consecutive_stuck: 0,
            escalated_turns_used: 0,
            escalate_next: false,
            max_escalations_per_run,
            fast_failures: 0,
            fast_cooldown: false,
            fast_exhausted: false,
        }
    }

    /// Record a failed or rejected fast turn: the upcoming turn must stay on the configured
    /// strong route. After [`MAX_FAST_FAILURES_PER_RUN`] failures the fast route stays off for
    /// the rest of the run. Kept separate from the stuck-escalation counter so
    /// `auto_escalate_on_stuck` / `stuck_escalation_model` still compose on their own schedule.
    pub fn record_fast_failure(&mut self) {
        self.fast_failures += 1;
        if self.fast_failures >= MAX_FAST_FAILURES_PER_RUN {
            self.fast_exhausted = true;
        } else {
            self.fast_cooldown = true;
        }
    }

    pub fn fast_failures(&self) -> usize {
        self.fast_failures
    }

    pub fn fast_exhausted(&self) -> bool {
        self.fast_exhausted
    }

    /// True when fast routing must be suppressed for the upcoming turn (one-turn cooldown
    /// after a failed fast turn, or exhausted fast budget for the rest of the run). Consumes
    /// the one-turn cooldown.
    pub fn take_fast_turn_suppression(&mut self) -> bool {
        let cooldown = std::mem::take(&mut self.fast_cooldown);
        cooldown || self.fast_exhausted
    }

    /// Record a failed / stale / repeated no-progress turn. After 2 consecutive stuck turns
    /// (and if an escalation model is configured), arms a single recovery escalation turn.
    pub fn record_stuck(&mut self, escalation_model: &str) -> bool {
        self.record_stuck_with(escalation_model, false)
    }

    /// Like `record_stuck`, but `auto_escalate_low` also arms a one-turn recovery at higher
    /// reasoning effort (Low -> Medium on the same model) when no escalation model is set.
    pub fn record_stuck_with(&mut self, escalation_model: &str, auto_escalate_low: bool) -> bool {
        self.consecutive_stuck += 1;
        if (auto_escalate_low || !escalation_model.trim().is_empty())
            && self.consecutive_stuck >= 2
            && self.escalated_turns_used < self.max_escalations_per_run
        {
            self.escalate_next = true;
            return true;
        }
        false
    }

    pub fn consecutive_stuck(&self) -> usize {
        self.consecutive_stuck
    }

    pub fn escalated_turns_used(&self) -> usize {
        self.escalated_turns_used
    }

    /// Record real forward progress, resetting the stuck streak immediately.
    pub fn record_progress(&mut self) {
        self.consecutive_stuck = 0;
        self.escalate_next = false;
    }

    /// Resolves the model ID to use for the upcoming turn. If an escalation turn is armed,
    /// consumes it immediately so the *following* turn drops right back to `base_model`.
    pub fn select_turn_model<'a>(&mut self, base_model: &'a str, escalation_model: &'a str) -> (&'a str, bool) {
        let esc = escalation_model.trim();
        if self.escalate_next && !esc.is_empty() && !esc.eq_ignore_ascii_case(base_model.trim()) {
            self.escalate_next = false;
            self.consecutive_stuck = 0;
            self.escalated_turns_used += 1;
            return (esc, true);
        }
        (base_model, false)
    }

    /// Full escalation route decision: an armed escalation turn uses the configured escalation
    /// model when set, or otherwise (for low-effort models with auto-escalation enabled) raises
    /// the same model's effort to Medium for exactly one recovery turn.
    pub fn select_turn_route(
        &mut self,
        base_model: &str,
        base_effort: ReasoningEffort,
        escalation_model: &str,
    ) -> (String, ReasoningEffort, bool) {
        let esc = escalation_model.trim();
        if self.escalate_next && !esc.is_empty() && !esc.eq_ignore_ascii_case(base_model.trim()) {
            self.escalate_next = false;
            self.consecutive_stuck = 0;
            self.escalated_turns_used += 1;
            return (esc.to_string(), base_effort, true);
        }
        if self.escalate_next && base_effort == ReasoningEffort::Low && esc.is_empty() {
            self.escalate_next = false;
            self.consecutive_stuck = 0;
            self.escalated_turns_used += 1;
            return (base_model.trim().to_string(), ReasoningEffort::Medium, true);
        }
        if self.escalate_next && !esc.is_empty() {
            // Escalation model equals base model: still consume the armed turn.
            self.escalate_next = false;
            self.consecutive_stuck = 0;
            self.escalated_turns_used += 1;
            return (base_model.trim().to_string(), base_effort, true);
        }
        if self.escalate_next {
            // Armed but no applicable escalation for this effort/model; consume it cleanly.
            self.escalate_next = false;
            self.consecutive_stuck = 0;
        }
        (base_model.to_string(), base_effort, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_shared_prompt_prefix_for_prompt_caching() {
        let base = "BASE SYSTEM PROMPT";
        for (prov, model, effort, fam) in [
            (ProviderKind::Codex, "gpt-6-luna", ReasoningEffort::Low, ModelFamily::Gpt6LunaLow),
            (ProviderKind::Antigravity, "gemini-helium", ReasoningEffort::Low, ModelFamily::GeminiHeliumLow),
            (ProviderKind::Claude, "claude-haiku-5-5", ReasoningEffort::Low, ModelFamily::ClaudeHaiku),
            (ProviderKind::OpenAiByok, "qwen3-vl-8b", ReasoningEffort::Low, ModelFamily::LocalVlm),
            (ProviderKind::Codex, "gpt-6-pro", ReasoningEffort::High, ModelFamily::Standard),
        ] {
            let prof = ModelPromptProfile::for_model(&prov, model, effort);
            assert_eq!(prof.family, fam);
            let full = prof.build_system_prompt(base);
            assert!(full.starts_with(base), "cache prefix must stay byte-identical");
            assert!(prof.addendum.len() < 700, "addendum must stay compact");
        }
    }

    #[test]
    fn fast_step_routing_decision_table_never_risks_vision_or_stalled_turns() {
        let ctx = |enabled, established, routine, vision, no_effect, stuck, escalated, effort, fast_model| RouteContext {
            base_model: "openai/gpt-6.3-astra",
            base_effort: effort,
            fast_model,
            enabled,
            plan_established: established,
            verified_local_action: false,
            routine_single_step: routine,
            needs_vision: vision,
            recent_no_effect: no_effect,
            consecutive_stuck: stuck,
            escalated,
            fast_first_turn_enabled: true,
            input_is_final: true,
            fresh_dom: true,
            game_snapshot: false,
            goal_within_fast_limit: true,
        };
        // Routine established turn at high effort drops to Low on the same model.
        let r = route_turn(&ctx(true, true, true, false, false, 0, false, ReasoningEffort::High, ""));
        assert!(r.is_fast);
        assert!(!r.fast_first_turn);
        assert_eq!(r.model, "openai/gpt-6.3-astra");
        assert_eq!(r.effort, ReasoningEffort::Low);
        // Configured fast model wins on routine turns (effort preserved).
        let r = route_turn(&ctx(true, true, true, false, false, 0, false, ReasoningEffort::High, "openai/gpt-6.3-mini"));
        assert!(r.is_fast);
        assert_eq!(r.model, "openai/gpt-6.3-mini");
        assert_eq!(r.effort, ReasoningEffort::High);
        // Strong route cases: disabled, not routine, needs vision, recent no-effect, stuck, escalated.
        let base = |r: &TurnRoute| {
            assert!(!r.is_fast, "{r:?}");
            assert!(!r.fast_first_turn, "{r:?}");
            assert_eq!(r.model, "openai/gpt-6.3-astra");
            assert_eq!(r.effort, ReasoningEffort::High);
        };
        base(&route_turn(&ctx(false, true, true, false, false, 0, false, ReasoningEffort::High, "fast")));
        base(&route_turn(&ctx(true, true, false, false, false, 0, false, ReasoningEffort::High, "fast")));
        base(&route_turn(&ctx(true, true, true, true, false, 0, false, ReasoningEffort::High, "fast")));
        base(&route_turn(&ctx(true, true, true, false, true, 0, false, ReasoningEffort::High, "fast")));
        base(&route_turn(&ctx(true, true, true, false, false, 1, false, ReasoningEffort::High, "fast")));
        base(&route_turn(&ctx(true, true, true, false, false, 0, true, ReasoningEffort::High, "fast")));
        // Already at Low with no fast model: nothing cheaper exists, stay on the base route.
        let r = route_turn(&ctx(true, true, true, false, false, 0, false, ReasoningEffort::Low, ""));
        assert!(!r.is_fast);
        assert_eq!(r.effort, ReasoningEffort::Low);
    }

    #[test]
    fn verified_local_action_allows_the_fast_route_for_a_plain_continuation_turn() {
        let ctx = |verified_local: bool, routine: bool, vision: bool, no_effect: bool, stuck: usize, escalated: bool| RouteContext {
            base_model: "google/gemini-4-neon",
            base_effort: ReasoningEffort::Low,
            fast_model: "openai/gpt-6-luna",
            enabled: true,
            plan_established: false,
            verified_local_action: verified_local,
            routine_single_step: routine,
            needs_vision: vision,
            recent_no_effect: no_effect,
            consecutive_stuck: stuck,
            escalated,
            // Isolate the RASA-21 continuation route from the new first-turn planning gate.
            fast_first_turn_enabled: false,
            input_is_final: true,
            fresh_dom: true,
            game_snapshot: false,
            goal_within_fast_limit: true,
        };
        // First model turn after a verified local action: plain continuation takes the fast model.
        let r = route_turn(&ctx(true, true, false, false, 0, false));
        assert!(r.is_fast);
        assert!(!r.fast_first_turn);
        assert_eq!(r.model, "openai/gpt-6-luna");
        // First-turn planning without any verified local action stays on the base model.
        let r = route_turn(&ctx(false, true, false, false, 0, false));
        assert!(!r.is_fast);
        assert_eq!(r.model, "google/gemini-4-neon");
        // Vision, recent no-effect, stuck streaks and escalation always keep the strong route.
        for r in [
            route_turn(&ctx(true, true, true, false, 0, false)),
            route_turn(&ctx(true, true, false, true, 0, false)),
            route_turn(&ctx(true, true, false, false, 1, false)),
            route_turn(&ctx(true, true, false, false, 0, true)),
            route_turn(&ctx(true, false, false, false, 0, false)),
        ] {
            assert!(!r.is_fast, "{r:?}");
            assert_eq!(r.model, "google/gemini-4-neon");
        }
    }

    #[test]
    fn fast_first_turn_route_is_allowed_only_when_all_first_turn_gates_pass() {
        let ctx = RouteContext {
            base_model: "google/gemini-4-neon",
            base_effort: ReasoningEffort::High,
            fast_model: "deepseek-ai/deepseek-v4.1-flash-1214",
            enabled: true,
            plan_established: false,
            verified_local_action: false,
            routine_single_step: true,
            needs_vision: false,
            recent_no_effect: false,
            consecutive_stuck: 0,
            escalated: false,
            fast_first_turn_enabled: true,
            input_is_final: true,
            fresh_dom: true,
            game_snapshot: false,
            goal_within_fast_limit: true,
        };
        // Eligible first planning turn takes the fast model and keeps the configured effort.
        let r = route_turn(&ctx);
        assert!(r.is_fast);
        assert!(r.fast_first_turn);
        assert_eq!(r.model, "deepseek-ai/deepseek-v4.1-flash-1214");
        assert_eq!(r.effort, ReasoningEffort::High);
        let blocked = |r: &TurnRoute| {
            assert!(!r.is_fast, "{r:?}");
            assert!(!r.fast_first_turn, "{r:?}");
            assert_eq!(r.model, "google/gemini-4-neon");
            assert_eq!(r.effort, ReasoningEffort::High);
        };
        blocked(&route_turn(&RouteContext { enabled: false, ..ctx }));
        blocked(&route_turn(&RouteContext { fast_first_turn_enabled: false, ..ctx }));
        blocked(&route_turn(&RouteContext { fast_model: "", ..ctx }));
        blocked(&route_turn(&RouteContext { fast_model: "google/gemini-4-neon", ..ctx }));
        blocked(&route_turn(&RouteContext { input_is_final: false, ..ctx }));
        blocked(&route_turn(&RouteContext { fresh_dom: false, ..ctx }));
        blocked(&route_turn(&RouteContext { game_snapshot: true, ..ctx }));
        blocked(&route_turn(&RouteContext { goal_within_fast_limit: false, ..ctx }));
        blocked(&route_turn(&RouteContext { needs_vision: true, ..ctx }));
        blocked(&route_turn(&RouteContext { routine_single_step: false, ..ctx }));
        blocked(&route_turn(&RouteContext { recent_no_effect: true, ..ctx }));
        blocked(&route_turn(&RouteContext { consecutive_stuck: 1, ..ctx }));
        blocked(&route_turn(&RouteContext { escalated: true, ..ctx }));
        // Without a differing fast model, first-turn planning never lowers effort on the strong model.
        let r = route_turn(&RouteContext { fast_model: "", ..ctx });
        assert_eq!(r.effort, ReasoningEffort::High);
        // Established plans still lower effort on the same model.
        let r = route_turn(&RouteContext { plan_established: true, fast_model: "", ..ctx });
        assert!(r.is_fast);
        assert!(!r.fast_first_turn);
        assert_eq!(r.effort, ReasoningEffort::Low);
    }

    #[test]
    fn failed_fast_turn_forces_one_strong_turn_then_fast_can_resume_and_is_bounded() {
        let mut tracker = EscalationTracker::new(2);
        assert!(!tracker.take_fast_turn_suppression());
        tracker.record_fast_failure();
        assert_eq!(tracker.fast_failures(), 1);
        assert!(!tracker.fast_exhausted());
        assert!(tracker.take_fast_turn_suppression());
        assert!(
            !tracker.take_fast_turn_suppression(),
            "one-shot: fast routing may resume after the strong turn"
        );
        tracker.record_fast_failure();
        assert!(tracker.take_fast_turn_suppression());
        tracker.record_fast_failure();
        assert!(tracker.fast_exhausted());
        assert_eq!(tracker.fast_failures(), MAX_FAST_FAILURES_PER_RUN);
        // Once exhausted every later turn stays suppressed, so fast↔strong alternation is bounded.
        assert!(tracker.take_fast_turn_suppression());
        assert!(tracker.take_fast_turn_suppression());
    }

    #[test]
    fn fast_failure_cooldown_composes_with_stuck_escalation() {
        let mut tracker = EscalationTracker::new(2);
        assert!(!tracker.record_stuck_with("", true));
        tracker.record_fast_failure();
        assert!(tracker.record_stuck_with("", true));
        let (model, effort, escalated) =
            tracker.select_turn_route("google/gemini-4-neon", ReasoningEffort::Low, "");
        assert!(escalated);
        assert_eq!(model, "google/gemini-4-neon");
        assert_eq!(effort, ReasoningEffort::Medium);
        // The fast-failure cooldown is consumed on that same recovery turn.
        assert!(tracker.take_fast_turn_suppression());
        assert!(!tracker.take_fast_turn_suppression());
        assert_eq!(tracker.consecutive_stuck(), 0);
    }

    #[test]
    fn low_effort_auto_escalates_one_recovery_turn_to_medium_without_extra_model() {
        let mut tracker = EscalationTracker::new(2);
        assert!(!tracker.record_stuck_with("", true));
        assert!(tracker.record_stuck_with("", true));
        assert!(tracker.consecutive_stuck() >= 2);
        let (model, effort, escalated) = tracker.select_turn_route("gpt-6.3-astra", ReasoningEffort::Low, "");
        assert!(escalated);
        assert_eq!(model, "gpt-6.3-astra");
        assert_eq!(effort, ReasoningEffort::Medium);
        // Following turn returns to the cheap low route.
        let (model, effort, escalated) = tracker.select_turn_route("gpt-6.3-astra", ReasoningEffort::Low, "");
        assert!(!escalated);
        assert_eq!(model, "gpt-6.3-astra");
        assert_eq!(effort, ReasoningEffort::Low);
        // A configured escalation model still wins over the effort bump.
        let mut tracker = EscalationTracker::new(2);
        tracker.record_stuck_with("gemini-neon", true);
        tracker.record_stuck_with("gemini-neon", true);
        let (model, effort, escalated) = tracker.select_turn_route("gemini-helium", ReasoningEffort::Low, "gemini-neon");
        assert!(escalated);
        assert_eq!(model, "gemini-neon");
        assert_eq!(effort, ReasoningEffort::Low);
        // Auto-escalation does not bump non-Low effort; the armed turn is consumed harmlessly.
        let mut tracker = EscalationTracker::new(2);
        tracker.record_stuck_with("", true);
        tracker.record_stuck_with("", true);
        let (_, effort, escalated) = tracker.select_turn_route("gpt-6.3-astra", ReasoningEffort::High, "");
        assert!(!escalated);
        assert_eq!(effort, ReasoningEffort::High);
    }

    #[test]
    fn escalates_for_single_recovery_turn_then_returns_to_cheap_model() {
        let mut tracker = EscalationTracker::new(2);
        assert_eq!(tracker.select_turn_model("gemini-helium", "gemini-neon"), ("gemini-helium", false));
        assert!(!tracker.record_stuck("gemini-neon"));
        assert!(tracker.record_stuck("gemini-neon"));
        // Next turn escalates ONCE
        assert_eq!(tracker.select_turn_model("gemini-helium", "gemini-neon"), ("gemini-neon", true));
        // Immediately returns to cheap model on following turn!
        assert_eq!(tracker.select_turn_model("gemini-helium", "gemini-neon"), ("gemini-helium", false));
        // Progress resets streak cleanly
        tracker.record_stuck("gemini-neon");
        tracker.record_progress();
        assert!(!tracker.record_stuck("gemini-neon"));
    }
}
