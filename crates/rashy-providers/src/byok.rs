use crate::types::{TurnDelta, TurnRequest, TurnResponse};
use anyhow::{anyhow, Result};
use rashy_core::{ByokConfig, ProviderKind, ReasoningEffort};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex, Notify};

const MAX_BYOK_HISTORY_TURNS: usize = 10;

#[derive(Debug, Clone, Default)]
struct ByokSession {
    model: String,
    system_prompt: String,
    /// Multi-turn `(user_text, assistant_text)` history (prior images omitted to keep payloads fast
    /// while preserving full step memory and prompt prefix KV-cache!).
    turns: Vec<(String, String)>,
}

/// Persistent HTTP/2 keep-alive BYOK client with multi-turn session history, Anthropic prompt
/// caching, live SSE streaming, effort forwarding, and instant cancellation across OpenAI,
/// Anthropic, and Gemini REST APIs.
pub struct WarmByokClient {
    http: reqwest::Client,
    sessions: Arc<Mutex<HashMap<ProviderKind, ByokSession>>>,
    cancel_notify: Arc<Notify>,
}

impl Default for WarmByokClient {
    fn default() -> Self {
        Self::new()
    }
}

/// How long a provider may go without sending a byte before the request fails.
/// An idle limit, not a total one, so a long reply that keeps streaming is never cut off.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

impl WarmByokClient {
    pub fn new() -> Self {
        Self::with_idle_timeout(STREAM_IDLE_TIMEOUT)
    }

    fn with_idle_timeout(idle: Duration) -> Self {
        let http = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(4)
            .tcp_keepalive(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(idle)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            cancel_notify: Arc::new(Notify::new()),
        }
    }

    pub fn cancel_inflight(&self) {
        self.cancel_notify.notify_waiters();
    }

    pub async fn reset_session(&self, kind: &ProviderKind) {
        self.sessions.lock().await.remove(kind);
    }

    /// Runs a stateless, lock-free sidecar prompt over the existing HTTP/2 pool (used for
    /// background pre-compaction without touching the active session's history or cancel signal).
    pub async fn run_sidecar_prompt(
        &self,
        kind: &ProviderKind,
        byok: &ByokConfig,
        model: &str,
        effort: ReasoningEffort,
        system_prompt: &str,
        prompt: &str,
    ) -> Result<String> {
        let req = TurnRequest {
            system_prompt: system_prompt.to_string(),
            prompt: prompt.to_string(),
            images: Vec::new(),
            model: model.to_string(),
            effort,
            new_session: true,
        };
        let empty: Vec<(String, String)> = Vec::new();
        let (raw_text, _) = match kind {
            ProviderKind::OpenAiByok => self.send_openai(byok, &req, &empty, None).await?,
            ProviderKind::AnthropicByok => self.send_anthropic(byok, &req, &empty, None).await?,
            ProviderKind::GeminiByok => self.send_gemini(byok, &req, &empty, None).await?,
            _ => return Err(anyhow!("not a BYOK provider")),
        };
        Ok(raw_text.trim().to_string())
    }

    pub async fn send_turn(
        &self,
        kind: &ProviderKind,
        byok: &ByokConfig,
        req: &TurnRequest,
        delta_tx: Option<mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<TurnResponse> {
        let started = Instant::now();
        let history = {
            let mut guard = self.sessions.lock().await;
            let entry = guard.entry(kind.clone()).or_default();
            if req.new_session
                || entry.model != req.model
                || entry.system_prompt != req.system_prompt
            {
                entry.model = req.model.clone();
                entry.system_prompt = req.system_prompt.clone();
                entry.turns.clear();
            }
            entry.turns.clone()
        };

        let fut = async {
            match kind {
                ProviderKind::OpenAiByok => {
                    self.send_openai(byok, req, &history, delta_tx.as_ref()).await
                }
                ProviderKind::AnthropicByok => {
                    self.send_anthropic(byok, req, &history, delta_tx.as_ref()).await
                }
                ProviderKind::GeminiByok => {
                    self.send_gemini(byok, req, &history, delta_tx.as_ref()).await
                }
                _ => Err(anyhow!("not a BYOK provider")),
            }
        };

        let cancel = self.cancel_notify.notified();
        let (raw_text, thoughts) = tokio::select! {
            biased;
            _ = cancel => return Err(anyhow!("BYOK request cancelled")),
            res = fut => res?,
        };

        // Persist compact multi-turn record for KV-cache & action memory on subsequent steps
        if !raw_text.trim().is_empty() {
            let mut guard = self.sessions.lock().await;
            let entry = guard.entry(kind.clone()).or_default();
            let compact_user = if req.images.is_empty() {
                req.prompt.clone()
            } else {
                format!("[{} screenshot(s) attached]\n{}", req.images.len(), req.prompt)
            };
            entry.turns.push((compact_user, raw_text.clone()));
            if entry.turns.len() > MAX_BYOK_HISTORY_TURNS {
                let drop_n = entry.turns.len() - MAX_BYOK_HISTORY_TURNS;
                entry.turns.drain(0..drop_n);
            }
        }

        Ok(TurnResponse {
            raw_text,
            thoughts,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    async fn send_openai(
        &self,
        byok: &ByokConfig,
        req: &TurnRequest,
        history: &[(String, String)],
        delta_tx: Option<&mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<(String, String)> {
        let key = byok.openai_api_key.trim();
        if key.is_empty() {
            return Err(anyhow!("OpenAI API key is empty — set it in Settings"));
        }
        let base = if byok.openai_base_url.trim().is_empty() {
            "https://api.openai.com/v1"
        } else {
            byok.openai_base_url.trim_end_matches('/')
        };

        let messages = build_openai_messages(req, history);

        let mut body = json!({
            "model": req.model,
            "messages": messages,
            "stream": true
        });
        if is_openai_reasoning_model(&req.model) {
            body["reasoning_effort"] = json!(req.effort.as_str());
        } else {
            body["temperature"] = json!(0.1);
        }

        let resp = self
            .http
            .post(format!("{}/chat/completions", base))
            .bearer_auth(key)
            .json(&body)
            .send()
            .await?;
        let resp = ensure_success(resp, key).await?;

        read_sse_or_json(resp, SseVendor::OpenAi, delta_tx).await
    }

    async fn send_anthropic(
        &self,
        byok: &ByokConfig,
        req: &TurnRequest,
        history: &[(String, String)],
        delta_tx: Option<&mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<(String, String)> {
        let key = byok.anthropic_api_key.trim();
        if key.is_empty() {
            return Err(anyhow!("Anthropic API key is empty — set it in Settings"));
        }
        let base = if byok.anthropic_base_url.trim().is_empty() {
            "https://api.anthropic.com"
        } else {
            byok.anthropic_base_url.trim_end_matches('/')
        };
        let endpoint = if base.ends_with("/v1") {
            format!("{}/messages", base)
        } else {
            format!("{}/v1/messages", base)
        };

        // Stable prefix first (system cached, then immutable history), volatile prompt/images last.
        let body = build_anthropic_body(req, history);

        let resp = self
            .http
            .post(endpoint)
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await?;
        let resp = ensure_success(resp, key).await?;

        read_sse_or_json(resp, SseVendor::Anthropic, delta_tx).await
    }

    async fn send_gemini(
        &self,
        byok: &ByokConfig,
        req: &TurnRequest,
        history: &[(String, String)],
        delta_tx: Option<&mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<(String, String)> {
        let key = byok.gemini_api_key.trim();
        if key.is_empty() {
            return Err(anyhow!("Gemini API key is empty — set it in Settings"));
        }
        let base = if byok.gemini_base_url.trim().is_empty() {
            "https://generativelanguage.googleapis.com"
        } else {
            byok.gemini_base_url.trim_end_matches('/')
        };

        let mut contents: Vec<Value> = Vec::with_capacity(history.len() * 2 + 1);
        for (u, a) in history {
            contents.push(json!({ "role": "user", "parts": [{ "text": u }] }));
            contents.push(json!({ "role": "model", "parts": [{ "text": a }] }));
        }
        let mut parts = Vec::with_capacity(req.images.len() + 1);
        for img in &req.images {
            parts.push(json!({
                "inline_data": {
                    "mime_type": img.mime_type,
                    "data": img.base64_data
                }
            }));
        }
        parts.push(json!({ "text": req.prompt }));
        contents.push(json!({ "role": "user", "parts": parts }));

        let mut gen_cfg = json!({ "temperature": 0.1 });
        if let Some(budget) = gemini_thinking_budget(&req.model, req.effort) {
            gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": budget });
        }

        let mut body = json!({
            "contents": contents,
            "generationConfig": gen_cfg
        });
        if !req.system_prompt.is_empty() {
            body["system_instruction"] = json!({ "parts": [{ "text": req.system_prompt }] });
        }

        let url = format!(
            "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
            base, req.model
        );
        let resp = self
            .http
            .post(url)
            // reqwest errors include the URL, so the key must not be part of it.
            .header("x-goog-api-key", key)
            .json(&body)
            .send()
            .await?;
        let resp = ensure_success(resp, key).await?;

        read_sse_or_json(resp, SseVendor::Gemini, delta_tx).await
    }
}

const MAX_ERROR_BODY_BYTES: usize = 8192;
const MAX_ERROR_SNIPPET_CHARS: usize = 320;

/// Checks an HTTP response status without discarding the provider's error body,
/// and redacts the request secret if a gateway ever echoes it back.
pub(crate) async fn ensure_success(
    mut resp: reqwest::Response,
    secret: &str,
) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let mut raw = Vec::new();
    while raw.len() < MAX_ERROR_BODY_BYTES {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let take = (MAX_ERROR_BODY_BYTES - raw.len()).min(chunk.len());
                raw.extend_from_slice(&chunk[..take]);
                if take < chunk.len() {
                    break;
                }
            }
            Ok(None) | Err(_) => break,
        }
    }
    let body = String::from_utf8_lossy(&raw);
    let mut detail = extract_error_detail(&body);
    if !secret.is_empty() && detail.contains(secret) {
        detail = detail.replace(secret, "[REDACTED]");
    }
    let reason = status.canonical_reason().unwrap_or("Error");
    if detail.is_empty() {
        Err(anyhow!("HTTP {} {}", status.as_u16(), reason))
    } else {
        Err(anyhow!("HTTP {} {}: {}", status.as_u16(), reason, detail))
    }
}

fn extract_error_detail(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        // Gemini streaming endpoints may wrap errors in a 1-element JSON array: `[{"error": {...}}]`.
        let root = val
            .as_array()
            .and_then(|arr| arr.first())
            .unwrap_or(&val);
        if let Some(err_obj) = root.get("error").and_then(|v| v.as_object()) {
            let mut parts: Vec<String> = Vec::new();
            for field in ["code", "type", "status", "message"] {
                if let Some(s) = err_obj.get(field).and_then(|v| v.as_str()) {
                    let s = s.trim();
                    if !s.is_empty() && !parts.iter().any(|p| p.eq_ignore_ascii_case(s)) {
                        parts.push(s.to_string());
                    }
                }
            }
            if !parts.is_empty() {
                return truncate_snippet(&parts.join(": "));
            }
        }
        for key in ["error", "message", "detail"] {
            if let Some(s) = root.get(key).and_then(|v| v.as_str()) {
                let s = s.trim();
                if !s.is_empty() {
                    return truncate_snippet(s);
                }
            }
        }
    }
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_snippet(&collapsed)
}

fn truncate_snippet(s: &str) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= MAX_ERROR_SNIPPET_CHARS {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[derive(Clone, Copy)]
enum SseVendor {
    OpenAi,
    Anthropic,
    Gemini,
}

/// OpenAI-compatible chat messages with a cache-stable prefix:
/// `[system] + history... + final user turn (text first, images last)`.
/// Nothing volatile ever precedes the stable system/history prefix.
fn build_openai_messages(req: &TurnRequest, history: &[(String, String)]) -> Vec<Value> {
    let mut messages: Vec<Value> = Vec::with_capacity(history.len() * 2 + 2);
    if !req.system_prompt.is_empty() {
        messages.push(json!({ "role": "system", "content": req.system_prompt }));
    }
    for (u, a) in history {
        messages.push(json!({ "role": "user", "content": u }));
        messages.push(json!({ "role": "assistant", "content": a }));
    }
    if req.images.is_empty() {
        messages.push(json!({ "role": "user", "content": req.prompt }));
    } else {
        let mut user_parts = vec![json!({ "type": "text", "text": req.prompt })];
        for img in &req.images {
            let detail = if img.base64_data.len() <= 24_000 { "low" } else { "auto" };
            user_parts.push(json!({
                "type": "image_url",
                "image_url": {
                    "url": format!("data:{};base64,{}", img.mime_type, img.base64_data),
                    "detail": detail
                }
            }));
        }
        messages.push(json!({ "role": "user", "content": user_parts }));
    }
    messages
}

/// Anthropic Messages payload: cached system prefix first, immutable history next, and
/// the current turn's prompt text followed by images (volatile state) last.
fn build_anthropic_body(req: &TurnRequest, history: &[(String, String)]) -> Value {
    let mut messages: Vec<Value> = Vec::with_capacity(history.len() * 2 + 1);
    for (u, a) in history {
        messages.push(json!({ "role": "user", "content": u }));
        messages.push(json!({ "role": "assistant", "content": a }));
    }
    let mut content = Vec::with_capacity(req.images.len() + 1);
    content.push(json!({ "type": "text", "text": req.prompt }));
    for img in &req.images {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.mime_type,
                "data": img.base64_data
            }
        }));
    }
    messages.push(json!({ "role": "user", "content": content }));
    let mut body = json!({
        "model": req.model,
        "max_tokens": 4096,
        "stream": true,
        "messages": messages
    });
    if !req.system_prompt.is_empty() {
        body["system"] = json!([{
            "type": "text",
            "text": req.system_prompt,
            "cache_control": { "type": "ephemeral" }
        }]);
    }
    body
}

async fn read_sse_or_json(
    mut resp: reqwest::Response,
    vendor: SseVendor,
    delta_tx: Option<&mpsc::UnboundedSender<TurnDelta>>,
) -> Result<(String, String)> {
    let is_sse = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

    if !is_sse {
        let body: Value = resp.json().await?;
        let (text, thoughts) = extract_non_stream_text(&body, vendor);
        return Ok((text, thoughts));
    }

    let mut text = String::new();
    let mut thoughts = String::new();
    let mut tool_calls: Vec<PendingToolCall> = Vec::new();
    // Keep raw bytes until a line is complete: a chunk can end inside a multi-byte character.
    let mut buf: Vec<u8> = Vec::new();

    while let Some(chunk) = resp.chunk().await? {
        buf.extend_from_slice(&chunk);
        while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(&buf[..nl]).trim().to_string();
            buf.drain(..=nl);
            let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let Ok(evt) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            consume_sse_event(&evt, vendor, &mut text, &mut thoughts, &mut tool_calls, delta_tx);
        }
    }

    // Drain any final line without trailing newline
    let tail = String::from_utf8_lossy(&buf);
    if let Some(data) = tail.trim().strip_prefix("data:").map(str::trim) {
        if !data.is_empty() && data != "[DONE]" {
            if let Ok(evt) = serde_json::from_str::<Value>(data) {
                consume_sse_event(&evt, vendor, &mut text, &mut thoughts, &mut tool_calls, delta_tx);
            }
        }
    }

    let text = combine_text_and_tool_calls(text, &tool_calls);
    Ok((text, thoughts))
}

#[derive(Debug, Clone, Default)]
struct PendingToolCall {
    name: String,
    args: String,
}

impl PendingToolCall {
    fn merge_name(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if self.name.is_empty() {
            self.name = name.to_string();
        } else if !self.name.contains(name) {
            self.name.push_str(name);
        }
    }

    fn merge_args(&mut self, chunk: &str) {
        if self.args.trim().is_empty() {
            self.args.clear();
        }
        self.args.push_str(chunk);
    }
}

fn ensure_tool_call(calls: &mut Vec<PendingToolCall>, index: usize) -> &mut PendingToolCall {
    while calls.len() <= index {
        calls.push(PendingToolCall::default());
    }
    &mut calls[index]
}

fn tool_calls_decision(calls: &[PendingToolCall]) -> Option<Value> {
    let mut steps = Vec::new();
    for call in calls {
        let name = call.name.trim();
        if name.is_empty() {
            continue;
        }
        let raw = call.args.trim();
        let args: Value = if raw.is_empty() {
            json!({})
        } else {
            match serde_json::from_str::<Value>(raw) {
                Ok(v) if v.is_object() => v,
                Ok(v) => json!({ "value": v }),
                Err(_) => continue,
            }
        };
        steps.push(json!({ "tool": name, "args": args }));
    }
    if steps.is_empty() {
        return None;
    }
    if steps.len() == 1 {
        let first = &steps[0];
        Some(json!({ "tool": first["tool"], "args": first["args"] }))
    } else {
        Some(json!({ "steps": steps }))
    }
}

/// Merges native tool calls (OpenAI `tool_calls` / Anthropic `tool_use` blocks) into the
/// JSON decision text the harness understands, preserving their streamed order. If the
/// assistant message also carries a JSON `{"done":"..."}` completion alongside action calls,
/// it is kept as a trailing `done` step so the task can finish in the same response.
fn combine_text_and_tool_calls(text: String, calls: &[PendingToolCall]) -> String {
    let Some(mut decision) = tool_calls_decision(calls) else {
        return text;
    };
    let trimmed = text.trim();
    if !trimmed.is_empty() {
        let text_done = serde_json::from_str::<Value>(trimmed).ok().and_then(|val| {
            let summary = val
                .get("done")
                .or_else(|| val.get("summary"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            let quiet = val.get("quiet").and_then(|v| v.as_bool()) == Some(true);
            Some((summary, quiet))
        });
        let calls_have_done = calls.iter().any(|c| matches!(c.name.trim(), "done" | "finish"));
        if let Some((summary, quiet)) = text_done.filter(|_| !calls_have_done) {
            let args = if quiet {
                json!({ "summary": summary, "quiet": true })
            } else {
                json!({ "summary": summary })
            };
            let done_step = json!({ "tool": "done", "args": args });
            if let Some(obj) = decision.as_object_mut() {
                if let Some(steps) = obj.get_mut("steps").and_then(|v| v.as_array_mut()) {
                    steps.push(done_step);
                } else {
                    let action = json!({
                        "tool": obj.remove("tool").unwrap_or(Value::Null),
                        "args": obj.remove("args").unwrap_or_else(|| json!({}))
                    });
                    obj.insert("steps".into(), json!([action, done_step]));
                }
            }
            return decision.to_string();
        }
        if let Some(obj) = decision.as_object_mut() {
            obj.insert("thought".into(), json!(trimmed));
        }
    }
    decision.to_string()
}

fn consume_sse_event(
    evt: &Value,
    vendor: SseVendor,
    text: &mut String,
    thoughts: &mut String,
    tool_calls: &mut Vec<PendingToolCall>,
    delta_tx: Option<&mpsc::UnboundedSender<TurnDelta>>,
) {
    match vendor {
        SseVendor::OpenAi => {
            if let Some(delta) = evt.pointer("/choices/0/delta") {
                if let Some(arr) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                    for item in arr {
                        let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        let call = ensure_tool_call(tool_calls, index);
                        if let Some(name) = item
                            .pointer("/function/name")
                            .and_then(|v| v.as_str())
                        {
                            call.merge_name(name);
                        }
                        if let Some(args) = item
                            .pointer("/function/arguments")
                            .and_then(|v| v.as_str())
                        {
                            call.merge_args(args);
                        }
                    }
                }
                if let Some(th) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(|v| v.as_str())
                {
                    if !th.is_empty() {
                        thoughts.push_str(th);
                        if let Some(tx) = delta_tx {
                            let _ = tx.send(TurnDelta::Thought(th.to_string()));
                        }
                    }
                }
                if let Some(c) = delta.get("content").and_then(|v| v.as_str()) {
                    if !c.is_empty() {
                        text.push_str(c);
                        if let Some(tx) = delta_tx {
                            let _ = tx.send(TurnDelta::Text(c.to_string()));
                        }
                    }
                }
            }
        }
        SseVendor::Anthropic => {
            let etype = evt.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if etype == "content_block_start" {
                if let Some(block) = evt.get("content_block") {
                    if block.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                        let index = evt.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        let call = ensure_tool_call(tool_calls, index);
                        if let Some(name) = block.get("name").and_then(|v| v.as_str()) {
                            call.merge_name(name);
                        }
                        if let Some(input) = block.get("input") {
                            if input.as_object().is_some_and(|o| !o.is_empty()) {
                                call.args = input.to_string();
                            }
                        }
                    }
                }
                return;
            }
            if etype == "content_block_delta" {
                if let Some(delta) = evt.get("delta") {
                    let dtype = delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if dtype == "input_json_delta" {
                        let index = evt.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if let Some(partial) = delta.get("partial_json").and_then(|v| v.as_str()) {
                            let call = ensure_tool_call(tool_calls, index);
                            call.merge_args(partial);
                        }
                    } else if dtype == "thinking_delta" {
                        if let Some(th) = delta.get("thinking").and_then(|v| v.as_str()) {
                            if !th.is_empty() {
                                thoughts.push_str(th);
                                if let Some(tx) = delta_tx {
                                    let _ = tx.send(TurnDelta::Thought(th.to_string()));
                                }
                            }
                        }
                    } else if dtype == "text_delta" {
                        if let Some(c) = delta.get("text").and_then(|v| v.as_str()) {
                            if !c.is_empty() {
                                text.push_str(c);
                                if let Some(tx) = delta_tx {
                                    let _ = tx.send(TurnDelta::Text(c.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }
        SseVendor::Gemini => {
            if let Some(parts) = evt
                .pointer("/candidates/0/content/parts")
                .and_then(|v| v.as_array())
            {
                for part in parts {
                    if let Some(call) = part.get("functionCall") {
                        if let Some(name) = call.get("name").and_then(|v| v.as_str()) {
                            let index = tool_calls.len();
                            let pending = ensure_tool_call(tool_calls, index);
                            pending.merge_name(name);
                            pending.args = call
                                .get("args")
                                .cloned()
                                .unwrap_or_else(|| json!({}))
                                .to_string();
                        }
                    }
                    let Some(txt) = part.get("text").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    if txt.is_empty() {
                        continue;
                    }
                    if part.get("thought").and_then(|v| v.as_bool()).unwrap_or(false) {
                        thoughts.push_str(txt);
                        if let Some(tx) = delta_tx {
                            let _ = tx.send(TurnDelta::Thought(txt.to_string()));
                        }
                    } else {
                        text.push_str(txt);
                        if let Some(tx) = delta_tx {
                            let _ = tx.send(TurnDelta::Text(txt.to_string()));
                        }
                    }
                }
            }
        }
    }
}

fn extract_non_stream_text(resp: &Value, vendor: SseVendor) -> (String, String) {
    let mut text = String::new();
    let mut thoughts = String::new();
    let mut calls: Vec<PendingToolCall> = Vec::new();
    match vendor {
        SseVendor::OpenAi => {
            if let Some(msg) = resp.pointer("/choices/0/message") {
                if let Some(reasoning) = msg
                    .get("reasoning_content")
                    .or_else(|| msg.get("reasoning"))
                    .and_then(|v| v.as_str())
                {
                    thoughts.push_str(reasoning);
                }
                match msg.get("content") {
                    Some(Value::String(s)) => text.push_str(s),
                    Some(Value::Array(parts)) => {
                        for part in parts {
                            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                                text.push_str(t);
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(arr) = msg.get("tool_calls").and_then(|v| v.as_array()) {
                    for (index, item) in arr.iter().enumerate() {
                        let call = ensure_tool_call(&mut calls, index);
                        if let Some(name) = item.pointer("/function/name").and_then(|v| v.as_str()) {
                            call.merge_name(name);
                        }
                        match item.pointer("/function/arguments") {
                            Some(Value::String(s)) => call.merge_args(s),
                            Some(v @ Value::Object(_)) => call.args = v.to_string(),
                            _ => {}
                        }
                    }
                }
            }
        }
        SseVendor::Anthropic => {
            if let Some(arr) = resp.get("content").and_then(|v| v.as_array()) {
                for block in arr {
                    match block.get("type").and_then(|v| v.as_str()) {
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                                text.push_str(t);
                            }
                        }
                        Some("thinking") => {
                            if let Some(t) = block.get("thinking").and_then(|v| v.as_str()) {
                                thoughts.push_str(t);
                            }
                        }
                        Some("tool_use") => {
                            let index = calls.len();
                            let call = ensure_tool_call(&mut calls, index);
                            if let Some(name) = block.get("name").and_then(|v| v.as_str()) {
                                call.merge_name(name);
                            }
                            call.args = block
                                .get("input")
                                .cloned()
                                .unwrap_or_else(|| json!({}))
                                .to_string();
                        }
                        _ => {}
                    }
                }
            }
        }
        SseVendor::Gemini => {
            if let Some(parts) = resp
                .pointer("/candidates/0/content/parts")
                .and_then(|v| v.as_array())
            {
                for part in parts {
                    if let Some(call) = part.get("functionCall") {
                        let index = calls.len();
                        let pending = ensure_tool_call(&mut calls, index);
                        if let Some(name) = call.get("name").and_then(|v| v.as_str()) {
                            pending.merge_name(name);
                        }
                        pending.args = call
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| json!({}))
                            .to_string();
                    }
                    if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        if part.get("thought").and_then(|v| v.as_bool()).unwrap_or(false) {
                            thoughts.push_str(t);
                        } else {
                            text.push_str(t);
                        }
                    }
                }
            }
        }
    }
    (combine_text_and_tool_calls(text, &calls), thoughts)
}

fn is_openai_reasoning_model(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("gpt-5")
        || m.starts_with("gpt-6")
}

fn gemini_thinking_budget(model: &str, effort: ReasoningEffort) -> Option<u32> {
    let m = model.trim().to_ascii_lowercase();
    if !(m.contains("2.5") || m.contains("gemini-3") || m.contains("gemini-4")) {
        return None;
    }
    let is_flash = m.contains("flash") || m.contains("lite");
    Some(match effort {
        ReasoningEffort::Low => if is_flash { 0 } else { 256 },
        ReasoningEffort::Medium => 1024,
        ReasoningEffort::High => 4096,
        ReasoningEffort::XHigh => 8192,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ChatImage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_http(
        responses: Vec<(&'static str, String)>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut captured = Vec::new();
            for (content_type, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_bytes = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut content_len = 0usize;
                let mut header_end = None;
                loop {
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    req_bytes.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = req_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let hdr = String::from_utf8_lossy(&req_bytes[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        if req_bytes.len() >= he + content_len {
                            break;
                        }
                    }
                }
                captured.push(String::from_utf8_lossy(&req_bytes).to_string());
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
            captured
        });
        (format!("http://{}", addr), handle)
    }

    /// Serves one SSE response whose events arrive `gap` apart, as a slow model streams.
    async fn spawn_drip_sse(events: Vec<String>, gap: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0u8; 8192];
            let _ = sock.read(&mut tmp).await;
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
            for evt in events {
                tokio::time::sleep(gap).await;
                if sock.write_all(evt.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = sock.shutdown().await;
        });
        base
    }

    fn openai_turn(base: String) -> (ByokConfig, TurnRequest) {
        (
            ByokConfig {
                openai_api_key: "sk-test".into(),
                openai_base_url: base,
                ..Default::default()
            },
            TurnRequest {
                system_prompt: "SYS".into(),
                prompt: "Go".into(),
                images: vec![],
                model: "gpt-5.4-mini".into(),
                effort: ReasoningEffort::High,
                new_session: true,
            },
        )
    }

    #[tokio::test]
    async fn a_stream_longer_than_the_idle_timeout_still_completes() {
        // Six events 200 ms apart take about 1.2 s, longer than the 500 ms limit, but the
        // connection is never idle for 500 ms, so the reply must arrive whole.
        let mut events: Vec<String> = ["{", "\\\"done\\\":", "\\\"a", "b", "c\\\"", "}"]
            .iter()
            .map(|t| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{t}\"}}}}]}}\n\n"))
            .collect();
        events.push("data: [DONE]\n\n".into());
        let base = spawn_drip_sse(events, Duration::from_millis(200)).await;
        let (cfg, req) = openai_turn(base);
        let r = WarmByokClient::with_idle_timeout(Duration::from_millis(500))
            .send_turn(&ProviderKind::OpenAiByok, &cfg, &req, None)
            .await
            .unwrap();
        assert_eq!(r.raw_text, "{\"done\":\"abc\"}");
    }

    #[tokio::test]
    async fn a_stalled_stream_still_times_out() {
        let first = "data: {\"choices\":[{\"delta\":{\"content\":\"{\"}}]}\n\n".to_string();
        let base = spawn_drip_sse(
            vec![first, "data: [DONE]\n\n".into()],
            Duration::from_secs(3),
        )
        .await;
        let (cfg, req) = openai_turn(base);
        let started = std::time::Instant::now();
        let err = WarmByokClient::with_idle_timeout(Duration::from_millis(300))
            .send_turn(&ProviderKind::OpenAiByok, &cfg, &req, None)
            .await
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(2), "{err:#}");
    }

    #[tokio::test]
    async fn openai_byok_streams_sse_and_preserves_multiturn_history() {
        let sse1 = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"done\\\":\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"\\\"step1\\\"}\"}}]}\n\ndata: [DONE]\n\n".to_string();
        let sse2 = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"done\\\":\\\"step2\\\"}\"}}]}\n\ndata: [DONE]\n\n".to_string();
        let (base, srv) = spawn_mock_http(vec![
            ("text/event-stream", sse1),
            ("text/event-stream", sse2),
        ])
        .await;

        let client = WarmByokClient::new();
        let cfg = ByokConfig {
            openai_api_key: "sk-test".into(),
            openai_base_url: base,
            ..Default::default()
        };
        let r1 = client
            .send_turn(
                &ProviderKind::OpenAiByok,
                &cfg,
                &TurnRequest {
                    system_prompt: "SYS".into(),
                    prompt: "First turn".into(),
                    images: vec![],
                    model: "gpt-5.4-mini".into(),
                    effort: ReasoningEffort::Low,
                    new_session: true,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(r1.raw_text, "{\"done\":\"step1\"}");

        let r2 = client
            .send_turn(
                &ProviderKind::OpenAiByok,
                &cfg,
                &TurnRequest {
                    system_prompt: "SYS".into(),
                    prompt: "Second turn".into(),
                    images: vec![],
                    model: "gpt-5.4-mini".into(),
                    effort: ReasoningEffort::Low,
                    new_session: false,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(r2.raw_text, "{\"done\":\"step2\"}");

        let reqs = srv.await.unwrap();
        assert!(reqs[0].contains("\"reasoning_effort\":\"low\""));
        assert!(!reqs[0].contains("\"temperature\""));
        // Second turn MUST include Turn 1's user + assistant messages in history!
        assert!(reqs[1].contains("First turn"));
        assert!(reqs[1].contains("step1"));
        assert!(reqs[1].contains("Second turn"));
    }

    #[tokio::test]
    async fn anthropic_byok_enables_ephemeral_prompt_caching_and_streams_thinking() {
        let sse = concat!(
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"plan\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"done\\\":\\\"ok\\\"}\"}}\n\n"
        )
        .to_string();
        let (base, srv) = spawn_mock_http(vec![("text/event-stream", sse)]).await;

        let client = WarmByokClient::new();
        let cfg = ByokConfig {
            anthropic_api_key: "sk-ant-test".into(),
            anthropic_base_url: base,
            ..Default::default()
        };
        let r = client
            .send_turn(
                &ProviderKind::AnthropicByok,
                &cfg,
                &TurnRequest {
                    system_prompt: "SYS_CACHED".into(),
                    prompt: "Check canvas".into(),
                    images: vec![ChatImage {
                        mime_type: "image/jpeg".into(),
                        base64_data: "XYZ".into(),
                    }],
                    model: "claude-sonnet-5-6".into(),
                    effort: ReasoningEffort::Low,
                    new_session: true,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(r.thoughts, "plan");
        assert_eq!(r.raw_text, "{\"done\":\"ok\"}");

        let reqs = srv.await.unwrap();
        assert!(reqs[0].contains("\"cache_control\":{\"type\":\"ephemeral\"}"));
        assert!(reqs[0].contains("\"max_tokens\":4096"));
        assert!(reqs[0].contains("\"data\":\"XYZ\""));
    }

    #[test]
    fn context_builders_keep_stable_prefix_first_and_volatile_state_last() {
        let req = TurnRequest {
            system_prompt: "STABLE SYSTEM PROMPT".into(),
            prompt: "GOAL: minimize youtube\nCURRENT SCREEN UIA DOM:\nWIN: YouTube".into(),
            images: vec![ChatImage {
                mime_type: "image/jpeg".into(),
                base64_data: "FRAME".into(),
            }],
            model: "openai/gpt-6.3-astra".into(),
            effort: ReasoningEffort::Low,
            new_session: false,
        };
        let history = vec![
            ("turn-1 prompt".to_string(), "{\"tool\":\"open_url\"}".to_string()),
            ("turn-2 prompt".to_string(), "{\"done\":\"ok\"}".to_string()),
        ];
        let msgs = build_openai_messages(&req, &history);
        assert_eq!(msgs.len(), 6);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[0]["content"], "STABLE SYSTEM PROMPT");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"], "turn-1 prompt");
        assert_eq!(msgs[2]["role"], "assistant");
        assert_eq!(msgs[3]["content"], "turn-2 prompt");
        assert_eq!(msgs[4]["role"], "assistant");
        let last = msgs.last().unwrap();
        assert_eq!(last["role"], "user");
        let parts = last["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["type"], "text");
        assert!(parts[0]["text"].as_str().unwrap().starts_with("GOAL:"));
        assert_eq!(parts[1]["type"], "image_url");
        let serialized = serde_json::to_string(&msgs).unwrap();
        assert_eq!(
            serialized.find("STABLE SYSTEM PROMPT") < serialized.find("CURRENT SCREEN UIA DOM"),
            true,
            "system prompt must precede dynamic DOM state"
        );
        assert!(serialized.find("turn-1 prompt").unwrap() < serialized.find("CURRENT SCREEN UIA DOM").unwrap());
        assert!(serialized.find("image_url").unwrap() > serialized.find("CURRENT SCREEN UIA DOM").unwrap());

        let body = build_anthropic_body(&req, &history);
        assert_eq!(body["system"][0]["text"], "STABLE SYSTEM PROMPT");
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        let history_msgs = body["messages"].as_array().unwrap();
        assert_eq!(history_msgs.len(), 5);
        assert_eq!(history_msgs[0]["content"], "turn-1 prompt");
        let last_blocks = history_msgs.last().unwrap()["content"].as_array().unwrap();
        assert_eq!(last_blocks.len(), 2);
        assert_eq!(last_blocks[0]["type"], "text");
        assert_eq!(last_blocks[1]["type"], "image");
        // Anthropic carries the cached system prompt in its own top-level `system` field and
        // keeps the current turn's text before its images (volatile state last in the content).
        assert_eq!(body["system"][0]["text"], "STABLE SYSTEM PROMPT");
    }

    #[tokio::test]
    async fn openai_and_anthropic_stream_multiple_native_tool_calls_in_order() {
        // OpenAI: two tool calls whose arguments arrive split across SSE chunks, out of order.
        let sse_openai = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"window_control\",\"arguments\":\"{\\\"action\\\":\\\"left-\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_2\",\"type\":\"function\",\"function\":{\"name\":\"hotkey\",\"arguments\":\"{\\\"keys\\\":\\\"cmd+l\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"half\\\",\\\"title\\\":\\\"youtube\\\"}\"}}]}}]}\n\n",
            "data: [DONE]\n\n"
        )
        .to_string();
        // Anthropic: two tool_use content blocks with streamed input_json_delta.
        let sse_anthropic = concat!(
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"click\",\"input\":{}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"name\\\":\\\"Bottom\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\" Left\\\"}\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_2\",\"name\":\"type_text\",\"input\":{}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"text\\\":\\\"hi\\\"}\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n"
        )
        .to_string();
        let (base, srv) = spawn_mock_http(vec![
            ("text/event-stream", sse_openai),
            ("text/event-stream", sse_anthropic),
        ])
        .await;
        let client = WarmByokClient::new();
        let openai_cfg = ByokConfig {
            openai_api_key: "sk-test".into(),
            openai_base_url: base.clone(),
            ..Default::default()
        };
        let req = |model: &str| TurnRequest {
            system_prompt: "SYS".into(),
            prompt: "Go".into(),
            images: vec![],
            model: model.into(),
            effort: ReasoningEffort::Low,
            new_session: true,
        };
        let r1 = client
            .send_turn(&ProviderKind::OpenAiByok, &openai_cfg, &req("gpt-6.3-astra"), None)
            .await
            .unwrap();
        let d1 = crate::decision::extract_decision(&r1.raw_text).unwrap();
        let crate::decision::AgentDecision::Steps { steps, .. } = d1 else {
            panic!("expected steps from OpenAI tool_calls: {}", r1.raw_text)
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "window_control");
        assert_eq!(steps[0].args["action"], "left-half");
        assert_eq!(steps[0].args["title"], "youtube");
        assert_eq!(steps[1].tool, "hotkey");
        assert_eq!(steps[1].args["keys"], "cmd+l");

        let anthropic_cfg = ByokConfig {
            anthropic_api_key: "sk-ant".into(),
            anthropic_base_url: base,
            ..Default::default()
        };
        let r2 = client
            .send_turn(&ProviderKind::AnthropicByok, &anthropic_cfg, &req("claude-sonnet-5-6"), None)
            .await
            .unwrap();
        let d2 = crate::decision::extract_decision(&r2.raw_text).unwrap();
        let crate::decision::AgentDecision::Steps { steps, .. } = d2 else {
            panic!("expected steps from Anthropic tool_use: {}", r2.raw_text)
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "click");
        assert_eq!(steps[0].args["name"], "Bottom Left");
        assert_eq!(steps[1].tool, "type_text");
        assert_eq!(steps[1].args["text"], "hi");
        let _ = srv.await.unwrap();
    }

    #[tokio::test]
    async fn non_stream_native_tool_calls_are_also_accepted() {
        let body = r#"{"choices":[{"message":{"content":null,"tool_calls":[
            {"id":"c1","type":"function","function":{"name":"open_app","arguments":"{\"app\":\"Telegram\"}"}},
            {"id":"c2","type":"function","function":{"name":"done","arguments":"{\"summary\":\"Opened Telegram\"}"}}
        ]}}]}"#;
        let (base, srv) = spawn_mock_http(vec![("application/json", body.into())]).await;
        let client = WarmByokClient::new();
        let cfg = ByokConfig {
            openai_api_key: "sk-test".into(),
            openai_base_url: base,
            ..Default::default()
        };
        let r = client
            .send_turn(
                &ProviderKind::OpenAiByok,
                &cfg,
                &TurnRequest {
                    system_prompt: "SYS".into(),
                    prompt: "Go".into(),
                    images: vec![],
                    model: "gpt-6.3-astra".into(),
                    effort: ReasoningEffort::Low,
                    new_session: true,
                },
                None,
            )
            .await
            .unwrap();
        let crate::decision::AgentDecision::Steps { steps, .. } =
            crate::decision::extract_decision(&r.raw_text).unwrap()
        else {
            panic!("expected steps: {}", r.raw_text)
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "open_app");
        assert_eq!(steps[1].tool, "done");
        let _ = srv.await.unwrap();
    }

    #[tokio::test]
    async fn gemini_byok_streams_sse_thoughts_and_sets_low_thinking_budget() {
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"fast\",\"thought\":true}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"done\\\":\\\"gem\\\"}\"}]}}]}\n\n"
        )
        .to_string();
        let (base, srv) = spawn_mock_http(vec![("text/event-stream", sse)]).await;

        let client = WarmByokClient::new();
        let cfg = ByokConfig {
            gemini_api_key: "AIza-test".into(),
            gemini_base_url: base,
            ..Default::default()
        };
        let r = client
            .send_turn(
                &ProviderKind::GeminiByok,
                &cfg,
                &TurnRequest {
                    system_prompt: "SYS_GEM".into(),
                    prompt: "Go".into(),
                    images: vec![],
                    model: "gemini-2.5-flash".into(),
                    effort: ReasoningEffort::Low,
                    new_session: true,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(r.thoughts, "fast");
        assert_eq!(r.raw_text, "{\"done\":\"gem\"}");

        let reqs = srv.await.unwrap();
        assert!(reqs[0].contains("streamGenerateContent?alt=sse"));
        assert!(reqs[0].contains("\"thinkingBudget\":0"));
    }

    /// "Test API" in Settings shows errors as they are, so they must never contain the key.
    #[tokio::test]
    async fn gemini_errors_do_not_contain_the_api_key() {
        const KEY: &str = "AIza-secret-key";
        let request = TurnRequest {
            system_prompt: String::new(),
            prompt: "Go".into(),
            images: vec![],
            model: "gemini-2.5-flash".into(),
            effort: ReasoningEffort::Low,
            new_session: true,
        };
        let config = |base: String| ByokConfig {
            gemini_api_key: KEY.into(),
            gemini_base_url: base,
            ..Default::default()
        };

        // The provider rejects the request.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0u8; 4096];
            let n = sock.read(&mut bytes).await.unwrap();
            sock.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let _ = sock.shutdown().await;
            // Closing with unread request bytes could reset the connection.
            let _ = sock.read_to_end(&mut Vec::new()).await;
            String::from_utf8_lossy(&bytes[..n]).to_string()
        });
        let err = WarmByokClient::new()
            .send_turn(&ProviderKind::GeminiByok, &config(base.clone()), &request, None)
            .await
            .unwrap_err();
        let sent = server.await.unwrap();
        let shown = format!("{err:#}");
        assert!(shown.contains("429"), "{shown}");
        assert!(!shown.contains(KEY), "{shown}");
        assert!(sent.contains(&format!("x-goog-api-key: {KEY}")), "{sent}");
        assert!(!sent.lines().next().unwrap().contains(KEY), "{sent}");

        // The server is gone, so the connection itself fails.
        let err = WarmByokClient::new()
            .send_turn(&ProviderKind::GeminiByok, &config(base.clone()), &request, None)
            .await
            .unwrap_err();
        assert!(!format!("{err:#} {err:?}").contains(KEY), "{err:#}");
        let err = crate::test_byok_connection(&ProviderKind::GeminiByok, &config(base), "")
            .await
            .unwrap_err();
        assert!(!format!("{err:#} {err:?}").contains(KEY), "{err:#}");
    }

    #[tokio::test]
    async fn gemini_connection_test_sends_the_key_as_a_header() {
        let body = r#"{"models":[{"name":"models/gemini-2.5-flash"}]}"#.to_string();
        let (base, srv) = spawn_mock_http(vec![("application/json", body)]).await;
        let cfg = ByokConfig {
            gemini_api_key: "AIza-test".into(),
            gemini_base_url: base,
            ..Default::default()
        };
        let status = crate::test_byok_connection(&ProviderKind::GeminiByok, &cfg, "").await.unwrap();
        assert!(status.contains("1 models visible"), "{status}");
        let reqs = srv.await.unwrap();
        assert!(reqs[0].starts_with("GET /v1beta/models HTTP/1.1"), "{}", reqs[0]);
        assert!(reqs[0].contains("x-goog-api-key: AIza-test"), "{}", reqs[0]);
    }

    /// Network chunks can end anywhere, including inside a multi-byte UTF-8 character.
    #[tokio::test]
    async fn sse_keeps_characters_split_across_network_chunks() {
        let expected = "café 日本語 🚀";
        let events = [
            (ProviderKind::OpenAiByok, json!({"choices": [{"delta": {"content": expected}}]})),
            (ProviderKind::AnthropicByok, json!({
                "type": "content_block_delta",
                "delta": {"type": "text_delta", "text": expected}
            })),
            (ProviderKind::GeminiByok, json!({
                "candidates": [{"content": {"parts": [{"text": expected}]}}]
            })),
        ];
        for (kind, event) in events {
            // The second form has no trailing newline, so it covers the end-of-stream path.
            for sse in [format!("data: {event}\n\n"), format!("data: {event}")] {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let base = format!("http://{}", listener.local_addr().unwrap());
                let server = tokio::spawn(async move {
                    let (mut sock, _) = listener.accept().await.unwrap();
                    let mut request = [0u8; 4096];
                    let _ = sock.read(&mut request).await.unwrap();
                    let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
                    // One HTTP chunk per byte splits every multi-byte character.
                    for byte in sse.bytes() {
                        resp.extend_from_slice(b"1\r\n");
                        resp.push(byte);
                        resp.extend_from_slice(b"\r\n");
                    }
                    resp.extend_from_slice(b"0\r\n\r\n");
                    sock.write_all(&resp).await.unwrap();
                    let _ = sock.shutdown().await;
                    // Closing with unread request bytes could reset the connection.
                    let _ = sock.read_to_end(&mut Vec::new()).await;
                });
                let cfg = ByokConfig {
                    openai_api_key: "test".into(),
                    openai_base_url: base.clone(),
                    anthropic_api_key: "test".into(),
                    anthropic_base_url: base.clone(),
                    gemini_api_key: "test".into(),
                    gemini_base_url: base,
                };
                let request = TurnRequest {
                    system_prompt: String::new(),
                    prompt: "Go".into(),
                    images: vec![],
                    model: "test-model".into(),
                    effort: ReasoningEffort::Low,
                    new_session: true,
                };
                let (delta_tx, mut delta_rx) = mpsc::unbounded_channel();
                let reply = WarmByokClient::new()
                    .send_turn(&kind, &cfg, &request, Some(delta_tx))
                    .await
                    .unwrap();
                server.await.unwrap();
                assert_eq!(reply.raw_text, expected, "{kind:?}");
                assert!(matches!(delta_rx.try_recv(), Ok(TurnDelta::Text(t)) if t == expected));
            }
        }
    }

    #[tokio::test]
    async fn byok_errors_preserve_provider_reason_for_diagnosis_and_redact_keys() {
        use rashy_core::{diagnose_provider_error, FailureDiagnosis, NetworkSnapshot, NetworkStatus};

        let healthy = NetworkSnapshot {
            status: NetworkStatus::Healthy { rtt_ms: 25 },
            ..Default::default()
        };

        let cases = [
            (
                ProviderKind::OpenAiByok,
                "OpenAI",
                "429 Too Many Requests",
                r#"{"error":{"message":"You exceeded your current quota, please check your plan.","type":"insufficient_quota","code":"insufficient_quota"}}"#,
                "sk-secret-openai",
                FailureDiagnosis::QuotaExceeded,
                "quota reached",
            ),
            (
                ProviderKind::AnthropicByok,
                "Anthropic",
                "400 Bad Request",
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}"#,
                "sk-ant-secret",
                FailureDiagnosis::QuotaExceeded,
                "quota reached",
            ),
            (
                ProviderKind::GeminiByok,
                "Gemini",
                "400 Bad Request",
                r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key. (AIza-secret-echo)","status":"INVALID_ARGUMENT"}}]"#,
                "AIza-secret-echo",
                FailureDiagnosis::AuthRequired,
                "Settings",
            ),
        ];

        for (kind, provider_name, status_line, body, secret, expected_diag, expected_hint) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let status_owned = status_line.to_string();
            let body_owned = body.to_string();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = vec![0u8; 4096];
                let _ = sock.read(&mut req_buf).await.unwrap();
                let resp = format!(
                    "HTTP/1.1 {status_owned}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_owned}",
                    body_owned.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
                let _ = sock.read_to_end(&mut Vec::new()).await;
            });

            let cfg = ByokConfig {
                openai_api_key: secret.into(),
                openai_base_url: base.clone(),
                anthropic_api_key: secret.into(),
                anthropic_base_url: base.clone(),
                gemini_api_key: secret.into(),
                gemini_base_url: base,
            };
            let request = TurnRequest {
                system_prompt: String::new(),
                prompt: "Go".into(),
                images: vec![],
                model: "test-model".into(),
                effort: ReasoningEffort::Low,
                new_session: true,
            };

            let err = WarmByokClient::new()
                .send_turn(&kind, &cfg, &request, None)
                .await
                .unwrap_err();
            server.await.unwrap();

            let shown = format!("{err:#}");
            assert!(!shown.contains(secret), "secret leaked for {provider_name}: {shown}");
            let (diag, msg) = diagnose_provider_error(&shown, "test-model", provider_name, &healthy);
            assert_eq!(diag, expected_diag, "wrong diagnosis for {provider_name} raw={shown} msg={msg}");
            assert!(msg.contains(expected_hint), "unexpected msg for {provider_name}: {msg} (raw={shown})");
        }
    }

    #[test]
    fn content_done_alongside_native_action_calls_is_preserved() {
        let calls = vec![PendingToolCall {
            name: "open_app".into(),
            args: r#"{"app":"Notes"}"#.into(),
        }];
        let combined = combine_text_and_tool_calls(r#"{"done":"Opened Notes."}"#.into(), &calls);
        let crate::decision::AgentDecision::Steps { steps, .. } =
            crate::decision::extract_decision(&combined).unwrap()
        else {
            panic!("expected action + done batch: {combined}");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].tool, "open_app");
        assert_eq!(steps[1].tool, "done");
        assert_eq!(steps[1].args["summary"], "Opened Notes.");

        // Multiple action calls keep their order and the done lands last.
        let calls = vec![
            PendingToolCall { name: "open_url".into(), args: r#"{"url":"https://youtube.com"}"#.into() },
            PendingToolCall { name: "hotkey".into(), args: r#"{"keys":"cmd+l"}"#.into() },
        ];
        let combined = combine_text_and_tool_calls(r#"{"quiet":true,"done":"Searching YouTube."}"#.into(), &calls);
        let crate::decision::AgentDecision::Steps { steps, .. } =
            crate::decision::extract_decision(&combined).unwrap()
        else {
            panic!("expected action + done batch: {combined}");
        };
        assert_eq!(steps.iter().map(|s| s.tool.as_str()).collect::<Vec<_>>(), vec!["open_url", "hotkey", "done"]);
        assert_eq!(steps[2].args["quiet"], true);

        // An explicit native done call is never duplicated by a JSON content done.
        let calls = vec![
            PendingToolCall { name: "open_app".into(), args: r#"{"app":"Notes"}"#.into() },
            PendingToolCall { name: "done".into(), args: r#"{"summary":"Opened Notes."}"#.into() },
        ];
        let combined = combine_text_and_tool_calls(r#"{"done":"Opened Notes."}"#.into(), &calls);
        let crate::decision::AgentDecision::Steps { steps, .. } =
            crate::decision::extract_decision(&combined).unwrap()
        else {
            panic!("expected action + done batch: {combined}");
        };
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].tool, "done");
    }
}
