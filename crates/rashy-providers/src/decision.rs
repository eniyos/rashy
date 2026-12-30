use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedStep {
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Clone)]
pub enum AgentDecision {
    Steps {
        thought: Option<String>,
        steps: Vec<PlannedStep>,
    },
    Done {
        thought: Option<String>,
        summary: String,
        /// It only confirms something the user can already see.
        quiet: bool,
    },
}

/// Robustly extracts a JSON decision object from raw model output (handles fences, prose, and trailing braces).
pub fn extract_decision(raw: &str) -> Result<AgentDecision> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("empty model response"));
    }

    // 1. Direct JSON parse (unfenced)
    let unfenced = strip_outer_fence(trimmed);
    if let Ok(val) = serde_json::from_str::<Value>(unfenced) {
        if let Some(dec) = parse_decision_value(&val) {
            return Ok(dec);
        }
    }

    // 1b. Strict Dive 2 JSONL multi-record stream (one JSON object per line with `op`/`tool`/`done`/`thought`)
    if unfenced.contains('\n') {
        if let Some(dec) = parse_jsonl_decision(unfenced) {
            return Ok(dec);
        }
    }

    // 2. Scan fenced code blocks from the end
    let mut fence_candidates = Vec::new();
    let mut rest = trimmed;
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after[body_start..];
        if let Some(end) = body.find("```") {
            fence_candidates.push(body[..end].trim());
            rest = &body[end + 3..];
        } else {
            break;
        }
    }
    for cand in fence_candidates.into_iter().rev() {
        if let Ok(val) = serde_json::from_str::<Value>(cand) {
            if let Some(dec) = parse_decision_value(&val) {
                return Ok(dec);
            }
        }
    }

    // 3. Balanced brace scan from the end (handles prose before/after JSON).
    // Skip placeholder `{"done":"..."}` stubs when scanning mixed prose+JSON so a real
    // `{"steps":[...]}` or `{"tool":"..."}` earlier in the output isn't shadowed!
    let mut fallback_placeholder: Option<AgentDecision> = None;
    let bytes = trimmed.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut end_idx: Option<usize> = None;

    for i in (0..bytes.len()).rev() {
        let b = bytes[i];
        if b == b'"' {
            // Count preceding backslashes
            let mut bs = 0usize;
            let mut k = i;
            while k > 0 && bytes[k - 1] == b'\\' {
                bs += 1;
                k -= 1;
            }
            if bs % 2 == 0 {
                in_string = !in_string;
            }
            continue;
        }
        if in_string {
            continue;
        }
        if b == b'}' {
            if depth == 0 {
                end_idx = Some(i);
            }
            depth += 1;
        } else if b == b'{' {
            depth -= 1;
            if depth == 0 {
                if let Some(end) = end_idx {
                    let slice = &trimmed[i..=end];
                    if let Ok(val) = serde_json::from_str::<Value>(slice) {
                        if let Some(dec) = parse_decision_value(&val) {
                            if is_placeholder_decision(&dec) {
                                fallback_placeholder.get_or_insert(dec);
                            } else {
                                return Ok(dec);
                            }
                        }
                    }
                    end_idx = None;
                }
            }
        }
    }

    // 4. Forward balanced-brace scan (recovers valid JSON when a model emits stray trailing `]}` or `}`!)
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut fdepth = 0i32;
            let mut fstr = false;
            let mut fesc = false;
            for j in i..bytes.len() {
                let b = bytes[j];
                if fesc {
                    fesc = false;
                    continue;
                }
                if fstr {
                    if b == b'\\' {
                        fesc = true;
                    } else if b == b'"' {
                        fstr = false;
                    }
                    continue;
                }
                match b {
                    b'"' => fstr = true,
                    b'{' => fdepth += 1,
                    b'}' => {
                        fdepth -= 1;
                        if fdepth == 0 {
                            let slice = &trimmed[i..=j];
                            if let Ok(val) = serde_json::from_str::<Value>(slice) {
                                if let Some(dec) = parse_decision_value(&val) {
                                    if is_placeholder_decision(&dec) {
                                        fallback_placeholder.get_or_insert(dec);
                                    } else {
                                        return Ok(dec);
                                    }
                                }
                            }
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }

    if let Some(ph) = fallback_placeholder {
        return Ok(ph);
    }

    Err(anyhow!(
        "could not parse JSON decision from model output: {}",
        &trimmed.chars().take(240).collect::<String>()
    ))
}

fn is_placeholder_decision(dec: &AgentDecision) -> bool {
    match dec {
        AgentDecision::Done { summary, .. } => matches!(summary.trim(), "" | "." | ".." | "..." | "…" | "<verified summary>"),
        AgentDecision::Steps { steps, .. } => steps.is_empty(),
    }
}

fn strip_outer_fence(s: &str) -> &str {
    let t = s.trim();
    if let Some(after) = t.strip_prefix("```") {
        let after = after
            .strip_prefix("json")
            .or_else(|| after.strip_prefix("JSON"))
            .unwrap_or(after);
        let after = after.trim_start_matches(['\r', '\n', ' ']);
        if let Some(inner) = after.strip_suffix("```") {
            return inner.trim();
        }
    }
    t
}

fn is_quiet(value: &Value) -> bool {
    value.get("quiet").and_then(|v| v.as_bool()) == Some(true)
}

/// Extracts native provider tool calls from either an OpenAI assistant message
/// (`tool_calls: [{function: {name, arguments}}]`) or an Anthropic content block list
/// (`content: [{type: "tool_use", name, input}]`), preserving their model order.
pub fn native_tool_calls(val: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    if let Some(arr) = val.get("tool_calls").and_then(|v| v.as_array()) {
        for item in arr {
            let f = item.get("function").unwrap_or(item);
            let Some(tool) = f.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let args = match f.get("arguments") {
                Some(Value::String(raw)) if !raw.trim().is_empty() => {
                    match serde_json::from_str::<Value>(raw) {
                        Ok(v) if v.is_object() => v,
                        Ok(v) => serde_json::json!({ "value": v }),
                        Err(_) => continue,
                    }
                }
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Object(Default::default()),
            };
            out.push((tool.to_string(), args));
        }
    }
    if let Some(arr) = val.get("content").and_then(|v| v.as_array()) {
        for block in arr {
            if block.get("type").and_then(|v| v.as_str()) != Some("tool_use") {
                continue;
            }
            let Some(tool) = block.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let args = block.get("input").cloned().unwrap_or_else(|| Value::Object(Default::default()));
            out.push((tool.to_string(), args));
        }
    }
    out
}

/// A top-level `"done"`/`text` string may accompany an action list or native tool calls
/// (`{"steps":[action], "done":"Opened it"}`); keep it as a trailing `done` step so the
/// harness can finish the task in the same response after verifying the action.
fn append_done_field(steps: &mut Vec<PlannedStep>, obj: &serde_json::Map<String, Value>, quiet: bool) {
    if steps.iter().any(|s| matches!(s.tool.as_str(), "done" | "finish")) {
        return;
    }
    let Some(done) = obj
        .get("done")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let mut args = serde_json::json!({ "summary": done });
    if quiet {
        args["quiet"] = Value::Bool(true);
    }
    steps.push(PlannedStep {
        tool: "done".into(),
        args,
    });
}

fn collapse_steps(thought: Option<String>, steps: Vec<PlannedStep>, quiet: bool) -> Option<AgentDecision> {
    if steps.is_empty() {
        return None;
    }
    if steps.len() == 1 && steps[0].tool == "done" {
        let summary = steps[0]
            .args
            .get("summary")
            .or_else(|| steps[0].args.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("Done")
            .to_string();
        return Some(AgentDecision::Done {
            thought,
            summary,
            quiet: quiet || is_quiet(&steps[0].args),
        });
    }
    Some(AgentDecision::Steps { thought, steps })
}

fn parse_decision_value(val: &Value) -> Option<AgentDecision> {
    let obj = val.as_object()?;
    let thought = obj
        .get("thought")
        .or_else(|| obj.get("plan"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let quiet = is_quiet(val) || obj.get("args").is_some_and(is_quiet);

    // Native multi-tool-call responses (OpenAI `tool_calls`, Anthropic `content` tool_use blocks).
    let native = native_tool_calls(val);
    if !native.is_empty() {
        let mut steps: Vec<PlannedStep> = native
            .into_iter()
            .map(|(tool, args)| PlannedStep { tool, args })
            .collect();
        append_done_field(&mut steps, obj, quiet);
        if let Some(dec) = collapse_steps(thought.clone(), steps, quiet) {
            return Some(dec);
        }
    }

    // Batch multi-action steps: {"steps": [{"tool": "...", "args": {...}}, ...]}
    if let Some(arr) = obj.get("steps").or_else(|| obj.get("actions")).and_then(|v| v.as_array()) {
        let mut steps = Vec::new();
        for item in arr {
            if let Some(sobj) = item.as_object() {
                if let Some(tool) = sobj.get("tool").and_then(|v| v.as_str()) {
                    let mut args = sobj
                        .get("args")
                        .cloned()
                        .unwrap_or_else(|| Value::Object(Default::default()));
                    // The flag may sit beside the steps or the args instead of inside the args.
                    if tool.trim() == "done" && (quiet || is_quiet(item)) {
                        if let Some(args) = args.as_object_mut() {
                            args.insert("quiet".into(), Value::Bool(true));
                        }
                    }
                    steps.push(PlannedStep {
                        tool: tool.trim().to_string(),
                        args,
                    });
                }
            }
        }
        if !steps.is_empty() {
            append_done_field(&mut steps, obj, quiet);
            return collapse_steps(thought, steps, quiet);
        }
    }

    // Single tool call: {"tool": "...", "args": {...}} or Dive 2 {"seq": 1, "op": "...", "args": {...}}
    if let Some(tool) = obj
        .get("tool")
        .or_else(|| obj.get("op"))
        .and_then(|v| v.as_str())
    {
        let tool = tool.trim();
        if tool == "done" || tool == "finish" {
            let summary = obj
                .get("args")
                .and_then(|a| a.get("summary").or_else(|| a.get("text")).or_else(|| a.get("message")))
                .or_else(|| obj.get("summary"))
                .or_else(|| obj.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("Task completed.")
                .to_string();
            return Some(AgentDecision::Done { thought, summary, quiet });
        }
        let args = obj
            .get("args")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        let mut steps = vec![PlannedStep {
            tool: tool.to_string(),
            args,
        }];
        append_done_field(&mut steps, obj, quiet);
        return Some(AgentDecision::Steps { thought, steps });
    }

    // Direct completion: {"done": "..."} or {"text": "..."}
    if let Some(summary) = obj
        .get("done")
        .or_else(|| obj.get("text"))
        .or_else(|| obj.get("summary"))
        .and_then(|v| v.as_str())
    {
        return Some(AgentDecision::Done {
            thought,
            summary: summary.trim().to_string(),
            quiet,
        });
    }

    // An empty plan is valid: the model may hold back until a half-spoken request is clear.
    if obj.get("steps").and_then(|v| v.as_array()).is_some_and(|a| a.is_empty()) {
        return Some(AgentDecision::Steps { thought, steps: Vec::new() });
    }

    None
}

fn parse_jsonl_decision(raw: &str) -> Option<AgentDecision> {
    let mut thought: Option<String> = None;
    let mut steps: Vec<PlannedStep> = Vec::new();
    let mut saw_any_json_line = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            return None;
        };
        let Some(obj) = val.as_object() else {
            return None;
        };
        saw_any_json_line = true;
        if let Some(th) = obj
            .get("thought")
            .or_else(|| obj.get("plan"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            thought = Some(th.to_string());
        }
        if let Some(op) = obj
            .get("op")
            .or_else(|| obj.get("tool"))
            .and_then(|v| v.as_str())
        {
            let tool = op.trim().to_string();
            let args = obj
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(Default::default()));
            steps.push(PlannedStep { tool, args });
            append_done_field(&mut steps, obj, is_quiet(&val));
        } else if let Some(done) = obj.get("done").and_then(|v| v.as_str()) {
            steps.push(PlannedStep {
                tool: "done".into(),
                args: serde_json::json!({ "summary": done.trim(), "quiet": is_quiet(&val) }),
            });
        }
    }

    if !saw_any_json_line || steps.is_empty() {
        return None;
    }
    if steps.len() == 1 && steps[0].tool == "done" {
        let summary = steps[0]
            .args
            .get("summary")
            .or_else(|| steps[0].args.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("Done")
            .to_string();
        return Some(AgentDecision::Done { thought, summary, quiet: is_quiet(&steps[0].args) });
    }
    Some(AgentDecision::Steps { thought, steps })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_can_be_marked_as_already_visible() {
        for (raw, expected) in [
            (r#"{"quiet":true,"done":"Opened GitHub"}"#, true),
            (r#"{"tool":"done","args":{"quiet":true,"summary":"Opened GitHub"}}"#, true),
            (r#"{"steps":[{"tool":"done","args":{"quiet":true,"summary":"Opened GitHub"}}]}"#, true),
            (r#"{"done":"It is 42"}"#, false),
            (r#"{"quiet":false,"done":"It is 42"}"#, false),
        ] {
            assert!(matches!(extract_decision(raw).unwrap(), AgentDecision::Done { quiet, .. } if quiet == expected), "{raw}");
        }
        let batch = r#"{"quiet":true,"steps":[{"tool":"click","args":{"id":"e1"}},{"tool":"done","args":{"summary":"Paused"}}]}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(batch).unwrap() else { panic!() };
        assert_eq!(steps[1].args["quiet"], true);
        assert!(steps[0].args.get("quiet").is_none());
    }

    #[test]
    fn parses_single_batch_and_fenced_decisions() {
        let d1 = extract_decision(r#"{"tool":"open_url","args":{"url":"https://youtube.com"}}"#).unwrap();
        match d1 {
            AgentDecision::Steps { steps, .. } => {
                assert_eq!(steps.len(), 1);
                assert_eq!(steps[0].tool, "open_url");
            }
            _ => panic!("expected steps"),
        }

        let d2 = extract_decision(
            "Sure! Here is the next action:\n```json\n{\"thought\":\"open calc\",\"steps\":[{\"tool\":\"open_app\",\"args\":{\"app\":\"calc\"}}]}\n```",
        )
        .unwrap();
        match d2 {
            AgentDecision::Steps { thought, steps } => {
                assert_eq!(thought.as_deref(), Some("open calc"));
                assert_eq!(steps[0].tool, "open_app");
            }
            _ => panic!("expected steps"),
        }

        let d3 = extract_decision(r#"{"tool":"done","args":{"summary":"Computed 42"}}"#).unwrap();
        match d3 {
            AgentDecision::Done { summary, .. } => assert_eq!(summary, "Computed 42"),
            _ => panic!("expected done"),
        }

        // Recovers full batch even when a model appends stray trailing `]}`!
        let d4 = extract_decision(
            r#"{"steps":[{"tool":"click","args":{"name":"Pencil"}},{"tool":"click","args":{"x":1955,"y":376}}]}]}"#,
        )
        .unwrap();
        match d4 {
            AgentDecision::Steps { steps, .. } => assert_eq!(steps.len(), 2),
            _ => panic!("expected steps"),
        }

        // Parses strict Dive 2 multi-line JSONL records cleanly in sequence order
        let d5 = extract_decision(
            "{\"thought\":\"Listing apps\"}\n{\"seq\":1,\"op\":\"list_apps\",\"args\":{\"query\":\"calc\"}}\n{\"seq\":2,\"op\":\"done\",\"args\":{\"summary\":\"Listed\"}}\n",
        )
        .unwrap();
        match d5 {
            AgentDecision::Steps { thought, steps } => {
                assert_eq!(thought.as_deref(), Some("Listing apps"));
                assert_eq!(steps.len(), 2);
                assert_eq!(steps[0].tool, "list_apps");
                assert_eq!(steps[1].tool, "done");
            }
            _ => panic!("expected steps"),
        }
    }

    #[test]
    fn accepts_native_openai_and_anthropic_multi_tool_calls_in_order() {
        let openai = r#"{"tool_calls":[
            {"id":"call_1","type":"function","function":{"name":"window_control","arguments":"{\"action\":\"left-half\",\"title\":\"youtube\"}"}},
            {"id":"call_2","type":"function","function":{"name":"hotkey","arguments":"{\"keys\":\"cmd+l\"}"}},
            {"id":"call_3","type":"function","function":{"name":"type_text","arguments":"{\"text\":\"hello world\"}"}}
        ]}"#;
        match extract_decision(openai).unwrap() {
            AgentDecision::Steps { steps, .. } => {
                assert_eq!(steps.len(), 3);
                assert_eq!(steps[0].tool, "window_control");
                assert_eq!(steps[0].args["action"], "left-half");
                assert_eq!(steps[1].tool, "hotkey");
                assert_eq!(steps[2].args["text"], "hello world");
            }
            other => panic!("expected steps, got {other:?}"),
        }
        let anthropic = r#"{"content":[
            {"type":"text","text":"Moving the window."},
            {"type":"tool_use","id":"tu_1","name":"window_control","input":{"action":"bottom-left","title":"chrome"}},
            {"type":"tool_use","id":"tu_2","name":"click","input":{"name":"Maximize"}}
        ]}"#;
        match extract_decision(anthropic).unwrap() {
            AgentDecision::Steps { steps, .. } => {
                assert_eq!(steps.len(), 2);
                assert_eq!(steps[0].args["title"], "chrome");
                assert_eq!(steps[1].args["name"], "Maximize");
            }
            other => panic!("expected steps, got {other:?}"),
        }
        // A single native done call still collapses into a finished decision.
        let done = r#"{"tool_calls":[{"function":{"name":"done","arguments":"{\"summary\":\"Snapped.\"}"}}]}"#;
        assert!(matches!(extract_decision(done).unwrap(), AgentDecision::Done { summary, .. } if summary == "Snapped."));
    }

    #[test]
    fn a_done_after_actions_is_kept_for_single_response_completion() {
        // Top-level "done" alongside a steps action list must become a trailing done step.
        let mixed = r#"{"steps":[{"tool":"open_app","args":{"app":"WhatsApp"}}],"done":"Opened WhatsApp.","quiet":true}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(mixed).unwrap() else {
            panic!("expected action batch with done");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "open_app");
        assert_eq!(steps[1].tool, "done");
        assert_eq!(steps[1].args["summary"], "Opened WhatsApp.");
        assert_eq!(steps[1].args["quiet"], true);

        // Single tool object with a sibling done field keeps both.
        let single = r#"{"tool":"open_app","args":{"app":"Telegram"},"done":"Opened Telegram"}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(single).unwrap() else {
            panic!("expected action + done");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "open_app");
        assert_eq!(steps[1].tool, "done");
        assert_eq!(steps[1].args["summary"], "Opened Telegram");
        assert!(steps[1].args.get("quiet").is_none());

        // JSONL record carrying both a tool and done keeps the action first.
        let jsonl = "{\"seq\":1,\"op\":\"open_app\",\"app\":\"Notes\",\"done\":\"Opened Notes.\"}\n";
        let AgentDecision::Steps { steps, .. } = extract_decision(jsonl).unwrap() else {
            panic!("expected JSONL action + done");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "open_app");
        assert_eq!(steps[1].tool, "done");

        // A native tool_calls array with done after actions stays a batch (no early collapse).
        let native = r#"{"tool_calls":[
            {"function":{"name":"open_app","arguments":"{\"app\":\"WhatsApp\"}"}},
            {"function":{"name":"done","arguments":"{\"summary\":\"Opened WhatsApp.\"}"}}
        ]}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(native).unwrap() else {
            panic!("expected native action + done batch");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].tool, "done");

        // No duplicate done when one is already present, and empty done strings are ignored.
        let dup = r#"{"steps":[{"tool":"open_app","args":{"app":"Notes"}},{"tool":"done","args":{"summary":"Opened Notes."}}],"done":"Opened Notes."}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(dup).unwrap() else { panic!() };
        assert_eq!(steps.len(), 2);
        let blank = r#"{"steps":[{"tool":"open_app","args":{"app":"Notes"}}],"done":"  "}"#;
        let AgentDecision::Steps { steps, .. } = extract_decision(blank).unwrap() else { panic!() };
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn empty_plan_is_valid_but_never_hides_a_real_one() {
        let waiting = r#"{"thought":"Waiting to hear which file you mean.","steps":[]}"#;
        assert!(matches!(extract_decision(waiting), Ok(AgentDecision::Steps { steps, .. }) if steps.is_empty()));
        let mixed = format!(r#"{{"tool":"inspect","args":{{}}}} {waiting}"#);
        assert!(matches!(extract_decision(&mixed), Ok(AgentDecision::Steps { steps, .. }) if steps.len() == 1));
        assert!(matches!(extract_decision(r#"{"steps":[],"done":"Hi"}"#), Ok(AgentDecision::Done { .. })));
        assert!(extract_decision(r#"{"steps":[{"args":{}}]}"#).is_err());
    }
}
