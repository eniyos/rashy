use crate::decision::PlannedStep;
use serde_json::{Map, Value};

pub const MAX_STREAM_RECORD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct StreamedAction {
    pub seq: u64,
    pub step: PlannedStep,
    /// True if executing this action changes active window/URL/tab and invalidates prior UIA element IDs.
    pub invalidates_elements: bool,
    /// True if this action sends, posts, deletes, or purchases (must pass authorization gate & never auto-retry).
    pub is_consequential: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamParseEvent {
    Thought(String),
    Action(StreamedAction),
    Done { seq: u64, summary: String },
    Rejected { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamMode {
    Undecided,
    JsonLines,
    EnvelopeSteps,
    Fenced,
}

/// Strict incremental streaming action parser supporting BOTH:
/// 1. Strict NDJSON lines (`{"seq":1,"op":"open_url","url":"..."}` / `{"seq":1,"tool":"...","args":{...}}`)
/// 2. Incremental objects streamed inside `{"thought":"...","steps":[{...},{...}]}`
///
/// Enforces bounded buffer size, tool allowlist, required-arg validation, monotonic sequence
/// numbers, and rejects conflicting sequences or trailing prose after a terminal action.
pub struct StreamingActionParser {
    buffer: String,
    mode: StreamMode,
    scan_pos: usize,
    in_steps_array: bool,
    last_seq: u64,
    next_implicit_seq: u64,
    terminal_seen: bool,
    thought_emitted: bool,
    failed: bool,
}

impl Default for StreamingActionParser {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingActionParser {
    pub fn new() -> Self {
        Self {
            buffer: String::new(),
            mode: StreamMode::Undecided,
            scan_pos: 0,
            in_steps_array: false,
            last_seq: 0,
            next_implicit_seq: 1,
            terminal_seen: false,
            thought_emitted: false,
            failed: false,
        }
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Feeds the next streamed text chunk and immediately returns any complete, validated events.
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<StreamParseEvent> {
        if self.failed || chunk.is_empty() {
            return Vec::new();
        }
        if self.terminal_seen {
            if !chunk.trim().is_empty() && !matches!(chunk.trim(), "}" | "]}" | "```") {
                self.failed = true;
                return vec![StreamParseEvent::Rejected {
                    reason: "unexpected trailing prose after terminal action".into(),
                }];
            }
            return Vec::new();
        }
        if self.buffer.len() + chunk.len() > MAX_STREAM_RECORD_BYTES * 4 {
            self.failed = true;
            return vec![StreamParseEvent::Rejected {
                reason: "stream buffer exceeded safety size limit".into(),
            }];
        }
        self.buffer.push_str(chunk);
        self.drain_available(false)
    }

    /// Flushes any final buffered line/object when the provider stream finishes cleanly.
    pub fn finish(&mut self) -> Vec<StreamParseEvent> {
        if self.failed {
            return Vec::new();
        }
        self.drain_available(true)
    }

    fn drain_available(&mut self, eof: bool) -> Vec<StreamParseEvent> {
        let mut out = Vec::new();
        self.detect_mode();

        if self.mode == StreamMode::Fenced {
            // Strip leading ```json\n fence once complete, then re-detect
            if let Some(nl) = self.buffer[self.scan_pos..].find('\n') {
                self.scan_pos += nl + 1;
                self.mode = StreamMode::Undecided;
                self.detect_mode();
            } else {
                return out;
            }
        }

        match self.mode {
            StreamMode::JsonLines => self.drain_json_lines(eof, &mut out),
            StreamMode::EnvelopeSteps => self.drain_envelope_steps(&mut out),
            StreamMode::Undecided | StreamMode::Fenced => {}
        }
        out
    }

    fn detect_mode(&mut self) {
        if !matches!(self.mode, StreamMode::Undecided) {
            return;
        }
        let rest = &self.buffer[self.scan_pos..];
        let trimmed = rest.trim_start();
        let skipped = rest.len() - trimmed.len();
        self.scan_pos += skipped;
        if trimmed.is_empty() {
            return;
        }
        if trimmed.starts_with("```") {
            self.mode = StreamMode::Fenced;
            return;
        }
        if !trimmed.starts_with('{') {
            // Non-JSON leading prose — reject streaming mode so caller falls back safely to buffered parser
            self.failed = true;
            return;
        }
        // Inspect enough of the first object to distinguish envelope `{"thought":...,"steps":[`
        // from NDJSON `{"seq":1,"op":...}` / `{"tool":...}`. A tool call such as `run_plan`
        // carries its own `steps` inside `args`; that stays a single JsonLines action.
        let steps_at = trimmed.find("\"steps\"").or_else(|| trimmed.find("\"actions\""));
        let tool_at = trimmed
            .find("\"tool\"")
            .or_else(|| trimmed.find("\"tool_calls\""))
            .or_else(|| trimmed.find("\"op\""));
        let args_at = trimmed.find("\"args\"");
        let nested_steps = match (steps_at, args_at) {
            (Some(s), Some(a)) => a < s && tool_at.is_some_and(|t| t < a),
            _ => false,
        };
        let top_level_steps = steps_at.is_some() && !nested_steps;
        if top_level_steps {
            self.mode = StreamMode::EnvelopeSteps;
            return;
        }
        if trimmed.contains("\"op\"")
            || trimmed.contains("\"seq\"")
            || trimmed.contains("\"tool\"")
            || trimmed.contains("\"done\"")
            || trimmed.contains("\"tool_calls\"")
            || trimmed.contains("\"tool_use\"")
        {
            // If `"thought"` appears before `"steps"` we may not have seen `"steps"` yet unless
            // a newline or closing `}` already arrived!
            if trimmed.contains("\"thought\"")
                && !trimmed.contains('\n')
                && find_complete_json_object(trimmed).is_none()
            {
                return;
            }
            self.mode = StreamMode::JsonLines;
        }
    }

    fn drain_json_lines(&mut self, eof: bool, out: &mut Vec<StreamParseEvent>) {
        loop {
            let rest = &self.buffer[self.scan_pos..];
            let trimmed_start = rest.trim_start_matches([' ', '\t', '\r', '\n']);
            self.scan_pos += rest.len() - trimmed_start.len();
            let rest = &self.buffer[self.scan_pos..];
            if rest.is_empty() {
                break;
            }
            if rest.starts_with("```") {
                self.scan_pos = self.buffer.len();
                break;
            }
            let Some(nl_pos) = rest.find('\n') else {
                if !eof {
                    // Check if a complete single-line JSON object is already closed without newline
                    if let Some(end) = find_complete_json_object(rest) {
                        let slice = rest[..=end].trim().to_string();
                        let trailing = rest[end + 1..].trim();
                        if !trailing.is_empty() && !trailing.starts_with('{') && !trailing.starts_with("```") {
                            self.failed = true;
                            out.push(StreamParseEvent::Rejected {
                                reason: "unexpected trailing prose after JSON action".into(),
                            });
                            break;
                        }
                        if slice.len() > MAX_STREAM_RECORD_BYTES {
                            self.failed = true;
                            out.push(StreamParseEvent::Rejected {
                                reason: "JSON action exceeded max record size".into(),
                            });
                            break;
                        }
                        self.scan_pos += end + 1;
                        self.parse_record(&slice, out);
                        if self.failed || self.terminal_seen {
                            break;
                        }
                        continue;
                    }
                    break;
                }
                let line = rest.trim().to_string();
                if line.is_empty() || line == "```" {
                    self.scan_pos = self.buffer.len();
                    break;
                }
                self.scan_pos = self.buffer.len();
                self.parse_record(&line, out);
                break;
            };

            let line = rest[..nl_pos].trim().to_string();
            self.scan_pos += nl_pos + 1;
            if line.is_empty() || line == "```" {
                continue;
            }
            if line.len() > MAX_STREAM_RECORD_BYTES {
                self.failed = true;
                out.push(StreamParseEvent::Rejected {
                    reason: "JSONL line exceeded max record size".into(),
                });
                break;
            }
            self.parse_record(&line, out);
            if self.failed || self.terminal_seen {
                break;
            }
        }
    }

    fn drain_envelope_steps(&mut self, out: &mut Vec<StreamParseEvent>) {
        // Emit public thought once complete before steps begin
        if !self.thought_emitted {
            if let Some(th) = extract_thought_field(&self.buffer) {
                self.thought_emitted = true;
                out.push(StreamParseEvent::Thought(th));
            }
        }

        if !self.in_steps_array {
            let haystack = &self.buffer[self.scan_pos..];
            let key_pos = haystack
                .find("\"steps\"")
                .or_else(|| haystack.find("\"actions\""));
            let Some(kp) = key_pos else {
                return;
            };
            let after_key = &haystack[kp..];
            let Some(bracket) = after_key.find('[') else {
                return;
            };
            self.scan_pos += kp + bracket + 1;
            self.in_steps_array = true;
        }

        loop {
            let rest = &self.buffer[self.scan_pos..];
            let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n', ',']);
            self.scan_pos += rest.len() - trimmed.len();
            let rest = &self.buffer[self.scan_pos..];
            if rest.is_empty() {
                break;
            }
            if rest.starts_with(']') {
                self.scan_pos += 1;
                break;
            }
            if !rest.starts_with('{') {
                self.failed = true;
                out.push(StreamParseEvent::Rejected {
                    reason: "malformed step item in steps array".into(),
                });
                break;
            }
            let Some(end) = find_complete_json_object(rest) else {
                // Incomplete step still streaming; buffer until its closing '}' arrives!
                break;
            };
            let slice = rest[..=end].to_string();
            if slice.len() > MAX_STREAM_RECORD_BYTES {
                self.failed = true;
                out.push(StreamParseEvent::Rejected {
                    reason: "streamed step exceeded max record size".into(),
                });
                break;
            }
            self.scan_pos += end + 1;
            self.parse_record(&slice, out);
            if self.failed || self.terminal_seen {
                break;
            }
        }
    }

    fn parse_record(&mut self, raw: &str, out: &mut Vec<StreamParseEvent>) {
        let Ok(val) = serde_json::from_str::<Value>(raw) else {
            self.failed = true;
            out.push(StreamParseEvent::Rejected {
                reason: format!(
                    "invalid JSON record: {}",
                    raw.chars().take(120).collect::<String>()
                ),
            });
            return;
        };
        let Some(obj) = val.as_object() else {
            self.failed = true;
            out.push(StreamParseEvent::Rejected {
                reason: "streamed action must be a JSON object".into(),
            });
            return;
        };

        // Optional thought/plan-only JSONL header record (e.g. `{"thought":"..."}`)
        let has_action_key = obj.contains_key("op")
            || obj.contains_key("tool")
            || obj.contains_key("done");
        if !has_action_key {
            let native = crate::decision::native_tool_calls(&val);
            if !native.is_empty() {
                for (tool, args) in native {
                    let record = serde_json::json!({ "tool": tool, "args": args }).to_string();
                    self.parse_record(&record, out);
                    if self.failed || self.terminal_seen {
                        break;
                    }
                }
                return;
            }
        }
        if let Some(th) = obj
            .get("thought")
            .or_else(|| obj.get("plan"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.push(StreamParseEvent::Thought(th.to_string()));
            if !has_action_key {
                return;
            }
        }

        // Validate optional explicit `seq` strictly increases
        let seq = if let Some(seq_val) = obj.get("seq") {
            let Some(s) = seq_val.as_u64() else {
                self.failed = true;
                out.push(StreamParseEvent::Rejected {
                    reason: "seq must be a positive integer".into(),
                });
                return;
            };
            if s == 0 || s <= self.last_seq {
                self.failed = true;
                out.push(StreamParseEvent::Rejected {
                    reason: format!(
                        "conflicting or non-monotonic sequence number {} (last {})",
                        s, self.last_seq
                    ),
                });
                return;
            }
            self.next_implicit_seq = s + 1;
            s
        } else {
            let s = self.next_implicit_seq;
            self.next_implicit_seq += 1;
            s
        };

        // Direct done object: {"done":"..."} (when a tool/op is also present the action is
        // emitted first and the done follows below, so nothing is dropped).
        let has_tool_key = obj.contains_key("tool") || obj.contains_key("op");
        if !has_tool_key {
            if let Some(summary) = obj.get("done").and_then(|v| v.as_str()) {
                self.last_seq = seq;
                self.terminal_seen = true;
                out.push(StreamParseEvent::Done {
                    seq,
                    summary: summary.trim().to_string(),
                });
                return;
            }
        }

        // Extract tool/op + args
        let (tool_raw, args) = if let Some(tool) = obj.get("tool").and_then(|v| v.as_str()) {
            let args = obj
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            (tool.trim().to_string(), args)
        } else if let Some(op) = obj.get("op").and_then(|v| v.as_str()) {
            let mut map = obj.clone();
            map.remove("op");
            map.remove("seq");
            map.remove("thought");
            let args = if let Some(nested) = map.remove("args") {
                nested
            } else {
                Value::Object(map)
            };
            (op.trim().to_string(), args)
        } else {
            self.failed = true;
            out.push(StreamParseEvent::Rejected {
                reason: "record missing 'op' or 'tool' field".into(),
            });
            return;
        };

        let (tool, args) = normalize_op(&tool_raw, args);
        if tool == "done" || tool == "finish" {
            let summary = args
                .get("summary")
                .or_else(|| args.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("Done")
                .trim()
                .to_string();
            self.last_seq = seq;
            self.terminal_seen = true;
            out.push(StreamParseEvent::Done { seq, summary });
            return;
        }

        if let Err(reason) = validate_tool_schema(&tool, &args) {
            self.failed = true;
            out.push(StreamParseEvent::Rejected { reason });
            return;
        }

        self.last_seq = seq;
        let invalidates_elements = is_navigation_tool(&tool);
        let is_consequential = is_consequential_step(&tool, &args);
        out.push(StreamParseEvent::Action(StreamedAction {
            seq,
            step: PlannedStep { tool, args },
            invalidates_elements,
            is_consequential,
        }));
        if let Some(summary) = obj.get("done").and_then(|v| v.as_str()) {
            self.last_seq = seq + 1;
            self.next_implicit_seq = self.next_implicit_seq.max(seq + 2);
            self.terminal_seen = true;
            out.push(StreamParseEvent::Done {
                seq: seq + 1,
                summary: summary.trim().to_string(),
            });
        }
    }
}

fn normalize_op(tool: &str, mut args: Value) -> (String, Value) {
    if tool == "wait_for" {
        if let Some(obj) = args.as_object_mut() {
            if let Some(ms) = obj.remove("timeout_ms") {
                obj.entry("ms".to_string()).or_insert(ms);
            }
            if !obj.contains_key("wait_for") {
                if let Some(name) = obj.get("name").cloned() {
                    obj.insert("wait_for".into(), name);
                }
            }
        }
        return ("wait".into(), args);
    }
    (tool.to_string(), args)
}

pub fn is_allowed_tool(tool: &str) -> bool {
    matches!(
        tool,
        "open_url"
            | "switch_tab"
            | "open_app"
            | "list_apps"
            | "open_path"
            | "list_files"
            | "read_file"
            | "list_windows"
            | "window_control"
            | "focus_window"
            | "click"
            | "type_text"
            | "toggle"
            | "select"
            | "expand"
            | "hotkey"
            | "escape"
            | "scroll"
            | "drag"
            | "drag_drop"
            | "hold_key"
            | "relative_move"
            | "clipboard_copy_files"
            | "clipboard_read"
            | "clipboard_write"
            | "draw_strokes"
            | "snippet"
            | "screenshot"
            | "annotate_screen"
            | "highlight"
            | "clear_annotations"
            | "app_control"
            | "wait"
            | "watch_dom"
            | "inspect"
            | "memory_save"
            | "memory_search"
            | "memory_read"
            | "run_plan"
            | "watch_and_click"
            | "locate"
    )
}

pub fn validate_tool_schema(tool: &str, args: &Value) -> Result<(), String> {
    if !is_allowed_tool(tool) {
        return Err(format!("unexpected or disallowed operation '{}'", tool));
    }
    if !args.is_object() {
        return Err(format!("tool '{}' args must be a JSON object", tool));
    }
    match tool {
        "open_url" => {
            let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
            if url.is_empty() {
                return Err("open_url requires non-empty 'url'".into());
            }
        }
        "open_app" => {
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("").trim();
            if app.is_empty() {
                return Err("open_app requires non-empty 'app'".into());
            }
        }
        "switch_tab" => {
            let target = args
                .get("target")
                .or_else(|| args.get("query"))
                .or_else(|| args.get("title"))
                .or_else(|| args.get("tab"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if target.is_empty() {
                return Err("switch_tab requires non-empty 'target'".into());
            }
        }
        "hotkey" => {
            let keys = args
                .get("keys")
                .or_else(|| args.get("combo"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if keys.is_empty() {
                return Err("hotkey requires non-empty 'keys'".into());
            }
        }
        "app_control" => {
            if args.get("action").and_then(|v| v.as_str()).and_then(rashy_core::AppCommand::from_id).is_none() {
                return Err("app_control requires action stop_listening, hide_notch, show_notch or open_window".into());
            }
        }
        "hold_key" => {
            let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("").trim();
            if key.is_empty() {
                return Err("hold_key requires non-empty 'key'".into());
            }
        }
        "type_text" => {
            if args.get("text").and_then(|v| v.as_str()).is_none() {
                return Err("type_text requires string 'text'".into());
            }
        }
        "watch_and_click" => {
            let has_name = args.get("name").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            let has_id = args.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty());
            if !has_name && !has_id {
                return Err("watch_and_click requires non-empty 'name' (visible label of the control, e.g. 'Next' or '+') or 'id'".into());
            }
            if let Some(v) = args.get("max_seconds") {
                if !v.is_null() && !v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0) {
                    return Err("watch_and_click 'max_seconds' must be a positive number".into());
                }
            }
            if let Some(v) = args.get("max_clicks") {
                let whole = v.as_u64().is_some_and(|n| n >= 1)
                    || v.as_f64().is_some_and(|x| x.is_finite() && x >= 1.0 && x.fract() == 0.0);
                if !v.is_null() && !whole {
                    return Err("watch_and_click 'max_clicks' must be a whole number from 1".into());
                }
            }
            if let Some(down) = args.get("down") {
                let ok = down.is_null()
                    || down.as_str().is_some_and(|s| !s.trim().is_empty())
                    || down
                        .get("tree_text")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty());
                if !ok {
                    return Err("watch_and_click 'down' must be {\"tree_text\":\"...\"}".into());
                }
            }
        }
        "locate" => {
            let description = args.get("description").and_then(|v| v.as_str()).unwrap_or("").trim();
            if description.is_empty() {
                return Err("locate requires non-empty 'description'".into());
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn is_navigation_tool(tool: &str) -> bool {
    matches!(
        tool,
        "open_url" | "switch_tab" | "open_app" | "open_path" | "window_control" | "focus_window"
    )
}

/// Classifies whether a streamed action is eligible for immediate early execution BEFORE the
/// full provider envelope finishes (D4.5 §2).
/// Allows read-only discovery, reversible navigation, and reversible `scroll`; strictly holds
/// unknown clicks, toggles, typing, closing windows, account mutations, and consequential steps.
pub fn is_reversible_early_stream_tool(tool: &str, args: &Value) -> bool {
    if is_consequential_step(tool, args) {
        return false;
    }
    match tool {
        "list_apps" | "list_files" | "read_file" | "list_windows" | "memory_search"
        | "memory_read" => true,
        "open_url" | "open_app" | "switch_tab" | "open_path" | "focus_window" => true,
        "window_control" => {
            let act = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("focus")
                .trim()
                .to_ascii_lowercase();
            matches!(
                act.as_str(),
                "focus"
                    | "restore"
                    | "maximize"
                    | "center"
                    | "centre"
                    | "left"
                    | "right"
                    | "top"
                    | "bottom"
                    | "left-half"
                    | "right-half"
                    | "top-half"
                    | "bottom-half"
                    | "top-left"
                    | "top-right"
                    | "bottom-left"
                    | "bottom-right"
                    | "next-display"
                    | "previous-display"
                    | "prev-display"
            )
        }
        "scroll" => {
            let dir = args
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("down")
                .trim()
                .to_ascii_lowercase();
            matches!(dir.as_str(), "up" | "down" | "left" | "right")
        }
        _ => false,
    }
}

/// Whole labels of controls that send, publish, buy or delete.
const CONSEQUENTIAL_LABELS: &[&str] = &[
    "send", "post", "publish", "comment", "submit order", "buy now", "place order", "place your order",
    "pay", "delete", "delete permanently", "remove",
    // Polish
    "wyślij", "opublikuj", "skomentuj", "kup", "kupuję i płacę", "zamawiam", "złóż zamówienie", "zapłać",
    "usuń", "skasuj",
];

/// The same for labels that go on: "Send message", "Kup teraz".
const CONSEQUENTIAL_PREFIXES: &[&str] = &[
    "send ", "delete ", "buy ", "pay ",
    // Polish
    "wyślij ", "opublikuj ", "kup ", "zamawiam ", "zapłać ", "usuń ", "skasuj ",
];

/// Whether a control with this label sends, publishes, buys or deletes something.
pub fn is_consequential_label(label: &str) -> bool {
    let low = label.to_lowercase();
    // "Delete…" and "🗑 Delete"
    let low = low.trim_matches(|c: char| !c.is_alphanumeric());
    // These reorder shapes in drawing apps.
    if low.starts_with("send to back") || low.starts_with("send backward") {
        return false;
    }
    CONSEQUENTIAL_LABELS.contains(&low) || CONSEQUENTIAL_PREFIXES.iter().any(|p| low.starts_with(p))
}

/// Whether Enter in a text box with this label sends a message or comment.
pub fn is_message_field(label: &str) -> bool {
    let low = label.to_lowercase();
    ["message", "comment", "reply", "wiadomoś", "komentarz", "odpowied"].iter().any(|w| low.contains(w))
        && !["search", "szukaj"].iter().any(|w| low.contains(w))
}

/// Identifies actions that transmit, publish, purchase, or permanently delete so the ExecutionGate
/// requires explicit authorization and NEVER auto-retries them!
pub fn is_consequential_step(tool: &str, args: &Value) -> bool {
    match tool {
        "click" => args.get("name").and_then(|v| v.as_str()).is_some_and(is_consequential_label),
        "type_text" => {
            // Pressing Enter inside a message/comment composer transmits immediately
            let enter = args
                .get("press_enter")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            enter && args.get("name").and_then(|v| v.as_str()).is_some_and(is_message_field)
        }
        "hotkey" => {
            let keys = args
                .get("keys")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            matches!(
                keys.as_str(),
                "ctrl+enter" | "shift+delete" | "cmd+enter" | "cmd+return" | "command+enter" | "cmd+option+delete"
            )
        }
        _ => false,
    }
}

fn find_complete_json_object(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_str {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_thought_field(raw: &str) -> Option<String> {
    let idx = raw.find("\"thought\"")?;
    let after = raw[idx + "\"thought\"".len()..].trim_start();
    let val = after.strip_prefix(':')?.trim_start();
    let parsed = serde_json::Deserializer::from_str(val)
        .into_iter::<String>()
        .next()?
        .ok()?;
    let trimmed = parsed.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(240).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_control_accepts_only_known_actions() {
        let check = |action: &str| validate_tool_schema("app_control", &serde_json::json!({"action": action}));
        assert!(check("stop_listening").is_ok() && check("show_notch").is_ok());
        assert!(check("start_listening").is_err());
        assert!(validate_tool_schema("app_control", &serde_json::json!({})).is_err());
    }

    #[test]
    fn streams_strict_jsonl_records_across_split_chunks_and_normalizes_wait_for() {
        let mut parser = StreamingActionParser::new();
        assert!(parser
            .push_chunk("{\"seq\":1,\"op\":\"open_url\",\"url\":\"https://www.you")
            .is_empty());
        let ev1 = parser.push_chunk("tube.com/\"}\n{\"seq\":2,\"op\":\"wait_for\",\"role\":");
        assert_eq!(ev1.len(), 1);
        match &ev1[0] {
            StreamParseEvent::Action(act) => {
                assert_eq!(act.seq, 1);
                assert_eq!(act.step.tool, "open_url");
                assert!(act.invalidates_elements);
                assert!(!act.is_consequential);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let ev2 = parser.push_chunk("\"combo\",\"name\":\"Search\",\"timeout_ms\":3000}\n");
        assert_eq!(ev2.len(), 1);
        match &ev2[0] {
            StreamParseEvent::Action(act) => {
                assert_eq!(act.seq, 2);
                assert_eq!(act.step.tool, "wait");
                assert_eq!(act.step.args["wait_for"], "Search");
                assert_eq!(act.step.args["ms"], 3000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(parser.finish().is_empty());
        assert!(!parser.has_failed());
    }

    #[test]
    fn streams_individual_steps_from_envelope_array_before_response_completes() {
        let mut parser = StreamingActionParser::new();
        let e1 = parser.push_chunk(r#"{"thought":"Open YouTube","steps":[{"tool":"open_url","args":{"url":"https://www.youtube.com/"}}"#);
        assert!(e1.iter().any(|e| matches!(e, StreamParseEvent::Thought(t) if t == "Open YouTube")));
        assert!(e1.iter().any(|e| matches!(e, StreamParseEvent::Action(a) if a.seq == 1 && a.step.tool == "open_url")));

        // Second step arrives incrementally before the array even closes!
        let e2 = parser.push_chunk(r#",{"tool":"click","args":{"name":"Send"}}"#);
        assert_eq!(e2.len(), 1);
        match &e2[0] {
            StreamParseEvent::Action(a) => {
                assert_eq!(a.seq, 2);
                assert!(a.is_consequential, "clicking Send must be flagged consequential");
            }
            other => panic!("unexpected: {other:?}"),
        }

        let e3 = parser.push_chunk(r#",{"tool":"done","args":{"summary":"All set"}}]}"#);
        assert!(matches!(e3.as_slice(), [StreamParseEvent::Done { seq: 3, summary }] if summary == "All set"));
    }

    #[test]
    fn rejects_conflicting_seq_unknown_ops_and_trailing_prose() {
        // Conflicting / duplicate seq
        let mut p1 = StreamingActionParser::new();
        assert_eq!(
            p1.push_chunk("{\"seq\":1,\"op\":\"open_url\",\"url\":\"https://youtube.com\"}\n")
                .len(),
            1
        );
        let dup = p1.push_chunk("{\"seq\":1,\"op\":\"open_app\",\"app\":\"calc\"}\n");
        assert!(matches!(dup.as_slice(), [StreamParseEvent::Rejected { .. }]));
        assert!(p1.has_failed());

        // Disallowed shell op
        let mut p2 = StreamingActionParser::new();
        let bad = p2.push_chunk("{\"seq\":1,\"op\":\"run_shell\",\"cmd\":\"rm -rf /\"}\n");
        assert!(matches!(bad.as_slice(), [StreamParseEvent::Rejected { .. }]));

        // Trailing prose after done
        let mut p3 = StreamingActionParser::new();
        let done = p3.push_chunk("{\"seq\":1,\"done\":\"Finished\"}\n");
        assert!(matches!(done.as_slice(), [StreamParseEvent::Done { .. }]));
        let prose = p3.push_chunk("Hope that helps!");
        assert!(matches!(prose.as_slice(), [StreamParseEvent::Rejected { .. }]));
    }

    #[test]
    fn labels_are_matched_in_any_case_and_with_decoration() {
        for label in ["Send", "Delete…", "🗑 Delete", "Pay $12.99", "WYŚLIJ", "Usuń konto", "Kup teraz"] {
            assert!(is_consequential_label(label), "{label}");
        }
        for label in ["", "Cancel", "Sender", "Send to back", "Kupony", "Payment methods"] {
            assert!(!is_consequential_label(label), "{label}");
        }
    }

    #[test]
    fn streams_multiple_native_tool_calls_from_one_record_in_order() {
        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            r#"{"tool_calls":[{"index":0,"function":{"name":"window_control","arguments":"{\"action\":\"top-right\",\"title\":\"browser\"}"}},{"index":1,"function":{"name":"hotkey","arguments":"{\"keys\":\"cmd+l\"}"}}]}"#,
        );
        let actions: Vec<_> = events
            .into_iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a),
                _ => None,
            })
            .collect();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].step.tool, "window_control");
        assert_eq!(actions[0].step.args["action"], "top-right");
        assert_eq!(actions[1].step.tool, "hotkey");
        assert!(actions[0].seq < actions[1].seq);
        assert!(!p.has_failed());

        let mut p2 = StreamingActionParser::new();
        let events = p2.push_chunk(
            r#"{"content":[{"type":"tool_use","name":"click","input":{"name":"A"}},{"type":"tool_use","name":"type_text","input":{"text":"hi"}}]}"#,
        );
        let tools: Vec<_> = events
            .into_iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a.step.tool),
                _ => None,
            })
            .collect();
        assert_eq!(tools, vec!["click", "type_text"]);
    }

    #[test]
    fn action_record_with_sibling_done_emits_action_before_done() {
        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            "{\"seq\":1,\"tool\":\"open_app\",\"args\":{\"app\":\"Notes\"},\"done\":\"Opened Notes.\"}\n",
        );
        assert_eq!(events.len(), 2, "{events:?}");
        match &events[0] {
            StreamParseEvent::Action(a) => {
                assert_eq!(a.step.tool, "open_app");
                assert_eq!(a.step.args["app"], "Notes");
            }
            other => panic!("expected action first, got {other:?}"),
        }
        assert!(matches!(&events[1], StreamParseEvent::Done { summary, .. } if summary == "Opened Notes."));
        assert!(!p.has_failed());

        // Envelope steps with a trailing done keep the action streamed before it.
        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            r#"{"thought":"Open it","steps":[{"tool":"open_app","args":{"app":"Notes"}},{"tool":"done","args":{"summary":"Opened Notes."}}]}"#,
        );
        let actions: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a.step.tool.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(actions, vec!["open_app"]);
        assert!(events.iter().any(|e| matches!(e, StreamParseEvent::Done { summary, .. } if summary == "Opened Notes.")));
    }

    #[test]
    fn invalid_action_mid_native_batch_stops_later_calls() {
        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            r#"{"tool_calls":[{"function":{"name":"click","arguments":"{\"name\":\"OK\"}"}},{"function":{"name":"run_shell","arguments":"{}"}},{"function":{"name":"type_text","arguments":"{\"text\":\"must not run\"}"}}]}"#,
        );
        let actions: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a.step.tool.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(actions, vec!["click"]);
        assert!(events.iter().any(|e| matches!(e, StreamParseEvent::Rejected { .. })));
        assert!(p.has_failed());
    }

    #[test]
    fn mac_send_and_delete_shortcuts_need_authorization() {
        for keys in ["cmd+enter", "Cmd+Return", "cmd+option+delete", "ctrl+enter"] {
            assert!(is_consequential_step("hotkey", &serde_json::json!({"keys": keys})), "{keys}");
        }
        assert!(!is_consequential_step("hotkey", &serde_json::json!({"keys": "cmd+c"})));
    }

    #[test]
    fn d45_classifies_reversible_streaming_tools_and_preserves_seq_on_trailing_malformed_record() {
        assert!(is_reversible_early_stream_tool(
            "scroll",
            &serde_json::json!({"direction": "down", "amount": 6})
        ));
        assert!(is_reversible_early_stream_tool(
            "switch_tab",
            &serde_json::json!({"target": "youtube"})
        ));
        assert!(is_reversible_early_stream_tool(
            "window_control",
            &serde_json::json!({"action": "focus", "title": "Dia"})
        ));
        assert!(!is_reversible_early_stream_tool(
            "window_control",
            &serde_json::json!({"action": "close", "title": "Dia"})
        ));
        assert!(is_reversible_early_stream_tool(
            "window_control",
            &serde_json::json!({"action": "left-half", "title": "YouTube"})
        ));
        assert!(is_reversible_early_stream_tool(
            "window_control",
            &serde_json::json!({"action": "next-display", "title": ""})
        ));
        for act in ["quit", "hide", "minimize", "fullscreen", "exit-fullscreen"] {
            assert!(!is_reversible_early_stream_tool(
                "window_control",
                &serde_json::json!({"action": act, "title": ""})
            ), "{act}");
        }
        assert!(!is_reversible_early_stream_tool(
            "type_text",
            &serde_json::json!({"text": "hello"})
        ));
        assert!(!is_reversible_early_stream_tool(
            "toggle",
            &serde_json::json!({"id": "e1"})
        ));
        assert!(!is_reversible_early_stream_tool(
            "click",
            &serde_json::json!({"name": "Send"})
        ));

        // Action-first envelope (no leading thought) dispatches seq 1 before chunk 2 fails!
        let mut p = StreamingActionParser::new();
        let e1 = p.push_chunk(r#"{"steps":[{"tool":"scroll","args":{"direction":"down"}}"#);
        assert_eq!(e1.len(), 1);
        assert!(matches!(&e1[0], StreamParseEvent::Action(a) if a.seq == 1 && a.step.tool == "scroll"));
        let e2 = p.push_chunk(r#",{"tool":"run_shell","args":{}}]}"#);
        assert!(matches!(e2.as_slice(), [StreamParseEvent::Rejected { .. }]));
        assert!(p.has_failed());
        // Already-validated seq 1 is still accounted for via last_seq() so caller discards ONLY unexecuted steps!
        assert_eq!(p.last_seq(), 1);
    }

    #[test]
    fn run_plan_is_allowed_in_streams_but_never_dispatched_early() {
        assert!(is_allowed_tool("run_plan"));
        let args = serde_json::json!({
            "steps": [
                {"kind": "click", "id": "e1", "expect": {"kind": "tree_text", "text": "7"}},
                {"kind": "click", "id": "e2", "expect": {"kind": "screen_change"}}
            ]
        });
        assert!(validate_tool_schema("run_plan", &args).is_ok());
        assert!(!is_reversible_early_stream_tool("run_plan", &args));
        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            r#"{"tool":"run_plan","args":{"steps":[{"kind":"click","id":"e1"}]}}"#,
        );
        let actions: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a),
                _ => None,
            })
            .collect();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].step.tool, "run_plan");
        assert!(!p.has_failed());
    }

    #[test]
    fn watch_and_click_and_locate_are_allowed_in_streams_but_never_dispatched_early() {
        assert!(is_allowed_tool("watch_and_click"));
        assert!(is_allowed_tool("locate"));
        let watch = serde_json::json!({
            "app": "Counter",
            "name": "Next",
            "max_seconds": 12,
            "max_clicks": 40,
            "down": {"tree_text": "0"}
        });
        assert!(validate_tool_schema("watch_and_click", &watch).is_ok());
        assert!(validate_tool_schema("watch_and_click", &serde_json::json!({"id": "e5"})).is_ok());
        assert!(validate_tool_schema("watch_and_click", &serde_json::json!({})).is_err());
        assert!(validate_tool_schema("watch_and_click", &serde_json::json!({"name": "Next", "max_seconds": -1})).is_err());
        assert!(validate_tool_schema("watch_and_click", &serde_json::json!({"name": "Next", "max_clicks": 0})).is_err());
        assert!(validate_tool_schema("watch_and_click", &serde_json::json!({"name": "Next", "down": {}})).is_err());
        assert!(!is_reversible_early_stream_tool("watch_and_click", &watch));

        let locate = serde_json::json!({"description": "the third star"});
        assert!(validate_tool_schema("locate", &locate).is_ok());
        assert!(validate_tool_schema("locate", &serde_json::json!({"description": " "})).is_err());
        assert!(!is_reversible_early_stream_tool("locate", &locate));

        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(
            r#"{"tool":"watch_and_click","args":{"name":"Next","down":{"tree_text":"0"}}}"#,
        );
        let actions: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a),
                _ => None,
            })
            .collect();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].step.tool, "watch_and_click");
        assert!(!p.has_failed());

        let mut p = StreamingActionParser::new();
        let events = p.push_chunk(r#"{"tool":"locate","args":{"description":"the third star"}}"#);
        let actions: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamParseEvent::Action(a) => Some(a),
                _ => None,
            })
            .collect();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].step.tool, "locate");
        assert!(!p.has_failed());
    }
}
