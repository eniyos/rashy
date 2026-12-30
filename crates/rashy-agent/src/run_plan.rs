//! `run_plan`: several checked steps in one app from one model call.
//!
//! The model writes a small plan (`click`, `double_click`, `type`, `key`, `scroll`, `wait`),
//! each step with an optional local check (`tree_text`, `screen_change`, `region_change` or
//! `none`). Every step runs through the existing executor actions inside one model turn and is
//! checked locally without another model call. The plan stops at the first failed check or
//! refused step, a new dialog/sheet, a window change, a stale target, or a user interrupt.
//!
//! Ideas re-implemented for Rashy's JSON tool format from ThinkFlowLab/openSkydive's
//! `plan_runner.py` / `plan_steps.py` (Apache-2.0).

use crate::effects;
use crate::plan_guard;
use crate::executor::ExecutedAction;
use rashy_cursor::cv_watch::LumaFrame;
use rashy_providers::{is_consequential_label, PlannedStep};
use rashy_uia::{Rect, UiLayer, UiNode, UiSnapshot};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::time::Instant;

/// Most steps one `run_plan` call may carry. A longer plan is refused whole (nothing runs).
pub const MAX_PLAN_STEPS: usize = 12;
/// Most characters one `type` step may type.
pub const MAX_TYPE_CHARS: usize = 500;
/// Longest `wait` step, in milliseconds.
pub const MAX_WAIT_MS: u64 = 10_000;
/// Default scroll amount (matches the executor's `scroll` default).
pub const DEFAULT_SCROLL_AMOUNT: i64 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanError(pub String);

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlanError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Click,
    DoubleClick,
    Type,
    Key,
    Scroll,
    Wait,
}

impl StepKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::DoubleClick => "double_click",
            Self::Type => "type",
            Self::Key => "key",
            Self::Scroll => "scroll",
            Self::Wait => "wait",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "click" => Some(Self::Click),
            "double_click" | "double-click" => Some(Self::DoubleClick),
            "type" => Some(Self::Type),
            "key" => Some(Self::Key),
            "scroll" => Some(Self::Scroll),
            "wait" => Some(Self::Wait),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    TreeText(String),
    ScreenChange,
    RegionChange { x: i32, y: i32, w: i32, h: i32 },
    None,
}

impl Expect {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// How the model sees the check: `tree shows "text 84"`, `screen_change`, ... or `none`.
    pub fn describe(&self) -> String {
        match self {
            Self::TreeText(text) => format!("tree shows \"{text}\""),
            Self::ScreenChange => "screen_change".into(),
            Self::RegionChange { x, y, w, h } => format!("region_change ({x},{y},{w}x{h})"),
            Self::None => "none".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Target {
    pub id: Option<String>,
    pub name: Option<String>,
    pub point: Option<(i32, i32)>,
}

impl Target {
    pub fn is_element(&self) -> bool {
        self.id.is_some() || self.name.is_some()
    }

    fn describe(&self) -> String {
        if let Some(id) = &self.id {
            return format!("id {id}");
        }
        if let Some(name) = &self.name {
            return format!("name \"{name}\"");
        }
        if let Some((x, y)) = self.point {
            return format!("({x},{y})");
        }
        "nothing".into()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanStep {
    pub kind: StepKind,
    pub title: String,
    pub target: Target,
    pub text: Option<String>,
    pub keys: Option<String>,
    pub press_enter: bool,
    pub clear: bool,
    pub direction: String,
    pub amount: i64,
    pub ms: u64,
    pub expect: Expect,
    pub risky: bool,
}

impl PlanStep {
    /// One-line description used in reports and confirm dialogs.
    pub fn describe(&self) -> String {
        match self.kind {
            StepKind::Click | StepKind::DoubleClick => {
                format!("{} {}", self.kind.as_str(), self.target.describe())
            }
            StepKind::Type => {
                let mut s = format!("type \"{}\"", self.text.as_deref().unwrap_or(""));
                if self.target.is_element() {
                    s.push_str(&format!(" into {}", self.target.describe()));
                }
                if self.clear {
                    s.push_str(" (clear)");
                }
                if self.press_enter {
                    s.push_str(" + Enter");
                }
                s
            }
            StepKind::Key => format!("press {}", self.keys.as_deref().unwrap_or("")),
            StepKind::Scroll => format!("scroll {} x{}", self.direction, self.amount),
            StepKind::Wait => format!("wait {}ms", self.ms),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub app: Option<String>,
    pub steps: Vec<PlanStep>,
}

/// Identity of an element across snapshots, where element ids (`e5`) are positional per walk.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeIdentity {
    role: String,
    name: String,
    automation_id: String,
    fallback: String,
}

impl NodeIdentity {
    fn of(node: &UiNode) -> Self {
        let role = node.role.trim().to_ascii_lowercase();
        let name = normalize_ws(&node.name).to_ascii_lowercase();
        let automation_id = node.automation_id.trim().to_ascii_lowercase();
        let fallback = if name.is_empty() && automation_id.is_empty() {
            format!(
                "{}|{}",
                node.help
                    .as_deref()
                    .map(|h| normalize_ws(h).to_ascii_lowercase())
                    .unwrap_or_default(),
                node.ancestor
                    .as_deref()
                    .map(|a| normalize_ws(a).to_ascii_lowercase())
                    .unwrap_or_default()
            )
        } else {
            String::new()
        };
        Self {
            role,
            name,
            automation_id,
            fallback,
        }
    }

    fn has_identity(&self) -> bool {
        !self.name.is_empty() || !self.automation_id.is_empty() || !self.fallback.is_empty()
    }
}

/// A step target resolved against the snapshot the plan was written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub identity: NodeIdentity,
    pub occurrence: usize,
    pub id: String,
    pub role: String,
    pub name: String,
    pub point: (i32, i32),
    pub is_toggle: bool,
    pub is_protected: bool,
    pub is_consequential: bool,
    pub is_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct BoundStep {
    pub step: PlanStep,
    pub target: Option<ResolvedTarget>,
}

#[derive(Debug, Clone)]
pub struct BoundPlan {
    pub plan: Plan,
    pub steps: Vec<BoundStep>,
    pub start: UiSnapshot,
}

/// Where a `run_plan` step ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Ran,
    FailedCheck,
    Refused,
    StaleTarget,
    Failed,
    NotRun,
}

impl StepStatus {
    pub fn ran(&self) -> bool {
        matches!(self, Self::Ran | Self::FailedCheck)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::FailedCheck => "ran, check FAILED",
            Self::Refused => "refused",
            Self::StaleTarget => "stale target",
            Self::Failed => "failed",
            Self::NotRun => "not run",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    pub index: usize,
    pub kind: &'static str,
    pub title: String,
    pub status: StepStatus,
    pub detail: String,
}

impl StepReport {
    fn new(index: usize, step: &PlanStep, status: StepStatus, detail: impl Into<String>) -> Self {
        Self {
            index,
            kind: step.kind.as_str(),
            title: step.title.clone(),
            status,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlanReport {
    pub steps: Vec<StepReport>,
    pub ran: usize,
    /// 1-based step the plan stopped at (or after, when it ran and failed its check).
    pub stop_step: Option<usize>,
    pub stopped: Option<String>,
    pub unchecked_ran: usize,
    /// Checks that passed (strict or tolerated), without a model turn.
    pub checks_passed: usize,
    /// Latest snapshot read during the plan (for the next model turn).
    pub fresh: Option<UiSnapshot>,
    pub duration_ms: u64,
}

impl PlanReport {
    /// The report handed back to the model in `LAST RESULT`.
    pub fn to_model_text(&self) -> String {
        let total = self.steps.len();
        let mut out = String::new();
        match (&self.stopped, self.stop_step) {
            (None, _) => out.push_str(&format!("run_plan: all {total} step(s) ran.\n")),
            (Some(reason), Some(k)) => out.push_str(&format!(
                "run_plan: {} of {total} step(s) ran; stopped at step {k}: {reason}.\n",
                self.ran
            )),
            (Some(reason), None) => {
                out.push_str(&format!("run_plan: {} of {total} step(s) ran; stopped: {reason}.\n", self.ran))
            }
        }
        for step in &self.steps {
            out.push_str(&format!(
                "- step {} {} ({}): {} — {}\n",
                step.index, step.title, step.kind, step.status.label(), step.detail
            ));
        }
        if self.unchecked_ran > 0 {
            out.push_str(&format!(
                "{} step(s) had no check and were sent, not verified.\n",
                self.unchecked_ran
            ));
        }
        if self.ran == total && self.stopped.is_none() {
            out.push_str("Fresh app state follows; verify the task or continue.");
        } else {
            out.push_str("Fresh app state follows; inspect it before the next step and do not repeat steps that already ran.");
        }
        out
    }
}

// ---- parsing -------------------------------------------------------------------------------------

fn normalize_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn string_field(obj: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn bool_field(obj: &serde_json::Map<String, Value>, key: &str, step_no: usize) -> Result<bool, PlanError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(PlanError(format!("step {step_no}: {key} must be true or false"))),
    }
}

fn parse_expect(value: Option<&Value>, step_no: usize, kind: StepKind) -> Result<Expect, PlanError> {
    let Some(value) = value else {
        return Ok(Expect::None);
    };
    if value.is_null() {
        return Ok(Expect::None);
    }
    if let Some(text) = value.as_str() {
        return match text.trim().to_ascii_lowercase().as_str() {
            "none" | "" => Ok(Expect::None),
            "screen_change" => Ok(Expect::ScreenChange),
            other => Err(PlanError(format!(
                "step {step_no}: expect must be an object with kind tree_text, screen_change, region_change or none (got \"{other}\")"
            ))),
        };
    }
    let Some(obj) = value.as_object() else {
        return Err(PlanError(format!(
            "step {step_no}: expect must be an object like {{\"kind\":\"tree_text\",\"text\":\"text 84\"}} or {{\"kind\":\"none\"}}"
        )));
    };
    let expect_kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    match expect_kind.to_ascii_lowercase().as_str() {
        "none" => Ok(Expect::None),
        "tree_text" => {
            let text = obj.get("text").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if text.is_empty() {
                return Err(PlanError(format!(
                    "step {step_no}: expect tree_text needs a non-empty text (the exact text the tree will show after the step)"
                )));
            }
            Ok(Expect::TreeText(text.to_string()))
        }
        "screen_change" => Ok(Expect::ScreenChange),
        "region_change" => {
            if !matches!(kind, StepKind::Click | StepKind::DoubleClick | StepKind::Scroll) {
                return Err(PlanError(format!(
                    "step {step_no}: region_change only applies to click, double_click or scroll steps; use tree_text or screen_change"
                )));
            }
            let int = |key: &str| obj.get(key).and_then(Value::as_i64);
            let (Some(x), Some(y), Some(w), Some(h)) = (int("x"), int("y"), int("w"), int("h")) else {
                return Err(PlanError(format!(
                    "step {step_no}: region_change needs x, y, w and h (pixels around the step's point)"
                )));
            };
            if w <= 0 || h <= 0 {
                return Err(PlanError(format!("step {step_no}: region_change w and h must be positive")));
            }
            let clamp = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            Ok(Expect::RegionChange {
                x: clamp(x),
                y: clamp(y),
                w: clamp(w),
                h: clamp(h),
            })
        }
        _ => Err(PlanError(format!(
            "step {step_no}: expect.kind must be one of tree_text, screen_change, region_change, none"
        ))),
    }
}

fn default_title(kind: StepKind, target: &Target, text: Option<&str>, keys: Option<&str>, direction: &str, ms: u64) -> String {
    match kind {
        StepKind::Click => format!("click {}", target.describe()),
        StepKind::DoubleClick => format!("double_click {}", target.describe()),
        StepKind::Type => {
            let shown: String = text.unwrap_or("").chars().take(24).collect();
            format!("type \"{shown}\"")
        }
        StepKind::Key => format!("press {}", keys.unwrap_or("")),
        StepKind::Scroll => format!("scroll {direction}"),
        StepKind::Wait => format!("wait {ms}ms"),
    }
}

/// Parses and validates the shape of a `run_plan` call, without a window tree.
pub fn parse_plan_shape(args: &Value) -> Result<Plan, PlanError> {
    let Some(obj) = args.as_object() else {
        return Err(PlanError("run_plan args must be a JSON object with \"steps\"; nothing was run".into()));
    };
    let app = string_field(obj, "app");
    let Some(raw_steps) = obj.get("steps").and_then(Value::as_array) else {
        return Err(PlanError("run_plan needs \"steps\": a list of 1 to 12 steps; nothing was run".into()));
    };
    if raw_steps.is_empty() {
        return Err(PlanError("run_plan needs at least 1 step; nothing was run".into()));
    }
    if raw_steps.len() > MAX_PLAN_STEPS {
        return Err(PlanError(format!(
            "run_plan accepts at most {MAX_PLAN_STEPS} steps (got {}); nothing was run. Split the work into plans of {MAX_PLAN_STEPS} steps or fewer, checking the screen between them.",
            raw_steps.len()
        )));
    }
    let mut steps = Vec::with_capacity(raw_steps.len());
    for (index, item) in raw_steps.iter().enumerate() {
        let step_no = index + 1;
        let Some(step_obj) = item.as_object() else {
            return Err(PlanError(format!("step {step_no}: must be a JSON object; nothing was run")));
        };
        let kind_raw = step_obj.get("kind").and_then(Value::as_str).unwrap_or("");
        let Some(kind) = StepKind::parse(kind_raw) else {
            return Err(PlanError(format!(
                "step {step_no}: kind must be one of click, double_click, type, key, scroll, wait; nothing was run"
            )));
        };
        let id = string_field(step_obj, "id");
        let name = string_field(step_obj, "name").or_else(|| string_field(step_obj, "label"));
        let x = step_obj.get("x").and_then(Value::as_i64);
        let y = step_obj.get("y").and_then(Value::as_i64);
        if x.is_some() != y.is_some() {
            return Err(PlanError(format!("step {step_no}: x and y must be given together; nothing was run")));
        }
        let point = match (x, y) {
            (Some(x), Some(y)) => Some((
                x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            )),
            _ => None,
        };
        let target = Target { id, name, point };
        let mut text = None;
        let mut keys = None;
        let mut press_enter = false;
        let mut clear = false;
        let mut direction = "down".to_string();
        let mut amount = DEFAULT_SCROLL_AMOUNT;
        let mut ms = 0u64;

        match kind {
            StepKind::Click | StepKind::DoubleClick => {
                if !target.is_element() && target.point.is_none() {
                    return Err(PlanError(format!(
                        "step {step_no}: {} needs a target: \"id\" (element id from the latest tree), \"name\"/\"label\" (exact visible name) or \"x\",\"y\"",
                        kind.as_str()
                    )));
                }
            }
            StepKind::Type => {
                let Some(raw_text) = step_obj.get("text").and_then(Value::as_str) else {
                    return Err(PlanError(format!("step {step_no}: type needs a string \"text\"")));
                };
                let len = raw_text.chars().count();
                if len > MAX_TYPE_CHARS {
                    return Err(PlanError(format!(
                        "step {step_no} types {len} characters, more than one step may type ({MAX_TYPE_CHARS}): split it into several type steps; nothing was run"
                    )));
                }
                if !target.is_element() && target.point.is_some() {
                    return Err(PlanError(format!(
                        "step {step_no}: type targets a field by id/name or types into the focused field, not (x,y)"
                    )));
                }
                press_enter = bool_field(step_obj, "press_enter", step_no)?;
                clear = bool_field(step_obj, "clear", step_no)?;
                text = Some(raw_text.to_string());
            }
            StepKind::Key => {
                let Some(raw_keys) = string_field(step_obj, "keys") else {
                    return Err(PlanError(format!("step {step_no}: key needs a non-empty \"keys\" (e.g. \"cmd+a\" or \"7\")")));
                };
                keys = Some(raw_keys);
            }
            StepKind::Scroll => {
                if let Some(raw_dir) = step_obj.get("direction").and_then(Value::as_str) {
                    let d = raw_dir.trim().to_ascii_lowercase();
                    if !matches!(d.as_str(), "up" | "down" | "left" | "right") {
                        return Err(PlanError(format!(
                            "step {step_no}: scroll direction must be up, down, left or right"
                        )));
                    }
                    direction = d;
                } else if step_obj.get("direction").is_some_and(|v| !v.is_null()) {
                    return Err(PlanError(format!("step {step_no}: scroll direction must be up, down, left or right")));
                }
                if let Some(raw_amount) = step_obj.get("amount") {
                    let Some(n) = raw_amount.as_i64() else {
                        return Err(PlanError(format!("step {step_no}: scroll amount must be a number 1..100")));
                    };
                    if !(1..=100).contains(&n) {
                        return Err(PlanError(format!("step {step_no}: scroll amount must be 1..100")));
                    }
                    amount = n;
                }
            }
            StepKind::Wait => {
                let Some(raw_ms) = step_obj.get("ms").and_then(Value::as_u64) else {
                    return Err(PlanError(format!("step {step_no}: wait needs \"ms\" (1..{MAX_WAIT_MS})")));
                };
                if raw_ms == 0 || raw_ms > MAX_WAIT_MS {
                    return Err(PlanError(format!("step {step_no}: wait ms must be 1..{MAX_WAIT_MS}")));
                }
                ms = raw_ms;
            }
        }
        let expect = parse_expect(step_obj.get("expect"), step_no, kind)?;
        let risky = bool_field(step_obj, "risky", step_no)?;
        let title = string_field(step_obj, "title").unwrap_or_else(|| {
            default_title(kind, &target, text.as_deref(), keys.as_deref(), &direction, ms)
        });
        steps.push(PlanStep {
            kind,
            title,
            target,
            text,
            keys,
            press_enter,
            clear,
            direction,
            amount,
            ms,
            expect,
            risky,
        });
    }
    Ok(Plan { app, steps })
}

// ---- element identity, target binding and re-resolution -----------------------------------------

fn is_toggle_role(role: &str) -> bool {
    matches!(
        role.trim().to_ascii_lowercase().as_str(),
        "chk" | "rad" | "switch" | "toggle" | "checkbox" | "radio" | "check box" | "radio button"
            | "menuitemcheckbox" | "menuitemradio"
    )
}

/// Whether `app` (a title/process substring or a window id) names the snapshot's window.
pub fn app_matches(app: &str, snap: &UiSnapshot) -> bool {
    let q = app.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let window = &snap.window;
    let process = window.process_name.to_ascii_lowercase();
    window.title.to_ascii_lowercase().contains(&q)
        || process.contains(&q)
        || window.hwnd.to_string() == q
        || process.trim_end_matches(".exe") == q
}

fn find_by_name(snap: &UiSnapshot, name: &str) -> Option<usize> {
    let want = normalize_ws(name).to_ascii_lowercase();
    if want.is_empty() {
        return None;
    }
    let matches = |n: &UiNode| normalize_ws(&n.name).to_ascii_lowercase() == want;
    snap.nodes
        .iter()
        .position(|n| matches(n) && n.is_interactive())
        .or_else(|| snap.nodes.iter().position(matches))
}

fn resolve_target_in(target: &Target, snap: &UiSnapshot) -> Option<ResolvedTarget> {
    let index = (if let Some(id) = target.id.as_deref() {
        snap.nodes
            .iter()
            .position(|n| n.id.eq_ignore_ascii_case(id.trim()))
            .or_else(|| target.name.as_deref().and_then(|name| find_by_name(snap, name)))
    } else if let Some(name) = target.name.as_deref() {
        find_by_name(snap, name)
    } else {
        None
    })?;
    let node = snap.nodes.get(index)?;
    let identity = NodeIdentity::of(node);
    let occurrence = snap.nodes[..index]
        .iter()
        .filter(|n| NodeIdentity::of(n) == identity)
        .count();
    Some(ResolvedTarget {
        identity,
        occurrence,
        id: node.id.clone(),
        role: node.role.clone(),
        name: node.name.clone(),
        point: node.center(),
        is_toggle: is_toggle_role(&node.role),
        is_protected: node.is_protected,
        is_consequential: is_consequential_label(&node.name),
        is_enabled: node.is_enabled,
    })
}

/// Validates a plan against the plan-start snapshot: app match, target existence,
/// checkbox checks and any other rule that depends on the tree. Refuses the whole plan
/// (nothing runs) on any error.
pub fn prepare_plan(args: &Value, start: &UiSnapshot) -> Result<BoundPlan, PlanError> {
    let plan = parse_plan_shape(args)?;
    if let Some(app) = &plan.app {
        if !app_matches(app, start) {
            return Err(PlanError(format!(
                "run_plan app \"{app}\" does not match the current window \"{}\" ({}); nothing was run",
                start.window.title, start.window.process_name
            )));
        }
    }
    let mut bound = Vec::with_capacity(plan.steps.len());
    for (index, step) in plan.steps.iter().enumerate() {
        let step_no = index + 1;
        let resolved = if step.target.is_element() {
            let Some(target) = resolve_target_in(&step.target, start) else {
                return Err(PlanError(format!(
                    "step {step_no}: target {} was not found in the current tree; nothing was run",
                    step.target.describe()
                )));
            };
            Some(target)
        } else {
            None
        };
        if let Some(target) = &resolved {
            if matches!(step.kind, StepKind::Click | StepKind::DoubleClick)
                && target.is_toggle
                && !matches!(step.expect, Expect::TreeText(_))
            {
                return Err(PlanError(format!(
                    "step {step_no} clicks the checkbox/switch/radio \"{}\": give it \"expect\":{{\"kind\":\"tree_text\",\"text\":\"<its new state>\"}} so the change is checked; nothing was run",
                    target.name
                )));
            }
        }
        bound.push(BoundStep {
            step: step.clone(),
            target: resolved,
        });
    }
    Ok(BoundPlan {
        plan,
        steps: bound,
        start: start.clone(),
    })
}

fn find_target_node<'a>(resolved: &ResolvedTarget, snap: &'a UiSnapshot) -> Option<&'a UiNode> {
    if resolved.identity.has_identity() {
        snap.nodes
            .iter()
            .filter(|n| NodeIdentity::of(n) == resolved.identity)
            .nth(resolved.occurrence)
    } else {
        snap.nodes
            .iter()
            .find(|n| n.id.eq_ignore_ascii_case(&resolved.id))
    }
}

/// Re-resolves a bound target in a fresh snapshot: it must still exist with the same
/// role and name (and occurrence), else a clear stale-target error is returned.
pub fn reread_target(resolved: &ResolvedTarget, fresh: &UiSnapshot) -> Result<(String, (i32, i32)), String> {
    let Some(node) = find_target_node(resolved, fresh) else {
        let renamed = fresh.nodes.iter().find(|n| {
            (!resolved.identity.automation_id.is_empty()
                && n.automation_id.trim().eq_ignore_ascii_case(&resolved.identity.automation_id))
                || (n.id.eq_ignore_ascii_case(&resolved.id)
                    && n.role.trim().eq_ignore_ascii_case(&resolved.identity.role))
        });
        if let Some(other) = renamed {
            if NodeIdentity::of(other) != resolved.identity {
                return Err(format!(
                    "stale target: \"{}\" ({}) is now \"{}\" ({})",
                    if resolved.name.is_empty() { &resolved.id } else { &resolved.name },
                    resolved.role,
                    if other.name.is_empty() { &other.id } else { &other.name },
                    other.role
                ));
            }
        }
        return Err(format!(
            "stale target: \"{}\" ({}) is no longer in the tree",
            if resolved.name.is_empty() { &resolved.id } else { &resolved.name },
            resolved.role
        ));
    };
    if node.is_protected {
        return Err(format!(
            "target \"{}\" is a protected field and cannot be used",
            if node.name.is_empty() { &node.id } else { &node.name }
        ));
    }
    if !node.is_enabled {
        return Err(format!(
            "stale target: \"{}\" ({}) is disabled now",
            if node.name.is_empty() { &node.id } else { &node.name },
            node.role
        ));
    }
    Ok((node.id.clone(), node.center()))
}

// ---- tree text and check evaluation --------------------------------------------------------------

/// Removes the direction/bidi marks that apps put around values.
pub fn strip_invisible(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
        })
        .collect()
}

fn single_line(text: &str) -> String {
    strip_invisible(text)
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect()
}

/// Renders a snapshot as the searchable tree text used by `tree_text` / `screen_change` checks.
pub fn tree_text(snap: &UiSnapshot) -> String {
    let mut out = String::new();
    let r = snap.window.rect;
    out.push_str(&format!(
        "WIN: \"{}\" ({}) [{},{}..{},{}]\n",
        single_line(&snap.window.title),
        snap.window.process_name,
        r.left,
        r.top,
        r.right,
        r.bottom
    ));
    for node in &snap.nodes {
        out.push_str(&format!("{} {} \"{}\"", node.id, node.role, single_line(&node.name)));
        if node.is_protected {
            out.push_str(" val=\"[PROTECTED]\"");
        } else if let Some(value) = &node.value {
            if !value.is_empty() {
                out.push_str(&format!(" val=\"{}\"", single_line(value)));
            }
        }
        if let Some(state) = &node.state {
            if !state.is_empty() {
                out.push_str(&format!(" ({})", single_line(state)));
            }
        }
        if node.has_focus {
            out.push_str(" *FOCUS*");
        }
        if let Some(layer) = node.layer {
            out.push_str(&format!(" [{}]", layer.tag()));
        }
        out.push('\n');
    }
    out
}

/// How many times `needle` shows in `tree`, ignoring bidi marks.
pub fn count_tree_text(tree: &str, needle: &str) -> usize {
    let needle = strip_invisible(needle);
    if needle.trim().is_empty() {
        return 0;
    }
    strip_invisible(tree).matches(&needle).count()
}

/// What the tree shows where the expected text was looked for, for a failed tree_text check.
pub fn seen_instead(expected: &str, tree: &str) -> Option<String> {
    let clean_tree = strip_invisible(tree);
    let lines: Vec<&str> = clean_tree
        .lines()
        .filter(|line| !line.starts_with("WIN:") && !line.trim().is_empty())
        .collect();
    let expected = strip_invisible(expected);
    let tokens: Vec<&str> = expected.split_whitespace().filter(|t| !t.is_empty()).collect();
    let head = tokens.first().copied().unwrap_or("");
    fn push_line(found: &mut Vec<String>, line: &str) {
        let short: String = line.trim().chars().take(110).collect();
        if !short.is_empty() && !found.contains(&short) {
            found.push(short);
        }
    }
    let mut found: Vec<String> = Vec::new();
    if !head.is_empty() {
        let head_low = head.to_ascii_lowercase();
        for line in &lines {
            if line.to_ascii_lowercase().contains(&head_low) {
                push_line(&mut found, line);
                if found.len() == 3 {
                    break;
                }
            }
        }
    }
    if found.is_empty() {
        for line in &lines {
            let low = line.to_ascii_lowercase();
            if tokens
                .iter()
                .any(|t| t.chars().count() >= 2 && low.contains(&t.to_ascii_lowercase()))
            {
                push_line(&mut found, line);
                if found.len() == 2 {
                    break;
                }
            }
        }
    }
    if found.is_empty() {
        None
    } else {
        Some(found.join("; "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    NotChecked,
    Passed(String),
    Failed(String),
}

fn tree_text_outcome(expected: &str, before_tree: &str, after_tree: &str) -> CheckOutcome {
    let before = count_tree_text(before_tree, expected);
    let after = count_tree_text(after_tree, expected);
    if after > before && after > 0 {
        CheckOutcome::Passed(format!("tree shows \"{expected}\" ({before} → {after})"))
    } else {
        let mut detail = format!(
            "the tree does not show new text \"{expected}\" (shown {before} time(s) before, {after} after)"
        );
        match seen_instead(expected, after_tree) {
            Some(seen) => detail.push_str(&format!("; the app shows instead: {seen}")),
            None => detail.push_str("; the app shows no matching text"),
        }
        CheckOutcome::Failed(detail)
    }
}

/// Evaluates one step's local check without a model call.
pub fn evaluate_expect(
    expect: &Expect,
    before: &UiSnapshot,
    after: &UiSnapshot,
    before_frame: Option<&LumaFrame>,
    after_frame: Option<&LumaFrame>,
) -> CheckOutcome {
    match expect {
        Expect::None => CheckOutcome::NotChecked,
        Expect::TreeText(text) => tree_text_outcome(text, &tree_text(before), &tree_text(after)),
        Expect::ScreenChange => {
            if tree_text(before) != tree_text(after) {
                CheckOutcome::Passed("the tree changed".into())
            } else {
                CheckOutcome::Failed("the tree did not change".into())
            }
        }
        Expect::RegionChange { x, y, w, h } => {
            let (Some(before_frame), Some(after_frame)) = (before_frame, after_frame) else {
                return CheckOutcome::Failed(format!(
                    "could not compare pixels around ({x},{y},{w}x{h}): no before/after screen frame"
                ));
            };
            let rect = Rect {
                left: *x,
                top: *y,
                right: x.saturating_add(*w),
                bottom: y.saturating_add(*h),
            };
            match effects::region_changed(before_frame, after_frame, rect, 4) {
                Some(true) => CheckOutcome::Passed(format!("pixels around ({x},{y},{w},{h}) changed")),
                Some(false) => CheckOutcome::Failed(format!("pixels around ({x},{y},{w},{h}) did not change")),
                None => CheckOutcome::Failed(format!(
                    "could not compare pixels around ({x},{y},{w},{h}): window or frame bounds changed"
                )),
            }
        }
    }
}

// ---- stop rules ------------------------------------------------------------------------------------

fn is_blocking_node(node: &UiNode) -> bool {
    matches!(node.layer, Some(UiLayer::Dialog) | Some(UiLayer::Sheet))
        || matches!(
            node.role.trim().to_ascii_lowercase().as_str(),
            "dialog" | "sheet" | "alert" | "alertdialog"
        )
}

/// A change between two reads that stops the plan: the current window changed, or a
/// dialog/sheet appeared that was not there before.
pub fn surprise(before: &UiSnapshot, after: &UiSnapshot) -> Option<String> {
    if before.window.hwnd != after.window.hwnd
        || !before.window.process_name.eq_ignore_ascii_case(&after.window.process_name)
    {
        return Some(format!(
            "the current window changed from \"{}\" ({}) to \"{}\" ({})",
            before.window.title, before.window.process_name, after.window.title, after.window.process_name
        ));
    }
    let before_blocking: HashSet<NodeIdentity> = before
        .nodes
        .iter()
        .filter(|n| is_blocking_node(n))
        .map(NodeIdentity::of)
        .collect();
    for node in after.nodes.iter().filter(|n| is_blocking_node(n)) {
        let identity = NodeIdentity::of(node);
        let existed = before_blocking.contains(&identity)
            || before.nodes.iter().any(|b| {
                is_blocking_node(b)
                    && b.id.eq_ignore_ascii_case(&node.id)
                    && b.role.eq_ignore_ascii_case(&node.role)
                    && b.name.eq_ignore_ascii_case(&node.name)
            });
        if !existed {
            let label = if node.name.trim().is_empty() {
                node.role.clone()
            } else {
                node.name.clone()
            };
            return Some(format!("a dialog or sheet (\"{label}\") appeared and now blocks the window"));
        }
    }
    None
}

// ---- input tolerance -------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputTolerance {
    NotApplicable,
    Continue(String),
    Stop(String),
}

fn compact(text: &str) -> String {
    strip_invisible(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn operator_normalized(compact_text: &str) -> String {
    compact_text
        .chars()
        .map(|c| match c {
            '×' => '*',
            '÷' => '/',
            '−' | '–' => '-',
            other => other,
        })
        .collect()
}

/// The check's text without its role word ("text" in "text 12") and quotes, compacted.
fn check_core(expected: &str) -> String {
    let cleaned = strip_invisible(expected);
    let mut words = cleaned.split_whitespace();
    let first = words.next().unwrap_or("");
    let rest = words.collect::<Vec<_>>().join(" ");
    const ROLE_WORDS: &[&str] = &[
        "text",
        "textfield",
        "text_field",
        "edit",
        "value",
        "display",
        "static",
        "label",
    ];
    let core = if !rest.is_empty() && ROLE_WORDS.contains(&first.to_ascii_lowercase().as_str()) {
        rest
    } else {
        cleaned.trim().to_string()
    };
    operator_normalized(&compact(
        core.trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’')).trim(),
    ))
}

/// Whether a `tree_text` check only repeats text the step itself typed, in other words or
/// separators the app uses ("text 12×7" for typed "12*7", "text 1368" for typed "1,368").
pub fn expects_typed_input(expected: &str, typed: &str) -> bool {
    let core = check_core(expected);
    let typed_norm = operator_normalized(&compact(typed));
    if core.is_empty() || typed_norm.is_empty() {
        return false;
    }
    if typed_norm.contains(&core) || typed_norm == core {
        return true;
    }
    let core_digits: String = core.chars().filter(|c| c.is_ascii_digit()).collect();
    let typed_digits: String = typed_norm.chars().filter(|c| c.is_ascii_digit()).collect();
    !core_digits.is_empty()
        && core_digits.len() >= 2
        && core_digits == typed_digits
        && core.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '-'))
}

fn is_text_field(node: &UiNode) -> bool {
    matches!(
        node.role.trim().to_ascii_lowercase().as_str(),
        "edit" | "textfield" | "text_field" | "textbox" | "text box" | "search" | "searchfield"
            | "search field" | "combo" | "input"
    )
}

/// Tolerates a `type` step whose strict `tree_text` check failed only because the check
/// repeated the typed text in words the app does not use: continues when the focused
/// field holds the typed text (case/space-insensitive) or has the focus, stops when it
/// holds something else. The last step's check is always strict.
pub fn input_tolerance(step: &PlanStep, fresh: &UiSnapshot, is_last: bool) -> InputTolerance {
    if is_last || step.kind != StepKind::Type {
        return InputTolerance::NotApplicable;
    }
    let Expect::TreeText(expected) = &step.expect else {
        return InputTolerance::NotApplicable;
    };
    let Some(typed) = step.text.as_deref() else {
        return InputTolerance::NotApplicable;
    };
    if !expects_typed_input(expected, typed) {
        return InputTolerance::NotApplicable;
    }
    let Some(field) = fresh.nodes.iter().find(|n| n.has_focus && is_text_field(n)) else {
        return InputTolerance::NotApplicable;
    };
    let label = if field.name.trim().is_empty() {
        field.role.clone()
    } else {
        field.name.clone()
    };
    let typed_norm = operator_normalized(&compact(typed));
    match field.value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) => {
            let current = operator_normalized(&compact(value));
            if current == typed_norm || current.contains(&typed_norm) {
                InputTolerance::Continue(format!(
                    "the focused field \"{label}\" holds the typed text \"{value}\""
                ))
            } else if typed_norm.starts_with(&current) {
                InputTolerance::Continue(format!(
                    "the focused field \"{label}\" is still filling with the typed text (holds \"{value}\" so far)"
                ))
            } else {
                InputTolerance::Stop(format!(
                    "the focused field \"{label}\" holds \"{value}\" instead of the typed text \"{typed}\""
                ))
            }
        }
        None => InputTolerance::Continue(format!("the focused field \"{label}\" has focus")),
    }
}

// ---- quick clicks ----------------------------------------------------------------------------------

/// Whether a click on an element is safe to run without a post-click snapshot/settle read
/// (e.g. keypad keys, buttons in a stable toolbar): it is an unchecked element click and
/// its target is not protected, not a toggle, not consequential and not a download/popup
/// trigger. The next element's fresh re-read happens right before its click.
pub fn quick_click_after(step: &PlanStep, resolved: Option<&ResolvedTarget>, snap: &UiSnapshot) -> bool {
    if step.kind != StepKind::Click || !step.expect.is_none() || step.risky {
        return false;
    }
    if !step.target.is_element() {
        return false;
    }
    let Some(resolved) = resolved else {
        return false;
    };
    if resolved.is_protected || resolved.is_toggle || resolved.is_consequential {
        return false;
    }
    let Some(node) = find_target_node(resolved, snap) else {
        return false;
    };
    if node.is_protected || is_toggle_role(&node.role) || is_consequential_label(&node.name) {
        return false;
    }
    let planned = PlannedStep {
        tool: "click".into(),
        args: json!({"id": node.id, "name": node.name}),
    };
    !plan_guard::is_download_or_popup_trigger(&planned, Some(snap))
}

/// Whether step `index` (0-based) is an unchecked element click whose post-click read may
/// be skipped because the next step is another element click (openSkydive quick clicks).
pub fn quick_click_pair(bound: &BoundPlan, index: usize, snap: &UiSnapshot) -> bool {
    let Some(current) = bound.steps.get(index) else {
        return false;
    };
    let Some(next) = bound.steps.get(index + 1) else {
        return false;
    };
    if next.step.kind != StepKind::Click || next.step.risky || !next.step.target.is_element() {
        return false;
    }
    if next.target.as_ref().is_none_or(|t| t.is_protected || t.is_toggle || t.is_consequential) {
        return false;
    }
    quick_click_after(&current.step, current.target.as_ref(), snap)
}

// ---- risky chords ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct ChordParsed {
    normalized: String,
    plain_or_typing: bool,
}

fn parse_chord(raw: &str) -> Option<ChordParsed> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    if text == "+" {
        return Some(ChordParsed {
            normalized: "+".into(),
            plain_or_typing: true,
        });
    }
    let lower = text.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let (key_raw, mod_parts) = parts.split_last()?;
    let mut mods: Vec<&'static str> = Vec::new();
    for m in mod_parts {
        let canon = match *m {
            "cmd" | "command" | "meta" | "super" | "win" | "windows" => "super",
            "ctrl" | "control" => "ctrl",
            "alt" | "option" | "opt" => "alt",
            "shift" => "shift",
            _ => return None,
        };
        if !mods.contains(&canon) {
            mods.push(canon);
        }
    }
    let key = match *key_raw {
        "enter" | "return" => "return",
        "esc" | "escape" => "escape",
        "del" | "delete" => "delete",
        "backspace" => "backspace",
        other => other,
    };
    if key.is_empty() {
        return None;
    }
    let normalized = if mods.is_empty() {
        key.to_string()
    } else {
        let order: Vec<&str> = ["super", "ctrl", "alt", "shift"]
            .into_iter()
            .filter(|m| mods.contains(m))
            .collect();
        format!("{}+{}", order.join("+"), key)
    };
    let typing = match normalized.strip_prefix("shift+") {
        Some(rest) => rest.chars().count() == 1,
        None => normalized.chars().count() == 1 && !normalized.contains('+'),
    };
    let plain_or_typing = !normalized.contains('+') || typing;
    Some(ChordParsed {
        normalized,
        plain_or_typing,
    })
}

fn safe_chord(normalized: &str) -> bool {
    const NAV: &[&str] = &["left", "right", "up", "down", "home", "end", "pageup", "pagedown"];
    if normalized == "shift+tab" {
        return true;
    }
    for modifier in ["super", "ctrl"] {
        for key in ["a", "x", "v", "y", "f", "g"] {
            if normalized == format!("{modifier}+{key}") {
                return true;
            }
        }
        for key in NAV {
            if normalized == format!("{modifier}+{key}") || normalized == format!("{modifier}+shift+{key}") {
                return true;
            }
        }
        for key in ["c", "z"] {
            if normalized == format!("{modifier}+{key}") {
                return true;
            }
        }
    }
    for key in ["z", "g"] {
        if normalized == format!("super+shift+{key}") || normalized == format!("ctrl+shift+{key}") {
            return true;
        }
    }
    for key in NAV {
        if normalized == format!("shift+{key}")
            || normalized == format!("alt+{key}")
            || normalized == format!("alt+shift+{key}")
        {
            return true;
        }
    }
    matches!(normalized, "ctrl+n" | "ctrl+shift+n" | "ctrl+t" | "ctrl+s" | "ctrl+l")
}

/// Why a `key` step's chord needs the user's approval first, or `None` when it is harmless.
pub fn risky_chord_reason(keys: &str) -> Option<String> {
    let Some(parsed) = parse_chord(keys) else {
        return Some(format!("key {keys:?} is not a chord this can read"));
    };
    if parsed.plain_or_typing || safe_chord(&parsed.normalized) {
        return None;
    }
    const RISKY: &[(&str, &str)] = &[
        ("super+q", "quits"),
        ("super+w", "closes"),
        ("super+shift+w", "closes all tabs"),
        ("super+alt+w", "closes all windows"),
        ("super+return", "sends"),
        ("super+backspace", "deletes"),
        ("super+delete", "deletes"),
        ("super+shift+return", "sends"),
        ("super+shift+d", "sends"),
        ("super+alt+q", "quits"),
        ("super+shift+backspace", "empties the trash"),
        ("super+shift+delete", "empties the trash"),
        ("super+shift+q", "logs out"),
        ("super+alt+shift+q", "logs out at once"),
        ("super+ctrl+q", "locks the screen"),
        ("super+alt+escape", "force quits"),
        ("alt+f4", "closes the window"),
        ("ctrl+w", "closes"),
        ("ctrl+shift+w", "closes all tabs"),
        ("ctrl+q", "quits"),
        ("ctrl+return", "sends"),
        ("ctrl+shift+return", "sends"),
        ("shift+delete", "deletes for good"),
        ("shift+backspace", "deletes for good"),
    ];
    if let Some((_, does)) = RISKY.iter().find(|(chord, _)| *chord == parsed.normalized) {
        return Some(format!("key {} {does}", parsed.normalized));
    }
    Some(format!(
        "key {} is a shortcut not known to be harmless",
        parsed.normalized
    ))
}

// ---- runner ----------------------------------------------------------------------------------------

/// Host operations the plan runner needs; implemented by the harness and by test fakes.
pub trait PlanDriver {
    fn fresh_snapshot(&mut self) -> impl Future<Output = Option<UiSnapshot>> + Send;
    fn capture_frame(&mut self, hwnd: isize) -> Option<LumaFrame>;
    fn approval_label(&self, tool: &str, args: &Value, snap: &UiSnapshot) -> Option<String>;
    fn approve(
        &mut self,
        step_index: usize,
        step: &PlanStep,
        label: &str,
        snap: &UiSnapshot,
    ) -> impl Future<Output = bool> + Send;
    #[allow(clippy::too_many_arguments)]
    fn execute_step(
        &mut self,
        step_index: usize,
        step: &PlanStep,
        tool: &'static str,
        args: Value,
        before_snap: &UiSnapshot,
        observe_after: bool,
    ) -> impl Future<Output = Result<ExecutedAction, String>> + Send;
    fn interruption(&mut self) -> Option<String>;
    fn sleep(&mut self, ms: u64) -> impl Future<Output = bool> + Send;
    fn quick_clicks(&self) -> bool;
}

fn build_tool_call(step: &PlanStep, target: &Option<ResolvedTarget>, fresh_id: Option<&str>) -> (&'static str, Value) {
    let mut args = serde_json::Map::new();
    match step.kind {
        StepKind::Click | StepKind::DoubleClick => {
            if let Some(id) = fresh_id {
                args.insert("id".into(), Value::String(id.to_string()));
                if let Some(resolved) = target {
                    if !resolved.name.trim().is_empty() {
                        args.insert("name".into(), Value::String(resolved.name.clone()));
                    }
                }
            } else if let Some((x, y)) = step.target.point {
                args.insert("x".into(), json!(x));
                args.insert("y".into(), json!(y));
            }
            if step.kind == StepKind::DoubleClick {
                args.insert("double".into(), Value::Bool(true));
            }
            ("click", Value::Object(args))
        }
        StepKind::Type => {
            args.insert("text".into(), Value::String(step.text.clone().unwrap_or_default()));
            if let Some(id) = fresh_id {
                args.insert("id".into(), Value::String(id.to_string()));
                if let Some(resolved) = target {
                    if !resolved.name.trim().is_empty() {
                        args.insert("name".into(), Value::String(resolved.name.clone()));
                    }
                }
            }
            if step.clear {
                args.insert("clear".into(), Value::Bool(true));
            }
            if step.press_enter {
                args.insert("press_enter".into(), Value::Bool(true));
            }
            ("type_text", Value::Object(args))
        }
        StepKind::Key => {
            args.insert("keys".into(), Value::String(step.keys.clone().unwrap_or_default()));
            if let Some((x, y)) = step.target.point {
                args.insert("x".into(), json!(x));
                args.insert("y".into(), json!(y));
            }
            ("hotkey", Value::Object(args))
        }
        StepKind::Scroll => {
            args.insert("direction".into(), Value::String(step.direction.clone()));
            args.insert("amount".into(), json!(step.amount));
            if let Some(id) = fresh_id {
                args.insert("id".into(), Value::String(id.to_string()));
                if let Some(resolved) = target {
                    if !resolved.name.trim().is_empty() {
                        args.insert("name".into(), Value::String(resolved.name.clone()));
                    }
                }
            } else if let Some((x, y)) = step.target.point {
                args.insert("x".into(), json!(x));
                args.insert("y".into(), json!(y));
            }
            ("scroll", Value::Object(args))
        }
        StepKind::Wait => ("wait", Value::Object(args)),
    }
}

fn stop_now(
    index: usize,
    stop_step: &mut Option<usize>,
    stopped: &mut Option<String>,
    reason: String,
) {
    if stopped.is_none() {
        *stopped = Some(reason);
        if stop_step.is_none() {
            *stop_step = Some(index + 1);
        }
    }
}

/// Runs a prepared plan step by step with local checks, stopping at the first failure.
pub async fn run_plan_bound<D: PlanDriver>(bound: &BoundPlan, driver: &mut D) -> PlanReport {
    let started = Instant::now();
    let total = bound.steps.len();
    let mut reports: Vec<Option<StepReport>> = vec![None; total];
    let mut stopped: Option<String> = None;
    let mut stop_step: Option<usize> = None;
    let mut fresh_state: Option<UiSnapshot> = Some(bound.start.clone());
    let mut last_known = bound.start.clone();
    let mut unchecked_ran = 0usize;
    let mut checks_passed = 0usize;

    for index in 0..total {
        let step = &bound.steps[index].step;
        let step_no = index + 1;
        let is_last = step_no == total;

        if let Some(reason) = driver.interruption() {
            stop_now(index, &mut stop_step, &mut stopped, reason);
            break;
        }

        let Some(fresh) = driver.fresh_snapshot().await else {
            stop_now(index,
                &mut stop_step,
                &mut stopped,
                format!("could not read the app's window before step {step_no}"),
            );
            break;
        };
        fresh_state = Some(fresh.clone());
        if let Some(reason) = surprise(&last_known, &fresh) {
            stop_now(index,
                &mut stop_step,
                &mut stopped,
                format!("{reason} (detected before step {step_no})"),
            );
            break;
        }
        last_known = fresh.clone();

        if step.kind == StepKind::Wait {
            let slept = driver.sleep(step.ms).await;
            if !slept {
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    driver
                        .interruption()
                        .unwrap_or_else(|| format!("stopped during the wait before step {step_no}")),
                );
                break;
            }
            let Some(after) = driver.fresh_snapshot().await else {
                reports[index] = Some(StepReport::new(
                    step_no,
                    step,
                    StepStatus::Failed,
                    "could not read the window after the wait",
                ));
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("could not read the app's window after step {step_no}"),
                );
                break;
            };
            fresh_state = Some(after.clone());
            let outcome = evaluate_expect(&step.expect, &fresh, &after, None, None);
            match outcome {
                CheckOutcome::NotChecked => {
                    unchecked_ran += 1;
                    reports[index] = Some(StepReport::new(step_no, step, StepStatus::Ran, "sent, not verified"));
                }
                CheckOutcome::Passed(detail) => {
                    checks_passed += 1;
                    reports[index] = Some(StepReport::new(
                        step_no,
                        step,
                        StepStatus::Ran,
                        format!("check passed: {detail}"),
                    ));
                }
                CheckOutcome::Failed(detail) => {
                    reports[index] = Some(StepReport::new(
                        step_no,
                        step,
                        StepStatus::FailedCheck,
                        format!("check failed: {detail}"),
                    ));
                    stop_now(index,
                        &mut stop_step,
                        &mut stopped,
                        format!("step {step_no} failed its check: {detail}"),
                    );
                    break;
                }
            }
            last_known = after.clone();
            if let Some(reason) = surprise(&fresh, &after) {
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("after step {step_no}: {reason}"),
                );
                break;
            }
            continue;
        }

        let fresh_id = match &bound.steps[index].target {
            Some(resolved) => match reread_target(resolved, &fresh) {
                Ok((id, _point)) => Some(id),
                Err(reason) => {
                    reports[index] = Some(StepReport::new(step_no, step, StepStatus::StaleTarget, reason.clone()));
                    stop_now(index,
                        &mut stop_step,
                        &mut stopped,
                        format!("step {step_no}: {reason}"),
                    );
                    break;
                }
            },
            None => None,
        };
        let (tool_name, tool_args) = build_tool_call(step, &bound.steps[index].target, fresh_id.as_deref());

        let mut approval: Option<String> = None;
        if step.risky {
            approval = Some(if step.title.trim().is_empty() {
                format!("{} step", step.kind.as_str())
            } else {
                step.title.clone()
            });
        } else if step.kind == StepKind::Key {
            approval = risky_chord_reason(step.keys.as_deref().unwrap_or(""));
        }
        if approval.is_none() {
            approval = driver.approval_label(tool_name, &tool_args, &fresh);
        }
        if let Some(label) = approval {
            let approved = driver.approve(step_no, step, &label, &fresh).await;
            if !approved {
                reports[index] = Some(StepReport::new(
                    step_no,
                    step,
                    StepStatus::Refused,
                    format!("not approved at the confirm gate (\"{label}\")"),
                ));
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("step {step_no} was refused at the confirm gate (\"{label}\")"),
                );
                break;
            }
            if let Some(reason) = driver.interruption() {
                stop_now(index, &mut stop_step, &mut stopped, reason);
                break;
            }
        }

        let quick_skip = driver.quick_clicks() && quick_click_pair(bound, index, &fresh);
        let observe_after = !quick_skip;
        let before_frame = if matches!(step.expect, Expect::RegionChange { .. }) {
            driver.capture_frame(fresh.window.hwnd)
        } else {
            None
        };
        let exec = driver
            .execute_step(step_no, step, tool_name, tool_args, &fresh, observe_after)
            .await;
        let action = match exec {
            Ok(action) => action,
            Err(err) => {
                reports[index] = Some(StepReport::new(step_no, step, StepStatus::Failed, err.clone()));
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("step {step_no} failed: {err}"),
                );
                break;
            }
        };
        if action.aborted_by_user {
            reports[index] = Some(StepReport::new(
                step_no,
                step,
                StepStatus::Failed,
                "stopped by the user",
            ));
            stop_now(index,
                &mut stop_step,
                &mut stopped,
                driver
                    .interruption()
                    .unwrap_or_else(|| format!("stopped by the user during step {step_no}")),
            );
            break;
        }

        if quick_skip {
            unchecked_ran += 1;
            reports[index] = Some(StepReport::new(step_no, step, StepStatus::Ran, "sent, not verified"));
            continue;
        }

        let after = match action.new_snapshot.clone() {
            Some(snapshot) => Some(snapshot),
            None => driver.fresh_snapshot().await,
        };
        let Some(after) = after else {
            reports[index] = Some(StepReport::new(
                step_no,
                step,
                StepStatus::Failed,
                "could not read the window after the step",
            ));
            stop_now(index,
                &mut stop_step,
                &mut stopped,
                format!("could not read the app's window after step {step_no}"),
            );
            break;
        };
        fresh_state = Some(after.clone());

        if matches!(step.expect, Expect::None) {
            unchecked_ran += 1;
            reports[index] = Some(StepReport::new(step_no, step, StepStatus::Ran, "sent, not verified"));
            last_known = after.clone();
            if let Some(reason) = surprise(&fresh, &after) {
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("after step {step_no}: {reason}"),
                );
                break;
            }
            continue;
        }

        let after_frame = if matches!(step.expect, Expect::RegionChange { .. }) {
            driver.capture_frame(after.window.hwnd)
        } else {
            None
        };
        let mut outcome = evaluate_expect(&step.expect, &fresh, &after, before_frame.as_ref(), after_frame.as_ref());
        if let CheckOutcome::Failed(strict_detail) = &outcome {
            if step.kind == StepKind::Type && !is_last {
                match input_tolerance(step, &after, is_last) {
                    InputTolerance::Continue(note) => {
                        outcome = CheckOutcome::Passed(format!("{note} (strict check said: {strict_detail})"));
                    }
                    InputTolerance::Stop(reason) => {
                        outcome = CheckOutcome::Failed(format!("{reason}; strict check said: {strict_detail}"));
                    }
                    InputTolerance::NotApplicable => {}
                }
            }
        }
        last_known = after.clone();
        match outcome {
            CheckOutcome::Passed(detail) => {
                checks_passed += 1;
                reports[index] = Some(StepReport::new(
                    step_no,
                    step,
                    StepStatus::Ran,
                    format!("check passed: {detail}"),
                ));
            }
            CheckOutcome::NotChecked => {
                unchecked_ran += 1;
                reports[index] = Some(StepReport::new(step_no, step, StepStatus::Ran, "sent, not verified"));
            }
            CheckOutcome::Failed(detail) => {
                reports[index] = Some(StepReport::new(
                    step_no,
                    step,
                    StepStatus::FailedCheck,
                    format!("check failed: {detail}"),
                ));
                stop_now(index,
                    &mut stop_step,
                    &mut stopped,
                    format!("step {step_no} failed its check: {detail}"),
                );
                break;
            }
        }
        if let Some(reason) = surprise(&fresh, &after) {
            stop_now(index,
                &mut stop_step,
                &mut stopped,
                format!("after step {step_no}: {reason}"),
            );
            break;
        }
    }

    let final_steps: Vec<StepReport> = (0..total)
        .map(|index| {
            reports[index].clone().unwrap_or_else(|| {
                StepReport::new(
                    index + 1,
                    &bound.steps[index].step,
                    StepStatus::NotRun,
                    "not run",
                )
            })
        })
        .collect();
    let ran = final_steps.iter().filter(|s| s.status.ran()).count();
    if stopped.is_some() && stop_step.is_none() {
        stop_step = final_steps
            .iter()
            .find(|s| s.status == StepStatus::NotRun)
            .map(|s| s.index);
    }
    PlanReport {
        steps: final_steps,
        ran,
        stop_step,
        stopped,
        unchecked_ran,
        checks_passed,
        fresh: fresh_state,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rashy_uia::{UiAction, WindowInfo};
    use std::collections::VecDeque;

    fn node(id: &str, role: &str, name: &str) -> UiNode {
        UiNode {
            id: id.into(),
            role: role.into(),
            name: name.into(),
            rect: Rect { left: 10, top: 10, right: 90, bottom: 40 },
            is_enabled: true,
            actions: vec![UiAction::Invoke],
            ..Default::default()
        }
    }

    fn field(id: &str, name: &str, value: Option<&str>, focused: bool) -> UiNode {
        UiNode {
            id: id.into(),
            role: "edit".into(),
            name: name.into(),
            value: value.map(str::to_string),
            rect: Rect { left: 10, top: 60, right: 300, bottom: 90 },
            has_focus: focused,
            is_enabled: true,
            actions: vec![UiAction::Value],
            ..Default::default()
        }
    }

    fn snap(nodes: Vec<UiNode>) -> UiSnapshot {
        UiSnapshot {
            window: WindowInfo {
                hwnd: 42,
                title: "Calculator".into(),
                process_name: "Calculator".into(),
                rect: Rect { left: 0, top: 0, right: 800, bottom: 600 },
                ..Default::default()
            },
            nodes,
            ..Default::default()
        }
    }

    fn calculator() -> UiSnapshot {
        snap(vec![
            node("e1", "btn", "7"),
            node("e2", "btn", "Plus"),
            node("e3", "btn", "1"),
            node("e4", "btn", "Equals"),
            field("e5", "Display", Some("0"), false),
        ])
    }

    fn checkerboard() -> UiSnapshot {
        let mut s = calculator();
        s.nodes.push(UiNode {
            id: "e6".into(),
            role: "chk".into(),
            name: "Wi-Fi".into(),
            state: Some("unchecked".into()),
            rect: Rect { left: 400, top: 10, right: 460, bottom: 40 },
            is_enabled: true,
            actions: vec![UiAction::Toggle],
            ..Default::default()
        });
        s
    }

    fn frame(hwnd: isize, luma: Vec<u8>) -> LumaFrame {
        LumaFrame::from_luma(hwnd, (0, 0, 960, 540), luma)
    }

    // ---- schema & validation ----

    #[test]
    fn parses_all_step_kinds_and_defaults() {
        let args = json!({
            "app": "Calculator",
            "steps": [
                {"kind": "click", "id": "e1", "expect": {"kind": "tree_text", "text": "7"}},
                {"kind": "double_click", "name": "Row", "risky": true},
                {"kind": "type", "text": "12+3", "clear": true, "press_enter": true, "expect": "none"},
                {"kind": "key", "keys": "enter"},
                {"kind": "scroll", "direction": "Up", "amount": 3},
                {"kind": "scroll"},
                {"kind": "wait", "ms": 250, "expect": {"kind": "screen_change"}},
                {"kind": "click", "x": 5, "y": 6, "expect": {"kind": "region_change", "x": 1, "y": 2, "w": 30, "h": 20}}
            ]
        });
        let plan = parse_plan_shape(&args).unwrap();
        assert_eq!(plan.app.as_deref(), Some("Calculator"));
        assert_eq!(plan.steps.len(), 8);
        assert_eq!(plan.steps[0].kind, StepKind::Click);
        assert_eq!(plan.steps[0].expect, Expect::TreeText("7".into()));
        assert_eq!(plan.steps[0].title, "click id e1");
        assert_eq!(plan.steps[1].kind, StepKind::DoubleClick);
        assert!(plan.steps[1].risky);
        assert_eq!(plan.steps[1].target.name.as_deref(), Some("Row"));
        assert_eq!(plan.steps[2].kind, StepKind::Type);
        assert!(plan.steps[2].clear && plan.steps[2].press_enter);
        assert_eq!(plan.steps[2].expect, Expect::None);
        assert_eq!(plan.steps[3].keys.as_deref(), Some("enter"));
        assert_eq!(plan.steps[4].direction, "up");
        assert_eq!(plan.steps[4].amount, 3);
        assert_eq!(plan.steps[5].direction, "down");
        assert_eq!(plan.steps[5].amount, DEFAULT_SCROLL_AMOUNT);
        assert_eq!(plan.steps[6].ms, 250);
        assert_eq!(plan.steps[6].expect, Expect::ScreenChange);
        assert_eq!(
            plan.steps[7].expect,
            Expect::RegionChange { x: 1, y: 2, w: 30, h: 20 }
        );
    }

    #[test]
    fn refuses_long_plans_whole_and_reports_the_limit() {
        let steps: Vec<Value> = (0..MAX_PLAN_STEPS + 1)
            .map(|_| json!({"kind": "click", "id": "e1"}))
            .collect();
        let err = parse_plan_shape(&json!({"steps": steps})).unwrap_err();
        assert!(err.0.contains("at most 12 steps"), "{}", err.0);
        assert!(err.0.contains("nothing was run"), "{}", err.0);
        // Exactly 12 is accepted.
        let ok: Vec<Value> = (0..MAX_PLAN_STEPS)
            .map(|_| json!({"kind": "click", "id": "e1"}))
            .collect();
        assert_eq!(parse_plan_shape(&json!({"steps": ok})).unwrap().steps.len(), 12);
    }

    #[test]
    fn rejects_invalid_step_shapes_with_step_numbers() {
        let cases = [
            (json!({}), "needs \"steps\""),
            (json!({"steps": []}), "at least 1 step"),
            (json!({"steps": [{"kind": "tap", "id": "e1"}]}), "kind must be one of"),
            (json!({"steps": [{"kind": "click"}]}), "needs a target"),
            (json!({"steps": [{"kind": "click", "x": 5}]}), "x and y must be given together"),
            (json!({"steps": [{"kind": "type", "id": "e1"}]}), "needs a string \"text\""),
            (json!({"steps": [{"kind": "key", "id": "e1"}]}), "needs a non-empty \"keys\""),
            (json!({"steps": [{"kind": "scroll", "direction": "sideways"}]}), "scroll direction"),
            (json!({"steps": [{"kind": "scroll", "amount": 0}]}), "scroll amount"),
            (json!({"steps": [{"kind": "wait"}]}), "wait needs \"ms\""),
            (json!({"steps": [{"kind": "wait", "ms": 20000}]}), "wait ms must be"),
            (json!({"steps": [{"kind": "click", "id": "e1", "expect": {"kind": "tree_text"}}]}), "tree_text needs"),
            (json!({"steps": [{"kind": "click", "id": "e1", "expect": {"kind": "region_change", "x": 1, "y": 2, "w": 0, "h": 4}}]}), "must be positive"),
            (json!({"steps": [{"kind": "type", "text": "x", "expect": {"kind": "region_change", "x": 1, "y": 2, "w": 4, "h": 4}}]}), "only applies to click"),
            (json!({"steps": [{"kind": "click", "id": "e1", "expect": {"kind": "magic"}}]}), "expect.kind must be one of"),
            (json!({"steps": [{"kind": "click", "id": "e1", "risky": "yes"}]}), "risky must be true or false"),
        ];
        for (args, needle) in cases {
            let err = parse_plan_shape(&args).unwrap_err();
            assert!(err.0.contains(needle), "expected {needle:?} in {:?}", err.0);
        }
        let long_text = "x".repeat(MAX_TYPE_CHARS + 1);
        let err = parse_plan_shape(&json!({"steps": [{"kind": "type", "text": long_text}]})).unwrap_err();
        assert!(err.0.contains("more than one step may type"), "{}", err.0);
    }

    #[test]
    fn prepare_plan_checks_app_targets_and_checkbox_checks() {
        let s = checkerboard();
        let plan = json!({"app": "calc", "steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "tree_text", "text": "text 7"}},
            {"kind": "click", "id": "e2"}
        ]});
        let bound = prepare_plan(&plan, &s).unwrap();
        assert_eq!(bound.steps.len(), 2);
        assert_eq!(bound.steps[0].target.as_ref().unwrap().role, "btn");
        assert_eq!(bound.steps[1].target.as_ref().unwrap().name, "Plus");

        // Wrong app: refused whole.
        let err = prepare_plan(&json!({"app": "Safari", "steps": [{"kind": "click", "id": "e1"}]}), &s).unwrap_err();
        assert!(err.0.contains("does not match the current window"), "{}", err.0);

        // Missing target: refused whole.
        let err = prepare_plan(&json!({"steps": [{"kind": "click", "name": "9"}]}), &s).unwrap_err();
        assert!(err.0.contains("was not found in the current tree"), "{}", err.0);
        let err = prepare_plan(&json!({"steps": [{"kind": "click", "id": "e99"}]}), &s).unwrap_err();
        assert!(err.0.contains("was not found"), "{}", err.0);

        // Checkbox/radio/switch click without tree_text is refused.
        let err = prepare_plan(
            &json!({"steps": [{"kind": "click", "name": "Wi-Fi", "expect": {"kind": "screen_change"}}]}),
            &s,
        )
        .unwrap_err();
        assert!(err.0.contains("checkbox/switch/radio"), "{}", err.0);
        let err = prepare_plan(&json!({"steps": [{"kind": "click", "name": "Wi-Fi"}]}), &s).unwrap_err();
        assert!(err.0.contains("checkbox/switch/radio"), "{}", err.0);
        // With tree_text it binds.
        let ok = prepare_plan(
            &json!({"steps": [{"kind": "click", "name": "Wi-Fi", "expect": {"kind": "tree_text", "text": "checked"}}]}),
            &s,
        )
        .unwrap();
        assert!(ok.steps[0].target.as_ref().unwrap().is_toggle);
    }

    // ---- stale target re-resolution ----

    #[test]
    fn reread_target_matches_role_and_name_across_positional_ids() {
        let start = calculator();
        let bound = prepare_plan(&json!({"steps": [{"kind": "click", "name": "Plus"}]}), &start).unwrap();
        let target = bound.steps[0].target.as_ref().unwrap();
        assert_eq!(target.id, "e2");
        // Fresh snapshot renumbered ids but kept role+name.
        let mut fresh = snap(vec![
            node("e1", "text", "Result"),
            node("e2", "btn", "7"),
            node("e3", "btn", "Plus"),
        ]);
        fresh.window.hwnd = 42;
        let (id, point) = reread_target(target, &fresh).unwrap();
        assert_eq!(id, "e3");
        assert_eq!(point, (50, 25));

        // Renamed: stale target with both names.
        let renamed = snap(vec![node("e1", "btn", "7"), node("e2", "btn", "Delete")]);
        let err = reread_target(target, &renamed).unwrap_err();
        assert!(err.contains("stale target"), "{err}");
        assert!(err.contains("Plus") && err.contains("Delete"), "{err}");

        // Gone: stale target.
        let gone = snap(vec![node("e1", "btn", "7")]);
        let err = reread_target(target, &gone).unwrap_err();
        assert!(err.contains("no longer in the tree"), "{err}");
    }

    #[test]
    fn reread_target_handles_duplicate_names_by_occurrence_and_disabled_targets() {
        let mut first = node("e1", "btn", "Add");
        first.rect = Rect { left: 0, top: 0, right: 20, bottom: 20 };
        let mut second = node("e2", "btn", "Add");
        second.rect = Rect { left: 100, top: 0, right: 120, bottom: 20 };
        let start = snap(vec![first.clone(), second.clone()]);
        let bound = prepare_plan(&json!({"steps": [{"kind": "click", "id": "e2"}]}), &start).unwrap();
        let target = bound.steps[0].target.as_ref().unwrap();
        assert_eq!(target.occurrence, 1);
        let mut earlier = node("e0", "btn", "Other");
        earlier.rect = Rect { left: 50, top: 50, right: 70, bottom: 70 };
        let fresh = snap(vec![earlier, first, second]);
        let (id, _) = reread_target(target, &fresh).unwrap();
        assert_eq!(id, "e2");
        // Second duplicate disabled -> stale.
        let mut fresh_disabled = fresh.clone();
        fresh_disabled.nodes[2].is_enabled = false;
        let err = reread_target(target, &fresh_disabled).unwrap_err();
        assert!(err.contains("disabled"), "{err}");
    }

    // ---- checks ----

    #[test]
    fn tree_text_requires_new_or_more_occurrences_and_ignores_bidi_marks() {
        let before = snap(vec![field("e1", "Display", Some("0"), false)]);
        let after_new = snap(vec![field("e1", "Display", Some("text \u{200e}84"), false)]);
        assert!(matches!(
            evaluate_expect(&Expect::TreeText("text 84".into()), &before, &after_new, None, None),
            CheckOutcome::Passed(_)
        ));

        // Pre-existing text that stays once does not pass.
        let unchanged = snap(vec![node("e1", "text", "Wi-Fi")]);
        let outcome = evaluate_expect(&Expect::TreeText("Wi-Fi".into()), &unchanged, &unchanged, None, None);
        match outcome {
            CheckOutcome::Failed(detail) => {
                assert!(detail.contains("does not show new text"), "{detail}");
                assert!(detail.contains("shows instead"), "{detail}");
                assert!(detail.contains("Wi-Fi"), "{detail}");
            }
            other => panic!("expected failure, got {other:?}"),
        }

        // Appearing one more time passes: before once, after twice.
        let once = snap(vec![node("e1", "text", "Saved")]);
        let twice = snap(vec![node("e1", "text", "Saved"), node("e2", "text", "Saved")]);
        assert!(matches!(
            evaluate_expect(&Expect::TreeText("Saved".into()), &once, &twice, None, None),
            CheckOutcome::Passed(_)
        ));
        // Disappearing fails.
        assert!(matches!(
            evaluate_expect(&Expect::TreeText("Saved".into()), &twice, &once, None, None),
            CheckOutcome::Failed(_)
        ));
    }

    #[test]
    fn seen_instead_reports_role_matching_lines() {
        let tree = tree_text(&snap(vec![
            field("e1", "Display", Some("text 12"), false),
            node("e2", "text", "text 7"),
            node("e3", "btn", "Clear"),
        ]));
        let seen = seen_instead("text 84", &tree).unwrap();
        assert!(seen.contains("text 12"), "{seen}");
        assert!(seen.contains("Clear") || !seen.is_empty());
    }

    #[test]
    fn screen_change_compares_the_tree() {
        let before = snap(vec![node("e1", "btn", "7")]);
        let after = snap(vec![node("e1", "btn", "7"), node("e2", "text", "7")]);
        assert!(matches!(
            evaluate_expect(&Expect::ScreenChange, &before, &after, None, None),
            CheckOutcome::Passed(_)
        ));
        assert!(matches!(
            evaluate_expect(&Expect::ScreenChange, &before, &before, None, None),
            CheckOutcome::Failed(_)
        ));
    }

    #[test]
    fn region_change_uses_before_and_after_frames() {
        use rashy_cursor::cv_watch::{CV_H, CV_W};
        let before = snap(vec![node("e1", "btn", "7")]);
        let after = before.clone();
        let mut changed_luma = vec![10u8; CV_W * CV_H];
        // CV frame is 96x54 over 960x540 => one CV pixel = 10 screen px; rect (10,10,200,200) maps to x 1..21, y 1..21.
        for y in 2..20 {
            for x in 2..20 {
                changed_luma[y * CV_W + x] = 220;
            }
        }
        let bf = frame(42, vec![10u8; CV_W * CV_H]);
        let af = frame(42, changed_luma);
        let expect = Expect::RegionChange { x: 10, y: 10, w: 200, h: 200 };
        assert!(matches!(
            evaluate_expect(&expect, &before, &after, Some(&bf), Some(&af)),
            CheckOutcome::Passed(_)
        ));
        // Same frames -> unchanged.
        assert!(matches!(
            evaluate_expect(&expect, &before, &after, Some(&bf), Some(&bf)),
            CheckOutcome::Failed(_)
        ));
        // Missing frames -> failed with a clear reason, not a panic.
        match evaluate_expect(&expect, &before, &after, None, None) {
            CheckOutcome::Failed(detail) => assert!(detail.contains("no before/after screen frame"), "{detail}"),
            other => panic!("expected failure, got {other:?}"),
        }
        // Different window frames cannot be compared.
        let other = frame(7, vec![10u8; CV_W * CV_H]);
        match evaluate_expect(&expect, &before, &after, Some(&bf), Some(&other)) {
            CheckOutcome::Failed(detail) => assert!(detail.contains("could not compare"), "{detail}"),
            other => panic!("expected failure, got {other:?}"),
        }
        // Expect::None is not checked.
        assert_eq!(evaluate_expect(&Expect::None, &before, &after, None, None), CheckOutcome::NotChecked);
    }

    // ---- input tolerance ----

    #[test]
    fn input_tolerance_accepts_matching_or_focused_fields_and_rejects_other_text() {
        let step = |text: &str, expect: &str| PlanStep {
            kind: StepKind::Type,
            title: "type".into(),
            target: Target::default(),
            text: Some(text.into()),
            keys: None,
            press_enter: false,
            clear: false,
            direction: "down".into(),
            amount: 6,
            ms: 0,
            expect: Expect::TreeText(expect.into()),
            risky: false,
        };
        let holding = |value: Option<&str>, focused: bool| snap(vec![field("e1", "Name", value, focused)]);

        // Holds the typed text apart from case/spaces.
        let s = step("hello world", "text Hello World");
        assert!(expects_typed_input("text Hello World", "hello world"));
        assert!(matches!(
            input_tolerance(&s, &holding(Some("Hello   World"), true), false),
            InputTolerance::Continue(_)
        ));
        // Field has focus with no readable value.
        assert!(matches!(
            input_tolerance(&s, &holding(None, true), false),
            InputTolerance::Continue(_)
        ));
        // Still filling (prefix).
        assert!(matches!(
            input_tolerance(&s, &holding(Some("Hello"), true), false),
            InputTolerance::Continue(_)
        ));
        // Holds something else -> stop.
        match input_tolerance(&s, &holding(Some("Goodbye"), true), false) {
            InputTolerance::Stop(reason) => assert!(reason.contains("Goodbye"), "{reason}"),
            other => panic!("expected stop, got {other:?}"),
        }
        // No focused field -> not applicable (the strict check stands).
        assert_eq!(
            input_tolerance(&s, &holding(Some("Hello World"), false), false),
            InputTolerance::NotApplicable
        );
        // Last step is always strict.
        assert_eq!(
            input_tolerance(&s, &holding(Some("Hello World"), true), true),
            InputTolerance::NotApplicable
        );
        // Check that says more than the input is a real check, not a repeat.
        let more = step("hello", "Inbox — hello");
        assert!(!expects_typed_input("Inbox — hello", "hello"));
        assert_eq!(
            input_tolerance(&more, &holding(Some("hello"), true), false),
            InputTolerance::NotApplicable
        );
        // Calculator-style words the app does not use: typed 12*7, check "text 12×7".
        let calc = step("12*7", "text 12×7");
        assert!(expects_typed_input("text 12×7", "12*7"));
        assert!(matches!(
            input_tolerance(&calc, &holding(Some("12×7"), true), false),
            InputTolerance::Continue(_)
        ));
        // Grouped digits: typed 1368, check "text 1,368".
        assert!(expects_typed_input("text 1,368", "1368"));
        // Non-type steps keep strict checks.
        let click = PlanStep { kind: StepKind::Click, ..s.clone() };
        assert_eq!(
            input_tolerance(&click, &holding(Some("Hello World"), true), false),
            InputTolerance::NotApplicable
        );
    }

    // ---- stop rules ----

    #[test]
    fn surprise_detects_dialogs_window_changes_and_ignores_stable_window() {
        let base = calculator();
        assert_eq!(surprise(&base, &base), None);
        // New dialog layer node.
        let mut with_dialog = base.clone();
        let mut dialog = node("e9", "button", "Replace");
        dialog.layer = Some(UiLayer::Dialog);
        with_dialog.nodes.push(dialog);
        let reason = surprise(&base, &with_dialog).unwrap();
        assert!(reason.contains("dialog or sheet") && reason.contains("Replace"), "{reason}");
        // Already-present dialog does not re-trigger.
        let mut with_dialog2 = with_dialog.clone();
        with_dialog2.nodes.push(node("e10", "text", "More"));
        assert_eq!(surprise(&with_dialog, &with_dialog2), None);
        // Window change.
        let mut other_window = base.clone();
        other_window.window.hwnd = 99;
        other_window.window.title = "Safari".into();
        let reason = surprise(&base, &other_window).unwrap();
        assert!(reason.contains("current window changed"), "{reason}");
        // Title-only change is ordinary use.
        let mut retitled = base.clone();
        retitled.window.title = "Calculator — edited".into();
        assert_eq!(surprise(&base, &retitled), None);
    }

    // ---- quick clicks ----

    #[test]
    fn quick_click_pairs_require_unchecked_element_clicks_and_skip_risky_targets() {
        let s = calculator();
        let bound = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "name": "7"},
                {"kind": "click", "name": "Plus"},
                {"kind": "click", "name": "1", "expect": {"kind": "tree_text", "text": "12"}}
            ]}),
            &s,
        )
        .unwrap();
        assert!(quick_click_pair(&bound, 0, &s));
        // The next step's own check does not block skipping step 1's post-click read.
        assert!(quick_click_pair(&bound, 1, &s));
        // Last step has no next step.
        assert!(!quick_click_pair(&bound, 2, &s));

        // Checked click is not quick.
        let checked = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "name": "7", "expect": {"kind": "tree_text", "text": "7"}},
                {"kind": "click", "name": "Plus"}
            ]}),
            &s,
        )
        .unwrap();
        assert!(!quick_click_pair(&checked, 0, &s));

        // Coordinate click is not quick.
        let xy = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "x": 20, "y": 20},
                {"kind": "click", "name": "Plus"}
            ]}),
            &s,
        )
        .unwrap();
        assert!(!quick_click_pair(&xy, 0, &s));

        // Consequential, protected, toggle, risky and download targets are excluded.
        let mut s2 = s.clone();
        s2.nodes.push(node("e20", "btn", "Send"));
        let send = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "name": "7"},
                {"kind": "click", "name": "Send"}
            ]}),
            &s2,
        )
        .unwrap();
        assert!(!quick_click_pair(&send, 0, &s2));
        let mut s3 = s.clone();
        s3.nodes[1].is_protected = true;
        let protected = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "id": "e1"},
                {"kind": "click", "id": "e2"}
            ]}),
            &s3,
        )
        .unwrap();
        assert!(!quick_click_pair(&protected, 0, &s3));
        let risky = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "name": "7", "risky": true},
                {"kind": "click", "name": "Plus"}
            ]}),
            &s,
        )
        .unwrap();
        assert!(!quick_click_pair(&risky, 0, &s));
        let mut s4 = s.clone();
        s4.nodes[0].name = "Download PDF".into();
        let download = prepare_plan(
            &json!({"steps": [
                {"kind": "click", "id": "e1"},
                {"kind": "click", "id": "e2"}
            ]}),
            &s4,
        )
        .unwrap();
        assert!(!quick_click_pair(&download, 0, &s4));
    }

    // ---- risky chords ----

    #[test]
    fn risky_chords_ask_for_unknown_shortcuts_but_not_typing_or_safe_edits() {
        for safe in ["7", "=", "+", "shift+8", "cmd+a", "cmd+c", "cmd+v", "cmd+z", "cmd+shift+z", "cmd+left", "ctrl+l", "enter", "escape", "tab"] {
            assert!(risky_chord_reason(safe).is_none(), "{safe} should be safe");
        }
        for risky in ["cmd+q", "cmd+w", "cmd+shift+w", "cmd+return", "alt+f4", "ctrl+w", "shift+delete", "cmd+plus+x"] {
            assert!(risky_chord_reason(risky).is_some(), "{risky} should need approval");
        }
        let reason = risky_chord_reason("cmd+q").unwrap();
        assert!(reason.contains("quits"), "{reason}");
        let reason = risky_chord_reason("cmd+plus+x").unwrap();
        assert!(reason.contains("not a chord this can read"), "{reason}");
    }

    // ---- runner with a fake driver ----

    struct FakeDriver {
        snapshots: VecDeque<UiSnapshot>,
        current: UiSnapshot,
        frames: VecDeque<Option<LumaFrame>>,
        approvals: Vec<(usize, String)>,
        approve_result: bool,
        executed: Vec<(String, Value, bool)>,
        sleep_ms: u64,
        quick: bool,
        interrupted_after: Option<usize>,
        /// Called before each step's pre-read snapshot is returned, to simulate app state changes.
        between_steps: Option<Box<dyn FnMut(usize, &mut UiSnapshot) + Send>>,
        /// Called after each execution to update the screen.
        on_execute: Option<Box<dyn FnMut(usize, &str, &Value, &mut UiSnapshot, &mut VecDeque<UiSnapshot>) + Send>>,
    }

    impl FakeDriver {
        fn new(start: UiSnapshot) -> Self {
            Self {
                snapshots: VecDeque::new(),
                current: start,
                frames: VecDeque::new(),
                approvals: Vec::new(),
                approve_result: true,
                executed: Vec::new(),
                sleep_ms: 0,
                quick: true,
                interrupted_after: None,
                between_steps: None,
                on_execute: None,
            }
        }
    }

    fn fake_action(tool: &str) -> ExecutedAction {
        ExecutedAction {
            tool: tool.to_string(),
            summary: format!("did {tool}"),
            output: format!("ok {tool}"),
            duration_ms: 1,
            dispatched_at_offset_ms: 0,
            observation_ms: 0,
            observed_effect: true,
            cv_checked: false,
            uia_full_snapshots: 0,
            image_meta: None,
            scroll_panel_rect: None,
            scroll_point: None,
            new_snapshot: None,
            attached_image: None,
            aborted_by_user: false,
        }
    }

    impl PlanDriver for FakeDriver {
        async fn fresh_snapshot(&mut self) -> Option<UiSnapshot> {
            let mut snap = self
                .snapshots
                .pop_front()
                .unwrap_or_else(|| self.current.clone());
            if let Some(hook) = self.between_steps.as_mut() {
                let idx = self.executed.len();
                hook(idx, &mut snap);
            }
            self.current = snap.clone();
            Some(snap)
        }

        fn capture_frame(&mut self, _hwnd: isize) -> Option<LumaFrame> {
            self.frames.pop_front().flatten()
        }

        fn approval_label(&self, tool: &str, args: &Value, _snap: &UiSnapshot) -> Option<String> {
            let name = args.get("name").and_then(Value::as_str).unwrap_or("");
            let risky_label = rashy_providers::is_consequential_step(tool, args)
                || rashy_providers::is_consequential_label(name);
            risky_label.then(|| name.to_string())
        }

        async fn approve(&mut self, step_index: usize, _step: &PlanStep, label: &str, _snap: &UiSnapshot) -> bool {
            self.approvals.push((step_index, label.to_string()));
            self.approve_result
        }

        async fn execute_step(
            &mut self,
            _step_index: usize,
            _step: &PlanStep,
            tool: &'static str,
            args: Value,
            _before_snap: &UiSnapshot,
            observe_after: bool,
        ) -> Result<ExecutedAction, String> {
            self.executed.push((tool.to_string(), args.clone(), observe_after));
            if let Some(hook) = self.on_execute.as_mut() {
                hook(self.executed.len(), tool, &args, &mut self.current, &mut self.snapshots);
            }
            let mut action = fake_action(tool);
            if observe_after {
                action.new_snapshot = self.snapshots.pop_front().or_else(|| Some(self.current.clone()));
                if let Some(snap) = action.new_snapshot.as_ref() {
                    self.current = snap.clone();
                }
            }
            Ok(action)
        }

        fn interruption(&mut self) -> Option<String> {
            match self.interrupted_after {
                Some(n) if self.executed.len() >= n => Some("interrupted by user".into()),
                _ => None,
            }
        }

        async fn sleep(&mut self, ms: u64) -> bool {
            self.sleep_ms += ms;
            if let Some(hook) = self.on_execute.as_mut() {
                hook(self.executed.len() + 100, "wait", &json!({"ms": ms}), &mut self.current, &mut self.snapshots);
            }
            true
        }

        fn quick_clicks(&self) -> bool {
            self.quick
        }
    }

    fn keypad_plan() -> (UiSnapshot, Value) {
        let start = calculator();
        let args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "tree_text", "text": "text 7"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "tree_text", "text": "text 7+"}},
            {"kind": "click", "name": "1", "expect": {"kind": "tree_text", "text": "text 7+1"}}
        ]});
        (start, args)
    }

    #[tokio::test]
    async fn run_plan_runs_all_checked_steps_in_order_with_fresh_ids() {
        let (start, args) = keypad_plan();
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        // Pre-reads before each step + after-snapshots via execute.
        driver.on_execute = Some(Box::new(|n, _tool, args, current, _queue| {
            let label = args.get("name").and_then(Value::as_str).unwrap_or("");
            if label == "7" {
                current.nodes[4].value = Some("text 7".into());
            } else if label == "Plus" {
                current.nodes[4].value = Some("text 7+".into());
            } else if label == "1" {
                current.nodes[4].value = Some("text 7+1".into());
            }
            // Renumber all ids on each mutation to emulate positional snapshots.
            for (i, node) in current.nodes.iter_mut().enumerate() {
                node.id = format!("e{}", i + 1);
            }
            let _ = n;
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert_eq!(report.ran, 3);
        assert_eq!(report.unchecked_ran, 0);
        assert_eq!(report.checks_passed, 3);
        assert_eq!(report.steps.len(), 3);
        assert!(report.steps.iter().all(|s| s.status == StepStatus::Ran));
        assert_eq!(driver.executed.len(), 3);
        assert_eq!(driver.executed[0].0, "click");
        assert_eq!(driver.executed[0].1["name"], "7");
        assert_eq!(driver.executed[1].1["name"], "Plus");
        assert_eq!(driver.executed[2].1["name"], "1");
        // Every checked step observed the result.
        assert!(driver.executed.iter().all(|(_, _, observe)| *observe));
        let text = report.to_model_text();
        assert!(text.contains("all 3 step(s) ran"), "{text}");
        assert!(text.contains("check passed"), "{text}");
        assert!(report.fresh.is_some());
    }

    #[tokio::test]
    async fn run_plan_stops_at_first_failed_check_and_reports_instead_text() {
        let (start, _) = keypad_plan();
        let args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "tree_text", "text": "text 7"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "tree_text", "text": "text 84"}},
            {"kind": "click", "name": "1", "expect": {"kind": "tree_text", "text": "text 7+1"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, args, current, _queue| {
            let label = args.get("name").and_then(Value::as_str).unwrap_or("");
            if label == "7" {
                current.nodes[4].value = Some("text 7".into());
            } else if label == "Plus" {
                current.nodes[4].value = Some("text 12".into());
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 2);
        assert_eq!(report.steps[0].status, StepStatus::Ran);
        assert_eq!(report.steps[1].status, StepStatus::FailedCheck);
        assert_eq!(report.steps[2].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 2, "the third step must not run");
        let reason = report.stopped.as_deref().unwrap();
        assert!(reason.contains("step 2 failed its check"), "{reason}");
        let text = report.to_model_text();
        assert!(text.contains("ran, check FAILED"), "{text}");
        assert!(text.contains("shows instead"), "{text}");
        assert!(text.contains("text 12"), "{text}");
        assert!(report.fresh.is_some());
    }

    #[tokio::test]
    async fn run_plan_stops_before_next_step_on_dialog_or_window_change() {
        let (start, _) = keypad_plan();
        let args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "screen_change"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            let mut dialog = node("e9", "button", "Save changes?");
            dialog.layer = Some(UiLayer::Dialog);
            current.nodes.push(dialog);
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        let reason = report.stopped.as_deref().unwrap();
        assert!(reason.contains("dialog or sheet") && reason.contains("Save changes?"), "{reason}");

        // Window change detected before the next step.
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e8", "text", "changed"));
        }));
        driver.between_steps = Some(Box::new(|executed, snap| {
            if executed >= 1 {
                snap.window.hwnd = 777;
                snap.window.title = "Safari".into();
                snap.window.process_name = "Safari".into();
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::NotRun);
        let reason = report.stopped.as_deref().unwrap();
        assert!(reason.contains("current window changed"), "{reason}");
    }

    #[tokio::test]
    async fn run_plan_asks_before_risky_or_consequential_steps_and_stops_on_refusal() {
        let start = snap(vec![node("e1", "btn", "7"), node("e2", "btn", "Send")]);
        let args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "Send", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e3", "text", "changed"));
        }));
        driver.approve_result = false;
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::Refused);
        assert_eq!(report.steps[2].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        assert_eq!(driver.approvals.len(), 1);
        assert_eq!(driver.approvals[0].0, 2);
        assert_eq!(driver.approvals[0].1, "Send");
        assert!(report.stopped.as_deref().unwrap().contains("refused at the confirm gate"));

        // Approved: runs the consequential step (per-step consent, not only global risky flag).
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e3", "text", "changed"));
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 3);
        assert_eq!(driver.approvals.len(), 1);
        assert_eq!(driver.approvals[0].0, 2);

        // A step marked risky asks even when its label is harmless.
        let risky_plan = json!({"steps": [
            {"kind": "key", "keys": "delete", "risky": true, "expect": {"kind": "screen_change"}}
        ]});
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e3", "text", "deleted"));
        }));
        let bound = prepare_plan(&risky_plan, &start).unwrap();
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none());
        assert_eq!(driver.approvals.len(), 1);
        assert_eq!(driver.approvals[0].1, "press delete");
        assert_eq!(driver.executed[0].0, "hotkey");

        // Risky chord without risky flag still asks.
        let chord_plan = json!({"steps": [
            {"kind": "key", "keys": "cmd+q", "expect": {"kind": "screen_change"}}
        ]});
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e3", "text", "changed"));
        }));
        let bound = prepare_plan(&chord_plan, &start).unwrap();
        let _ = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(driver.approvals.len(), 1);
        assert!(driver.approvals[0].1.contains("quits"), "{:?}", driver.approvals);
    }

    #[tokio::test]
    async fn run_plan_stops_at_stale_or_renamed_target_before_clicking() {
        let start = snap(vec![node("e1", "btn", "7"), node("e2", "btn", "Plus")]);
        let args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|n, _tool, args, current, _queue| {
            if n == 1 {
                current.nodes[1].name = "Delete".into();
            } else if args.get("name").and_then(Value::as_str) == Some("Plus") {
                current.nodes[0].name = "9".into();
            }
        }));
        // Step 2's pre-read sees Plus renamed to Delete.
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::StaleTarget);
        assert_eq!(report.steps[2].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        let detail = &report.steps[1].detail;
        assert!(detail.contains("stale target") && detail.contains("Plus") && detail.contains("Delete"), "{detail}");

        // Target disappears entirely before step 3.
        let gone_args = json!({"steps": [
            {"kind": "click", "name": "7", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "screen_change"}},
            {"kind": "click", "name": "Plus", "expect": {"kind": "screen_change"}}
        ]});
        let gone_bound = prepare_plan(&gone_args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|n, _tool, _args, current, _queue| {
            if n == 1 {
                current.nodes.push(node("e9", "text", "changed"));
            } else if n == 2 {
                current.nodes.retain(|node| node.name != "Plus");
                current.nodes.push(node("e10", "text", "changed again"));
            }
        }));
        let report = run_plan_bound(&gone_bound, &mut driver).await;
        assert_eq!(report.ran, 2);
        assert_eq!(report.steps[2].status, StepStatus::StaleTarget);
        assert_eq!(driver.executed.len(), 2);
        assert!(report.steps[2].detail.contains("no longer in the tree"), "{:?}", report.steps[2].detail);
    }

    #[tokio::test]
    async fn run_plan_reports_unchecked_steps_as_sent_not_verified() {
        let start = snap(vec![node("e1", "btn", "7"), node("e2", "btn", "Plus")]);
        let args = json!({"steps": [
            {"kind": "click", "name": "7"},
            {"kind": "click", "name": "Plus", "expect": {"kind": "screen_change"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e3", "text", "changed"));
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 2);
        assert_eq!(report.unchecked_ran, 1);
        assert_eq!(report.checks_passed, 1);
        assert_eq!(report.steps[0].detail, "sent, not verified");
        let text = report.to_model_text();
        assert!(text.contains("sent, not verified"), "{text}");
        assert!(text.contains("had no check and were sent, not verified"), "{text}");
    }

    #[tokio::test]
    async fn run_plan_quick_clicks_skip_observation_only_when_enabled_and_stop_on_dialog() {
        let start = snap(vec![
            node("e1", "btn", "7"),
            node("e2", "btn", "Plus"),
            node("e3", "btn", "1"),
        ]);
        let args = json!({"steps": [
            {"kind": "click", "name": "7"},
            {"kind": "click", "name": "Plus"},
            {"kind": "click", "name": "1", "expect": {"kind": "screen_change"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();

        // Quick clicks ON: first two unchecked element clicks skip their post-click read/settle,
        // the checked last step still observes.
        let mut driver = FakeDriver::new(start.clone());
        driver.quick = true;
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e9", "text", "changed"));
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert_eq!(report.ran, 3);
        let observes: Vec<bool> = driver.executed.iter().map(|(_, _, o)| *o).collect();
        assert_eq!(observes, vec![false, false, true]);

        // Quick clicks OFF: every step observes its result.
        let mut driver = FakeDriver::new(start.clone());
        driver.quick = false;
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes.push(node("e9", "text", "changed"));
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none());
        let observes: Vec<bool> = driver.executed.iter().map(|(_, _, o)| *o).collect();
        assert_eq!(observes, vec![true, true, true]);

        // Quick ON but a dialog opens after the first click: the pre-read before step 2 stops it.
        let mut driver = FakeDriver::new(start.clone());
        driver.quick = true;
        driver.on_execute = Some(Box::new(|n, _tool, _args, current, _queue| {
            if n == 1 {
                let mut dialog = node("e50", "button", "Are you sure?");
                dialog.layer = Some(UiLayer::Dialog);
                current.nodes.push(dialog);
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        assert!(report.stopped.as_deref().unwrap().contains("dialog or sheet"), "{:?}", report.stopped);

        // Quick ON and a target is renamed before the next click: stale target stops it.
        let mut driver = FakeDriver::new(start.clone());
        driver.quick = true;
        driver.between_steps = Some(Box::new(|executed, snap| {
            if executed >= 1 {
                snap.nodes[1].name = "Compose".into();
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::StaleTarget);
        assert_eq!(driver.executed.len(), 1);
    }

    #[tokio::test]
    async fn run_plan_tolerates_typed_input_checks_except_last_step() {
        let start = snap(vec![node("e1", "btn", "OK"), field("e2", "Name", Some(""), true)]);
        // Step 1 types "hello world", expects "text Hello World" (app shows it in the field).
        // Step 2 clicks OK with a check that fails strictly.
        let args = json!({"steps": [
            {"kind": "type", "text": "hello world", "expect": {"kind": "tree_text", "text": "text Hello World"}},
            {"kind": "click", "name": "OK", "expect": {"kind": "tree_text", "text": "Saved"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|n, _tool, args, current, _queue| {
            if n == 1 {
                current.nodes[1].value = Some("hello world".into());
                current.nodes[1].has_focus = true;
                current.nodes.push(node("e3", "text", "mismatch"));
            } else if args.get("name").and_then(Value::as_str) == Some("OK") {
                current.nodes.push(node("e4", "text", "Saved"));
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert_eq!(report.ran, 2);
        assert!(report.steps[0].detail.contains("holds the typed text"), "{}", report.steps[0].detail);

        // Field holds other text -> stops after step 1.
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes[1].value = Some("goodbye".into());
            current.nodes[1].has_focus = true;
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.steps[0].status, StepStatus::FailedCheck);
        assert_eq!(report.steps[1].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        assert!(report.steps[0].detail.contains("instead of the typed text"), "{}", report.steps[0].detail);

        // Last step's check is always strict: typing is the only step and the field holds the text,
        // but the strict check fails -> FailedCheck.
        let last_type = json!({"steps": [
            {"kind": "type", "text": "hello world", "expect": {"kind": "tree_text", "text": "text Hello World"}}
        ]});
        let bound = prepare_plan(&last_type, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes[1].value = Some("hello world".into());
            current.nodes[1].has_focus = true;
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.steps[0].status, StepStatus::FailedCheck);
    }

    #[tokio::test]
    async fn run_plan_wait_step_sleeps_then_checks() {
        let start = snap(vec![node("e1", "btn", "Go"), node("e2", "text", "Loading")]);
        let args = json!({"steps": [
            {"kind": "click", "name": "Go"},
            {"kind": "wait", "ms": 300, "expect": {"kind": "tree_text", "text": "Done"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|n, tool, _args, current, _queue| {
            if tool == "wait" || n >= 100 {
                current.nodes[1].name = "Done".into();
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert_eq!(driver.sleep_ms, 300);
        assert_eq!(report.steps[1].status, StepStatus::Ran);
        assert!(report.steps[1].detail.contains("check passed"), "{}", report.steps[1].detail);
        // Wait steps do not call the executor.
        assert_eq!(driver.executed.len(), 1);
    }

    #[tokio::test]
    async fn run_plan_stops_on_user_interruption() {
        let (start, args) = keypad_plan();
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, _args, current, _queue| {
            current.nodes[4].value = Some("text 7".into());
        }));
        driver.interrupted_after = Some(1);
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.ran, 1);
        assert_eq!(report.steps[1].status, StepStatus::NotRun);
        assert_eq!(report.steps[2].status, StepStatus::NotRun);
        assert_eq!(driver.executed.len(), 1);
        assert_eq!(report.stopped.as_deref(), Some("interrupted by user"));
    }

    #[tokio::test]
    async fn run_plan_region_change_captures_frames_before_and_after() {
        use rashy_cursor::cv_watch::{CV_H, CV_W};
        let start = snap(vec![node("e1", "btn", "Go")]);
        let args = json!({"steps": [
            {"kind": "click", "name": "Go", "expect": {"kind": "region_change", "x": 10, "y": 10, "w": 200, "h": 200}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut changed = vec![10u8; CV_W * CV_H];
        for y in 2..20 {
            for x in 2..20 {
                changed[y * CV_W + x] = 220;
            }
        }
        let mut driver = FakeDriver::new(start.clone());
        driver.frames.push_back(Some(frame(42, vec![10u8; CV_W * CV_H])));
        driver.frames.push_back(Some(frame(42, changed)));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert!(report.steps[0].detail.contains("check passed"), "{}", report.steps[0].detail);

        // Unchanged pixels fail the check and stop the plan.
        let mut driver = FakeDriver::new(start.clone());
        driver.frames.push_back(Some(frame(42, vec![10u8; CV_W * CV_H])));
        driver.frames.push_back(Some(frame(42, vec![10u8; CV_W * CV_H])));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert_eq!(report.steps[0].status, StepStatus::FailedCheck);
        assert!(report.steps[0].detail.contains("did not change"), "{}", report.steps[0].detail);
    }

    #[tokio::test]
    async fn run_plan_type_step_sends_text_and_optional_flags() {
        let start = snap(vec![field("e1", "Search", Some("old"), true)]);
        let args = json!({"steps": [
            {"kind": "type", "id": "e1", "text": "new query", "clear": true, "press_enter": true, "expect": {"kind": "tree_text", "text": "new query"}}
        ]});
        let bound = prepare_plan(&args, &start).unwrap();
        let mut driver = FakeDriver::new(start.clone());
        driver.on_execute = Some(Box::new(|_, _tool, args, current, _queue| {
            if let Some(text) = args.get("text").and_then(Value::as_str) {
                current.nodes[0].value = Some(text.into());
            }
        }));
        let report = run_plan_bound(&bound, &mut driver).await;
        assert!(report.stopped.is_none(), "{:?}", report.stopped);
        assert_eq!(driver.executed.len(), 1);
        assert_eq!(driver.executed[0].0, "type_text");
        assert_eq!(driver.executed[0].1["text"], "new query");
        assert_eq!(driver.executed[0].1["clear"], true);
        assert_eq!(driver.executed[0].1["press_enter"], true);
        assert_eq!(driver.executed[0].1["id"], "e1");
    }
}
