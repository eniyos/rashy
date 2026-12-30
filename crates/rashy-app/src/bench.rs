//! Measurement tooling:
//! - `rashy bench turn`: per-model streaming latency (TTFT, total, estimated tok/s) on the
//!   configured BYOK endpoint, shaped like one routine harness step.
//! - `rashy bench click`: local blue-square target test driven by the real macOS capture and
//!   synthetic click path (`capture_raw_bgra_frame` + `mouse_click`).

use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use rashy_core::{AppConfig, ByokConfig, ProviderKind, ReasoningEffort};
use rashy_providers::{ProviderEngine, TurnDelta, TurnRequest};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Subcommand)]
pub enum BenchCommand {
    /// Measure per-model streaming turn latency (TTFT, total, tokens/s) on the configured endpoint
    Turn {
        /// Comma-separated model ids (default: configured model plus fast candidates from /models)
        #[arg(long)]
        models: Option<String>,
        /// Runs per model; the median is reported
        #[arg(long, default_value_t = 3)]
        runs: usize,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Local blue-square click-speed benchmark (macOS)
    Click {
        /// Number of targets to hit
        #[arg(long, default_value_t = 20)]
        clicks: usize,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

pub fn run(rt: &tokio::runtime::Runtime, command: BenchCommand) -> Result<()> {
    match command {
        BenchCommand::Turn { models, runs, json } => {
            let opts = TurnOptions {
                models: parse_models(models.as_deref()),
                runs,
                json,
            };
            rt.block_on(run_turn(opts))
        }
        BenchCommand::Click { clicks, json } => run_click(ClickOptions { clicks, json }),
    }
}

const TURN_TIMEOUT: Duration = Duration::from_secs(90);
const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
const MAX_AUTO_CANDIDATES: usize = 5;

/// Short fixed system prompt carrying a tool schema as text (the harness sends tool schemas in
/// the prompt on BYOK) so every model gets an identical routine decision-shaped turn.
const BENCH_SYSTEM: &str = "You are Rashy, a fast macOS computer-use agent. Reply with exactly one compact JSON object and nothing else: {\"tool\":\"click\",\"args\":{\"x\":<number>,\"y\":<number>},\"say\":\"<short confirmation>\"}";

const BENCH_USER: &str = "Available tools: click(x,y) clicks a point on the screen. Foreground window: Target (480x480). The blue square is at (240,240). Click the blue square now.";

#[derive(Debug, Clone)]
struct TurnOptions {
    models: Vec<String>,
    runs: usize,
    json: bool,
}

#[derive(Debug, Clone)]
struct RunSample {
    ttft_ms: u64,
    first_text_ms: Option<u64>,
    total_ms: u64,
    est_tokens: usize,
    deltas: usize,
    tokens_per_s: Option<f64>,
}

#[derive(Debug, Clone)]
struct ModelSummary {
    model: String,
    ok: usize,
    runs: usize,
    ttft_ms: Option<u64>,
    first_text_ms: Option<u64>,
    total_ms: Option<u64>,
    tokens_per_s: Option<f64>,
    raw_runs: Vec<Value>,
    errors: Vec<String>,
}

fn parse_models(raw: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.unwrap_or("").split(',') {
        let model = part.trim();
        if !model.is_empty() && !out.iter().any(|existing| existing == model) {
            out.push(model.to_string());
        }
    }
    out
}

fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "[REDACTED]")
    }
}

fn provider_key<'a>(kind: &ProviderKind, api: &'a ByokConfig) -> &'a str {
    match kind {
        ProviderKind::OpenAiByok => api.openai_api_key.trim(),
        ProviderKind::AnthropicByok => api.anthropic_api_key.trim(),
        ProviderKind::GeminiByok => api.gemini_api_key.trim(),
        _ => api.openai_api_key.trim(),
    }
}

fn openai_base(api: &ByokConfig) -> String {
    let raw = api.openai_base_url.trim();
    if raw.is_empty() {
        DEFAULT_OPENAI_BASE.to_string()
    } else {
        raw.trim_end_matches('/').to_string()
    }
}

fn endpoint_label(kind: &ProviderKind, api: &ByokConfig) -> String {
    let base = match kind {
        ProviderKind::AnthropicByok => api.anthropic_base_url.trim(),
        ProviderKind::GeminiByok => api.gemini_base_url.trim(),
        _ => return openai_base(api),
    };
    if base.is_empty() {
        match kind {
            ProviderKind::AnthropicByok => "https://api.anthropic.com".to_string(),
            _ => "https://generativelanguage.googleapis.com".to_string(),
        }
    } else {
        base.trim_end_matches('/').to_string()
    }
}

fn estimate_tokens(chars: usize) -> usize {
    if chars == 0 {
        0
    } else {
        chars.div_ceil(4)
    }
}

fn median_u64(mut values: Vec<u64>) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let n = values.len();
    Some(if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2
    })
}

fn median_f64(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    Some(if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    })
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

async fn discover_models(kind: &ProviderKind, api: &ByokConfig) -> Result<Vec<String>> {
    if *kind != ProviderKind::OpenAiByok {
        bail!("model discovery is only implemented for OpenAI-compatible BYOK endpoints");
    }
    let key = api.openai_api_key.trim();
    if key.is_empty() {
        bail!("OpenAI API key is empty — set it in Settings");
    }
    let base = openai_base(api);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .context("could not create HTTP client")?;
    let resp = http
        .get(format!("{base}/models"))
        .bearer_auth(key)
        .header(reqwest::header::USER_AGENT, concat!("Rashy/", env!("CARGO_PKG_VERSION")))
        .send()
        .await
        .map_err(|e| anyhow!("request failed: {}", redact_secret(&format!("{e:#}"), key)))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("HTTP {}", status.as_u16());
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| anyhow!("invalid /models response: {}", redact_secret(&format!("{e:#}"), key)))?;
    Ok(body
        .get("data")
        .and_then(|data| data.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("id").and_then(|id| id.as_str()))
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default())
}

/// Priority class for a fast/routine model id (`0` = not a fast candidate).
fn fast_model_class(lower: &str) -> u8 {
    if ["vision", "audio", "image", "embed", "tts", "whisper", "realtime", "transcribe", "speech"]
        .iter()
        .any(|bad| lower.contains(bad))
    {
        return 0;
    }
    if lower.contains("luna") {
        6
    } else if lower.contains("flash") {
        5
    } else if lower.contains("haiku") {
        4
    } else if lower.contains("mini") || lower.contains("nano") {
        4
    } else if lower.contains("lite") {
        3
    } else if lower.contains("fast") {
        3
    } else if ["turbo", "swift", "scout", "air"].iter().any(|k| lower.contains(k)) {
        2
    } else if lower.contains("small") {
        1
    } else {
        0
    }
}

/// First version number in the model name (`gpt-6-luna` → 6.0, `gemini-3.8-flash` → 3.8).
fn model_version(lower: &str) -> f64 {
    let name = lower.rsplit('/').next().unwrap_or(lower);
    let bytes = name.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= bytes.len() {
        return 0.0;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    name[start..i].parse::<f64>().unwrap_or(0.0)
}

/// Picks the best fast candidate per vendor (never the configured model), then the top `limit`
/// across vendors, newest version first within each class.
fn select_fast_candidates(configured: &str, ids: &[String], limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let configured = configured.trim().to_ascii_lowercase();
    let mut best_per_vendor: std::collections::BTreeMap<String, (u8, f64, usize, String, String)> =
        std::collections::BTreeMap::new();
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        let lower = id.to_ascii_lowercase();
        if lower == configured {
            continue;
        }
        let class = fast_model_class(&lower);
        if class == 0 {
            continue;
        }
        let version = model_version(&lower);
        let vendor = lower.split('/').next().unwrap_or("").to_string();
        let candidate = (class, version, lower.len(), lower.clone(), id.to_string());
        let replace = match best_per_vendor.get(&vendor) {
            None => true,
            Some((c, v, len, low, _)) => (class, version) > (*c, *v)
                || ((class, version) == (*c, *v) && (lower.len(), &lower) < (*len, low)),
        };
        if replace {
            best_per_vendor.insert(vendor, candidate);
        }
    }
    let mut ranked: Vec<(u8, f64, usize, String, String)> = best_per_vendor.into_values().collect();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    ranked.into_iter().take(limit).map(|(_, _, _, _, id)| id).collect()
}

async fn run_one_turn(
    engine: &ProviderEngine,
    kind: &ProviderKind,
    api: &ByokConfig,
    model: &str,
) -> Result<RunSample> {
    let req = TurnRequest {
        system_prompt: BENCH_SYSTEM.to_string(),
        prompt: BENCH_USER.to_string(),
        images: Vec::new(),
        model: model.to_string(),
        effort: ReasoningEffort::Low,
        new_session: true,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TurnDelta>();
    let started = Instant::now();
    let fut = engine.send_turn(kind, api, &req, Some(tx));
    tokio::time::timeout(TURN_TIMEOUT, async move {
        tokio::pin!(fut);
        let mut ttft_ms: Option<u64> = None;
        let mut first_text_ms: Option<u64> = None;
        let mut out_chars = 0usize;
        let mut deltas = 0usize;
        let mut rx_open = true;
        let response = loop {
            if rx_open {
                tokio::select! {
                    biased;
                    msg = rx.recv() => match msg {
                        Some(delta) => {
                            let at = started.elapsed().as_millis() as u64;
                            if ttft_ms.is_none() {
                                ttft_ms = Some(at);
                            }
                            deltas += 1;
                            match delta {
                                TurnDelta::Text(text) => {
                                    if first_text_ms.is_none() && !text.trim().is_empty() {
                                        first_text_ms = Some(at);
                                    }
                                    out_chars += text.chars().count();
                                }
                                TurnDelta::Thought(thought) => out_chars += thought.chars().count(),
                            }
                        }
                        None => rx_open = false,
                    },
                    res = &mut fut => break res,
                }
            } else {
                break (&mut fut).await;
            }
        };
        let total_ms = started.elapsed().as_millis() as u64;
        let response = response?;
        while let Ok(delta) = rx.try_recv() {
            deltas += 1;
            match delta {
                TurnDelta::Text(text) => out_chars += text.chars().count(),
                TurnDelta::Thought(thought) => out_chars += thought.chars().count(),
            }
        }
        let chars = if out_chars > 0 {
            out_chars
        } else {
            response.raw_text.chars().count() + response.thoughts.chars().count()
        };
        let est_tokens = estimate_tokens(chars);
        let ttft_ms = ttft_ms.unwrap_or(total_ms);
        let gen_ms = total_ms.saturating_sub(ttft_ms);
        let tokens_per_s = if est_tokens > 0 {
            let window_ms = if gen_ms > 0 { gen_ms } else { total_ms.max(1) };
            Some(est_tokens as f64 * 1000.0 / window_ms as f64)
        } else {
            None
        };
        Ok(RunSample {
            ttft_ms,
            first_text_ms,
            total_ms,
            est_tokens,
            deltas,
            tokens_per_s,
        })
    })
    .await
    .map_err(|_| anyhow!("timed out after {}s", TURN_TIMEOUT.as_secs()))?
}

async fn run_turn(opts: TurnOptions) -> Result<()> {
    anyhow::ensure!(opts.runs >= 1, "--runs must be at least 1");
    let cfg = AppConfig::load();
    let kind = if cfg.provider.is_byok() {
        cfg.provider.clone()
    } else {
        ProviderKind::OpenAiByok
    };
    let api = cfg.api();
    let key = provider_key(&kind, api);
    anyhow::ensure!(
        !key.is_empty(),
        "No BYOK API key is configured for {} — set one in Settings",
        kind.display_name()
    );
    let configured = cfg.model.trim().to_string();
    anyhow::ensure!(!configured.is_empty(), "No model is configured in Settings");

    let models = if !opts.models.is_empty() {
        opts.models.clone()
    } else {
        let mut list = vec![configured.clone()];
        match discover_models(&kind, api).await {
            Ok(ids) => {
                for model in select_fast_candidates(&configured, &ids, MAX_AUTO_CANDIDATES) {
                    if !list.iter().any(|existing| existing == &model) {
                        list.push(model);
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "note: /models unavailable ({}); testing the configured model only",
                    redact_secret(&format!("{err:#}"), key)
                );
            }
        }
        list
    };

    let engine = ProviderEngine::new();
    let mut summaries: Vec<ModelSummary> = Vec::with_capacity(models.len());
    if !opts.json {
        let width = models.iter().map(|m| m.len()).max().unwrap_or(5).max(5) + 2;
        println!(
            "{:<width$} {:>7} {:>8} {:>9} {:>8}",
            "model", "ok/run", "ttft_ms", "total_ms", "tok/s"
        );
        println!(
            "{:<width$} {:>7} {:>8} {:>9} {:>8}",
            "-".repeat(width - 1),
            "-".repeat(7),
            "-".repeat(8),
            "-".repeat(9),
            "-".repeat(8)
        );
    }

    for model in &models {
        if !opts.json {
            eprintln!("bench turn: {model} ({} run{})", opts.runs, if opts.runs == 1 { "" } else { "s" });
        }
        let mut samples: Vec<RunSample> = Vec::new();
        let mut raw_runs: Vec<Value> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        for run_idx in 0..opts.runs {
            match run_one_turn(&engine, &kind, api, model).await {
                Ok(sample) => {
                    raw_runs.push(json!({
                        "run": run_idx + 1,
                        "ok": true,
                        "ttft_ms": sample.ttft_ms,
                        "first_text_ms": sample.first_text_ms,
                        "total_ms": sample.total_ms,
                        "est_tokens": sample.est_tokens,
                        "deltas": sample.deltas,
                        "tokens_per_s": sample.tokens_per_s.map(round1),
                    }));
                    samples.push(sample);
                }
                Err(err) => {
                    let message = redact_secret(&format!("{err:#}"), key);
                    raw_runs.push(json!({"run": run_idx + 1, "ok": false, "error": message}));
                    errors.push(message);
                }
            }
        }
        let ok = samples.len();
        let summary = ModelSummary {
            model: model.clone(),
            ok,
            runs: opts.runs,
            ttft_ms: median_u64(samples.iter().map(|s| s.ttft_ms).collect()),
            first_text_ms: median_u64(samples.iter().filter_map(|s| s.first_text_ms).collect()),
            total_ms: median_u64(samples.iter().map(|s| s.total_ms).collect()),
            tokens_per_s: median_f64(samples.iter().filter_map(|s| s.tokens_per_s).collect()),
            raw_runs,
            errors,
        };
        if !opts.json {
            let width = models.iter().map(|m| m.len()).max().unwrap_or(5).max(5) + 2;
            println!(
                "{:<width$} {:>3}/{:<3} {:>8} {:>9} {:>8}",
                summary.model,
                summary.ok,
                summary.runs,
                summary.ttft_ms.map_or("-".to_string(), |v| v.to_string()),
                summary.total_ms.map_or("-".to_string(), |v| v.to_string()),
                summary.tokens_per_s.map_or("-".to_string(), |v| format!("{:.1}", round1(v))),
            );
        }
        summaries.push(summary);
    }

    if opts.json {
        let results: Vec<Value> = summaries
            .iter()
            .map(|s| {
                json!({
                    "model": s.model,
                    "ok": s.ok,
                    "runs": s.runs,
                    "ttft_ms": s.ttft_ms,
                    "first_text_ms": s.first_text_ms,
                    "total_ms": s.total_ms,
                    "tokens_per_s": s.tokens_per_s.map(round1),
                    "errors": s.errors,
                    "raw_runs": s.raw_runs,
                })
            })
            .collect();
        let report = json!({
            "provider": kind.id(),
            "endpoint": endpoint_label(&kind, api),
            "effort": ReasoningEffort::Low.as_str(),
            "runs": opts.runs,
            "generated_at": chrono::Utc::now().to_rfc3339(),
            "results": results,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for summary in &summaries {
            for error in &summary.errors {
                eprintln!("  ! {} failed: {}", summary.model, error);
            }
        }
        println!();
        println!(
            "median of {} run{} per model · reasoning effort low · tok/s estimated (chars/4, streamed tokens over total minus TTFT)",
            opts.runs,
            if opts.runs == 1 { "" } else { "s" }
        );
    }

    engine.shutdown_all().await;
    anyhow::ensure!(
        summaries.iter().any(|s| s.ok > 0),
        "every model turn failed; see the errors above"
    );
    Ok(())
}

#[derive(Debug, Clone)]
struct ClickOptions {
    clicks: usize,
    json: bool,
}

#[derive(Debug, Clone)]
struct ClickReport {
    clicks_requested: usize,
    hits: usize,
    misses: usize,
    lost: usize,
    clicks_sent: usize,
    hits_per_min: f64,
    median_reaction_ms: Option<u64>,
    p90_reaction_ms: Option<u64>,
    median_click_ms: Option<u64>,
    elapsed_ms: u64,
    window_left: i32,
    window_top: i32,
    window_width: i32,
    window_height: i32,
    window_id: isize,
    grid: u32,
    target_size_pt: u32,
    stream_cache_hits: u64,
    stream_cache_misses: u64,
    stream_state: String,
    reactions_ms: Vec<u64>,
}

impl ClickReport {
    fn to_json(&self) -> Value {
        json!({
            "ok": true,
            "completed": self.hits >= self.clicks_requested,
            "clicks_requested": self.clicks_requested,
            "hits": self.hits,
            "misses": self.misses,
            "lost": self.lost,
            "clicks_sent": self.clicks_sent,
            "hits_per_min": self.hits_per_min,
            "median_reaction_ms": self.median_reaction_ms,
            "p90_reaction_ms": self.p90_reaction_ms,
            "median_click_ms": self.median_click_ms,
            "elapsed_ms": self.elapsed_ms,
            "window": {"left": self.window_left, "top": self.window_top, "width": self.window_width, "height": self.window_height, "id": self.window_id},
            "grid": self.grid,
            "target_size_pt": self.target_size_pt,
            "stream_cache_hits": self.stream_cache_hits,
            "stream_cache_misses": self.stream_cache_misses,
            "stream_state": self.stream_state,
            "reactions_ms": self.reactions_ms,
        })
    }
}

fn run_click(opts: ClickOptions) -> Result<()> {
    anyhow::ensure!(opts.clicks >= 1, "--clicks must be at least 1");
    anyhow::ensure!(opts.clicks <= 1000, "--clicks is capped at 1000 per run");
    let report = platform_click(opts.clicks)?;
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&report.to_json())?);
    } else {
        print_click_report(&report);
    }
    Ok(())
}

fn fmt_opt_ms(value: Option<u64>) -> String {
    value.map_or_else(|| "-".to_string(), |ms| format!("{ms} ms"))
}

fn print_click_report(report: &ClickReport) {
    println!("=== Rashy Bench Click ===");
    println!(
        "window {}x{} at ({}, {}) · {}x{} grid · target {} pt",
        report.window_width,
        report.window_height,
        report.window_left,
        report.window_top,
        report.grid,
        report.grid,
        report.target_size_pt
    );
    println!(
        "hits {}/{} · clicks sent {} · elapsed {:.2} s",
        report.hits,
        report.clicks_requested,
        report.clicks_sent,
        report.elapsed_ms as f64 / 1000.0
    );
    println!("hits/min {:.1}", report.hits_per_min);
    println!(
        "median reaction {} · p90 {} · median mouse_click {}",
        fmt_opt_ms(report.median_reaction_ms),
        fmt_opt_ms(report.p90_reaction_ms),
        fmt_opt_ms(report.median_click_ms)
    );
    println!("misses {} · lost {}", report.misses, report.lost);
    println!(
        "screen stream cache: {} hits / {} misses ({})",
        report.stream_cache_hits, report.stream_cache_misses, report.stream_state
    );
    if report.hits < report.clicks_requested {
        println!(
            "note: stopped after {} attempts with {} of {} targets hit",
            report.clicks_sent, report.hits, report.clicks_requested
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlueTarget {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: usize,
}

const MIN_BLUE_PIXELS: usize = 64;

/// Finds the solid blue square (`#007AFF`) in a top-down BGRA frame.
pub fn find_blue_target(bgra: &[u8], width: u32, height: u32) -> Option<BlueTarget> {
    let pixels_total = width as usize * height as usize;
    if pixels_total == 0 || bgra.len() < pixels_total * 4 {
        return None;
    }
    let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
    let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
    let (mut sum_x, mut sum_y) = (0i64, 0i64);
    let mut count = 0usize;
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let b = bgra[idx] as i32;
            let g = bgra[idx + 1] as i32;
            let r = bgra[idx + 2] as i32;
            if b >= 180 && b - r >= 100 && b - g >= 55 && r <= 100 {
                count += 1;
                sum_x += x as i64;
                sum_y += y as i64;
                min_x = min_x.min(x as i32);
                min_y = min_y.min(y as i32);
                max_x = max_x.max(x as i32);
                max_y = max_y.max(y as i32);
            }
        }
    }
    if count < MIN_BLUE_PIXELS {
        return None;
    }
    Some(BlueTarget {
        x: (sum_x as f64 / count as f64).round() as i32,
        y: (sum_y as f64 / count as f64).round() as i32,
        width: max_x - min_x + 1,
        height: max_y - min_y + 1,
        pixels: count,
    })
}

fn percentile_u64(sorted: &[u64], percentile: f64) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() as f64 * percentile).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(sorted[idx])
}

#[cfg(target_os = "macos")]
fn platform_click(clicks: usize) -> Result<ClickReport> {
    click_platform::run_clicks(clicks)
}

#[cfg(not(target_os = "macos"))]
fn platform_click(_clicks: usize) -> Result<ClickReport> {
    bail!("rashy bench click is currently implemented for macOS only")
}

#[cfg(target_os = "macos")]
mod click_platform {
    use super::*;
    use rashy_cursor::screenshot::{
        start_stream, stop_stream, stream_state, stream_stats, ScreenStreamState,
    };
    use rashy_cursor::{capture_raw_bgra_frame, ScreenResolution, ScreenshotScope};
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};

    const HELPER_SOURCE: &str = r#"import AppKit
import Darwin

func emit(_ obj: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: obj, options: []) else { return }
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data([0x0A]))
}

let gridN = 8
let cell = 60.0
let targetSize = 44.0
let winW = Double(gridN) * cell
let winH = Double(gridN) * cell
let blue = NSColor(srgbRed: 0.0, green: 122.0 / 255.0, blue: 1.0, alpha: 1.0)
let background = NSColor(srgbRed: 0.96, green: 0.96, blue: 0.96, alpha: 1.0)

func cellOrigin(_ idx: Int) -> (Double, Double) {
    let col = idx % gridN
    let row = idx / gridN
    return (Double(col) * cell + (cell - targetSize) / 2.0,
            Double(row) * cell + (cell - targetSize) / 2.0)
}

final class TargetWindow: NSWindow {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}

final class TargetView: NSView {
    var cellIndex = 0
    var hits = 0
    var misses = 0
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        background.setFill()
        NSBezierPath(rect: bounds).fill()
        blue.setFill()
        let (ox, oy) = cellOrigin(cellIndex)
        NSBezierPath(rect: NSRect(x: ox, y: oy, width: targetSize, height: targetSize)).fill()
    }

    override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        let (ox, oy) = cellOrigin(cellIndex)
        let hit = p.x >= ox && p.x <= ox + targetSize && p.y >= oy && p.y <= oy + targetSize
        let window = self.window!
        let frame = window.frame
        let primary = NSScreen.screens.first?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let top = primary.height - (frame.origin.y + frame.size.height)
        let gx = Int((frame.origin.x + p.x).rounded())
        let gy = Int((top + p.y).rounded())
        if hit {
            hits += 1
            let old = cellIndex
            var next = old
            while next == old {
                next = Int.random(in: 0..<(gridN * gridN))
            }
            cellIndex = next
            needsDisplay = true
            displayIfNeeded()
            emit(["event": "hit", "hits": hits, "misses": misses, "x": gx, "y": gy, "cell": next])
        } else {
            misses += 1
            emit(["event": "miss", "hits": hits, "misses": misses, "x": gx, "y": gy])
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)

let primary = NSScreen.screens.first?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
let winRect = NSRect(x: primary.origin.x + (primary.width - winW) / 2.0,
                     y: primary.origin.y + (primary.height - winH) / 2.0,
                     width: winW, height: winH)
let window = TargetWindow(contentRect: winRect, styleMask: [.borderless], backing: .buffered, defer: false)
window.title = "Rashy Bench Click Target"
window.isReleasedWhenClosed = false
window.backgroundColor = background
window.isOpaque = true
window.hasShadow = false
window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
let view = TargetView(frame: NSRect(x: 0, y: 0, width: winW, height: winH))
view.cellIndex = Int.random(in: 0..<(gridN * gridN))
window.contentView = view
window.makeKeyAndOrderFront(nil)
window.orderFrontRegardless()
window.makeFirstResponder(view)
app.activate(ignoringOtherApps: true)
window.display()

let frame = window.frame
let top = Int((primary.height - (frame.origin.y + frame.size.height)).rounded())
emit([
    "event": "ready",
    "pid": Int(getpid()),
    "window": window.windowNumber,
    "left": Int(frame.origin.x.rounded()),
    "top": top,
    "width": Int(frame.size.width.rounded()),
    "height": Int(frame.size.height.rounded()),
    "scale": Double(window.backingScaleFactor),
    "grid": gridN,
    "target": Int(targetSize),
])

app.run()
"#;

    struct KillChild(Option<Child>);

    impl Drop for KillChild {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    struct StreamGuard;

    impl Drop for StreamGuard {
        fn drop(&mut self) {
            stop_stream();
        }
    }

    #[derive(Debug, Clone)]
    struct ReadyInfo {
        pid: i32,
        left: i32,
        top: i32,
        width: i32,
        height: i32,
        grid: u32,
        target: u32,
    }

    enum HelperMsg {
        Ready(ReadyInfo),
        Hit { at: Instant },
        Miss,
        Closed,
    }

    enum Outcome {
        Hit(Instant),
        Miss,
        Lost,
        Closed,
    }

    struct BlueHit {
        local_center: (i32, i32),
        global_center: (i32, i32),
        detected_at: Instant,
    }

    fn helper_binary() -> Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = home.join(".capy").join("work").join("rashy-bench-click");
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
        let mut hasher = Sha256::new();
        hasher.update(HELPER_SOURCE.as_bytes());
        let digest = hasher.finalize();
        let tag: String = digest.iter().take(6).map(|byte| format!("{byte:02x}")).collect();
        let binary = dir.join(format!("TargetApp-{tag}"));
        if binary.is_file() {
            return Ok(binary);
        }
        let source = dir.join(format!("target-{tag}.swift"));
        std::fs::write(&source, HELPER_SOURCE)
            .with_context(|| format!("could not write {}", source.display()))?;
        let tmp = dir.join(format!("TargetApp-{tag}.{}.tmp", std::process::id()));
        let output = match Command::new("swiftc").args(["-O", "-o"]).arg(&tmp).arg(&source).output() {
            Ok(output) => output,
            Err(err) => {
                let _ = std::fs::remove_file(&source);
                bail!(
                    "swiftc is required to build the bench target helper ({err}); install Xcode Command Line Tools"
                );
            }
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let _ = std::fs::remove_file(&tmp);
            bail!("failed to compile bench target helper: {}", stderr.trim());
        }
        std::fs::rename(&tmp, &binary)
            .with_context(|| format!("could not install {}", binary.display()))?;
        Ok(binary)
    }

    fn spawn_reader(stdout: std::process::ChildStdout) -> Receiver<HelperMsg> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                let event = value.get("event").and_then(|v| v.as_str()).unwrap_or("");
                let num = |key: &str| value.get(key).and_then(|v| v.as_i64());
                let sent = match event {
                    "ready" => tx.send(HelperMsg::Ready(ReadyInfo {
                        pid: num("pid").unwrap_or(0) as i32,
                        left: num("left").unwrap_or(0) as i32,
                        top: num("top").unwrap_or(0) as i32,
                        width: num("width").unwrap_or(0) as i32,
                        height: num("height").unwrap_or(0) as i32,
                        grid: num("grid").unwrap_or(8) as u32,
                        target: num("target").unwrap_or(44) as u32,
                    })),
                    "hit" => tx.send(HelperMsg::Hit { at: Instant::now() }),
                    "miss" => tx.send(HelperMsg::Miss),
                    _ => continue,
                };
                if sent.is_err() {
                    break;
                }
            }
            let _ = tx.send(HelperMsg::Closed);
        });
        rx
    }

    fn wait_for_outcome(rx: &Receiver<HelperMsg>, timeout: Duration) -> Outcome {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(HelperMsg::Hit { at }) => return Outcome::Hit(at),
                Ok(HelperMsg::Miss) => return Outcome::Miss,
                Ok(HelperMsg::Closed) | Err(RecvTimeoutError::Disconnected) => return Outcome::Closed,
                Ok(HelperMsg::Ready(_)) => continue,
                Err(RecvTimeoutError::Timeout) => return Outcome::Lost,
            }
        }
    }

    fn wait_for_blue(
        region: (i32, i32, i32, i32),
        exclude_local: Option<(i32, i32)>,
        timeout: Duration,
    ) -> Result<BlueHit> {
        let deadline = Instant::now() + timeout;
        let mut saw_frame = false;
        let mut last_capture_error: Option<String> = None;
        loop {
            match capture_raw_bgra_frame(
                ScreenResolution::P720,
                ScreenshotScope::Region {
                    left: region.0,
                    top: region.1,
                    width: region.2,
                    height: region.3,
                },
            ) {
                Ok(frame) => {
                    saw_frame = true;
                    if let Some(found) = find_blue_target(&frame.bgra, frame.width, frame.height) {
                        let detected_at = Instant::now();
                        let excluded = exclude_local.is_some_and(|(ex, ey)| {
                            (found.x - ex).abs() <= 8 && (found.y - ey).abs() <= 8
                        });
                        if !excluded {
                            let scale_x = frame.orig_width as f64 / frame.width.max(1) as f64;
                            let scale_y = frame.orig_height as f64 / frame.height.max(1) as f64;
                            let global_x =
                                frame.orig_left + (found.x as f64 * scale_x).round() as i32;
                            let global_y =
                                frame.orig_top + (found.y as f64 * scale_y).round() as i32;
                            return Ok(BlueHit {
                                local_center: (found.x, found.y),
                                global_center: (global_x, global_y),
                                detected_at,
                            });
                        }
                    }
                }
                Err(err) => last_capture_error = Some(format!("{err:#}")),
            }
            if Instant::now() >= deadline {
                if !saw_frame {
                    if let Some(err) = last_capture_error {
                        bail!("screen capture failed while looking for the blue target: {err}");
                    }
                }
                bail!(
                    "blue target did not appear within {}ms",
                    timeout.as_millis()
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn stream_state_label(state: ScreenStreamState) -> &'static str {
        match state {
            ScreenStreamState::Stopped => "stopped",
            ScreenStreamState::Starting => "starting",
            ScreenStreamState::Running => "running",
            ScreenStreamState::Unavailable => "unavailable (one-shot capture fallback)",
        }
    }

    pub fn run_clicks(clicks: usize) -> Result<ClickReport> {
        if !rashy_uia::ax::trusted() {
            bail!("{}", rashy_uia::ax::ACCESS_HELP);
        }
        if !rashy_cursor::screenshot::can_record_screen() {
            bail!(
                "Screen Recording permission is off. Open System Settings > Privacy & Security > Screen & System Audio Recording, enable the app running Rashy (your terminal when started from one), then restart it."
            );
        }

        let binary = helper_binary()?;
        let mut child = Command::new(&binary)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("could not launch {}", binary.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("bench target helper has no stdout pipe"))?;
        let _child_guard = KillChild(Some(child));
        let rx = spawn_reader(stdout);

        let ready_deadline = Instant::now() + Duration::from_secs(10);
        let ready = loop {
            let remaining = ready_deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(HelperMsg::Ready(info)) => break info,
                Ok(HelperMsg::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    bail!("bench target window exited before it was ready")
                }
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    bail!("bench target window did not become ready within 10s")
                }
            }
        };

        let _stream_guard = StreamGuard;
        let _ = start_stream();
        let stream_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let state = stream_state();
            if matches!(state, ScreenStreamState::Running | ScreenStreamState::Unavailable)
                || Instant::now() >= stream_deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let stats_before = stream_stats();

        let probe = (ready.left + ready.width / 2, ready.top + ready.height / 2);
        let window_deadline = Instant::now() + Duration::from_secs(3);
        let window_id = loop {
            if let Some((id, pid)) = rashy_uia::window_at(probe.0, probe.1) {
                if pid == ready.pid {
                    break id;
                }
            }
            if Instant::now() >= window_deadline {
                bail!(
                    "bench target window is not frontmost at ({}, {}) — another window may cover it",
                    probe.0,
                    probe.1
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        };

        let region = (ready.left, ready.top, ready.width.max(1), ready.height.max(1));
        let max_attempts = clicks + 10.max(clicks / 2);
        let mut blob = wait_for_blue(region, None, Duration::from_secs(5))?;
        let mut target_visible_at = blob.detected_at;
        let bench_start = target_visible_at;
        let mut hits = 0usize;
        let mut misses = 0usize;
        let mut lost = 0usize;
        let mut clicks_sent = 0usize;
        let mut consecutive_lost = 0usize;
        let mut reactions: Vec<u64> = Vec::new();
        let mut click_calls: Vec<u64> = Vec::new();
        let mut last_hit_at = bench_start;

        while hits < clicks && clicks_sent < max_attempts {
            let (gx, gy) = blob.global_center;
            clicks_sent += 1;
            let click_started = Instant::now();
            if let Err(err) = rashy_cursor::mouse_click(window_id, gx, gy, false, false) {
                return Err(err).with_context(|| format!("mouse_click failed at ({gx},{gy})"));
            }
            click_calls.push(click_started.elapsed().as_millis() as u64);
            match wait_for_outcome(&rx, Duration::from_millis(1500)) {
                Outcome::Hit(at) => {
                    hits += 1;
                    consecutive_lost = 0;
                    last_hit_at = at;
                    reactions.push(at.saturating_duration_since(target_visible_at).as_millis() as u64);
                    if hits >= clicks {
                        break;
                    }
                    let old = blob.local_center;
                    blob = wait_for_blue(region, Some(old), Duration::from_secs(3))
                        .with_context(|| format!("new target did not appear after hit {hits}"))?;
                    target_visible_at = blob.detected_at;
                }
                Outcome::Miss => {
                    misses += 1;
                    consecutive_lost = 0;
                    blob = wait_for_blue(region, None, Duration::from_secs(2))
                        .context("target disappeared after a missed click")?;
                    target_visible_at = blob.detected_at;
                }
                Outcome::Lost => {
                    lost += 1;
                    consecutive_lost += 1;
                    if consecutive_lost >= 3 {
                        bail!(
                            "3 consecutive clicks did not reach the target window; is the window covered or is Accessibility enabled for this terminal?"
                        );
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    blob = wait_for_blue(region, None, Duration::from_secs(2))
                        .context("target disappeared after an unconfirmed click")?;
                    target_visible_at = blob.detected_at;
                }
                Outcome::Closed => {
                    bail!("bench target window closed unexpectedly after {hits} hits / {misses} misses")
                }
            }
        }

        let stats_after = stream_stats();
        let elapsed_ms = last_hit_at
            .saturating_duration_since(bench_start)
            .as_millis() as u64;
        let hits_per_min = if elapsed_ms > 0 {
            hits as f64 * 60_000.0 / elapsed_ms as f64
        } else {
            0.0
        };
        let mut sorted_reactions = reactions.clone();
        sorted_reactions.sort_unstable();
        let median_reaction_ms = median_u64(reactions.clone());
        let p90_reaction_ms = percentile_u64(&sorted_reactions, 0.90);

        Ok(ClickReport {
            clicks_requested: clicks,
            hits,
            misses,
            lost,
            clicks_sent,
            hits_per_min: round1(hits_per_min),
            median_reaction_ms,
            p90_reaction_ms,
            median_click_ms: median_u64(click_calls),
            elapsed_ms,
            window_left: ready.left,
            window_top: ready.top,
            window_width: ready.width,
            window_height: ready.height,
            window_id,
            grid: ready.grid,
            target_size_pt: ready.target,
            stream_cache_hits: stats_after.cache_hits.saturating_sub(stats_before.cache_hits),
            stream_cache_misses: stats_after
                .cache_misses
                .saturating_sub(stats_before.cache_misses),
            stream_state: stream_state_label(stats_after.state).to_string(),
            reactions_ms: reactions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_dedupes_model_lists() {
        assert!(parse_models(None).is_empty());
        assert!(parse_models(Some(" , ")).is_empty());
        assert_eq!(
            parse_models(Some("a/b, c/d ,a/b,, c/d")),
            vec!["a/b".to_string(), "c/d".to_string()]
        );
    }

    #[test]
    fn redacts_secrets_from_errors() {
        let secret = "sk-test-secret-123";
        let message = "upstream rejected sk-test-secret-123";
        let clean = redact_secret(message, secret);
        assert!(!clean.contains(secret));
        assert_eq!(clean, "upstream rejected [REDACTED]");
        assert_eq!(redact_secret(message, ""), message);
    }

    #[test]
    fn medians_handle_odd_even_and_empty() {
        assert_eq!(median_u64(vec![]), None);
        assert_eq!(median_u64(vec![9]), Some(9));
        assert_eq!(median_u64(vec![30, 10, 20]), Some(20));
        assert_eq!(median_u64(vec![10, 20, 30, 40]), Some(25));
        assert_eq!(median_f64(vec![1.0, 3.0, 2.0]), Some(2.0));
        assert_eq!(median_f64(vec![1.0, 2.0]), Some(1.5));
        assert_eq!(median_f64(vec![]), None);
    }

    #[test]
    fn estimates_tokens_and_percentiles() {
        assert_eq!(estimate_tokens(0), 0);
        assert_eq!(estimate_tokens(1), 1);
        assert_eq!(estimate_tokens(4), 1);
        assert_eq!(estimate_tokens(5), 2);
        assert_eq!(percentile_u64(&[], 0.9), None);
        assert_eq!(percentile_u64(&[10, 20, 30, 40], 0.9), Some(40));
        assert_eq!(percentile_u64(&[10], 0.5), Some(10));
    }

    fn bgra_frame(width: u32, height: u32, bg: (u8, u8, u8), rect: (u32, u32, u32, u32), fg: (u8, u8, u8)) -> Vec<u8> {
        let mut data = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let idx = ((y * width + x) * 4) as usize;
                let (r, g, b) = if x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3 {
                    fg
                } else {
                    bg
                };
                data[idx] = b;
                data[idx + 1] = g;
                data[idx + 2] = r;
                data[idx + 3] = 255;
            }
        }
        data
    }

    #[test]
    fn finds_blue_square_center_and_extent_in_bgra_frame() {
        let frame = bgra_frame(480, 480, (245, 245, 245), (108, 200, 44, 44), (0, 122, 255));
        let found = find_blue_target(&frame, 480, 480).expect("blue square detected");
        // A 44px square at x=108..152 has centroid 129.5 (rounds to 130) and y centroid 221.5 (222).
        assert_eq!((found.x, found.y), (130, 222));
        assert_eq!((found.width, found.height), (44, 44));
        assert_eq!(found.pixels, 44 * 44);
    }

    #[test]
    fn ignores_white_red_green_and_tiny_blue_specks() {
        assert!(find_blue_target(&bgra_frame(64, 64, (255, 255, 255), (0, 0, 64, 64), (255, 255, 255)), 64, 64).is_none());
        assert!(find_blue_target(&bgra_frame(64, 64, (255, 255, 255), (10, 10, 10, 10), (255, 0, 0)), 64, 64).is_none());
        assert!(find_blue_target(&bgra_frame(64, 64, (255, 255, 255), (10, 10, 10, 10), (0, 255, 0)), 64, 64).is_none());
        // 2x2 blue speck is below MIN_BLUE_PIXELS.
        assert!(find_blue_target(&bgra_frame(64, 64, (245, 245, 245), (5, 5, 2, 2), (0, 122, 255)), 64, 64).is_none());
        // Short buffer is rejected safely.
        assert!(find_blue_target(&[0u8; 7], 4, 4).is_none());
    }

    #[test]
    fn fast_candidates_pick_best_per_vendor_and_skip_configured() {
        let ids: Vec<String> = [
            "google/gemini-4-neon",
            "google/gemini-3.8-flash",
            "google/gemini-3.7-flash",
            "google/gemini-3.1-flash-lite-preview",
            "openai/gpt-5.6-luna",
            "openai/gpt-6-luna",
            "deepseek-ai/DeepSeek-V4.1-Flash",
            "deepseek-ai/deepseek-v4.1-flash-1214",
            "deepseek-ai/deepseek-v4.1-flash-vision-exp",
            "Qwen/Qwen3.8-Flash",
            "MiniMaxAI/MiniMax-M3.1-Flash",
            "tencent/hy4-flash",
            "zai-org/GLM-5.4",
            "acme/vision-flash",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let picked = select_fast_candidates("google/gemini-4-neon", &ids, 5);
        assert_eq!(picked.len(), 5);
        assert_eq!(picked[0], "openai/gpt-6-luna");
        assert!(picked.iter().any(|m| m == "google/gemini-3.8-flash"));
        assert!(picked.iter().any(|m| m == "deepseek-ai/DeepSeek-V4.1-Flash"));
        assert!(picked.iter().any(|m| m == "Qwen/Qwen3.8-Flash"));
        assert!(!picked.iter().any(|m| m == "google/gemini-4-neon"));
        assert!(!picked.iter().any(|m| m.contains("vision")));
        assert!(!picked.iter().any(|m| m == "google/gemini-3.7-flash"));
        assert!(!picked.iter().any(|m| m == "openai/gpt-5.6-luna"));
        assert!(select_fast_candidates("google/gemini-4-neon", &ids, 0).is_empty());
        assert!(select_fast_candidates("x", &[], 5).is_empty());
    }

    #[test]
    fn fast_candidates_fall_back_when_no_keyword_matches() {
        let ids = vec!["zai-org/GLM-5.4".to_string(), "xai/grok4.7".to_string()];
        assert!(select_fast_candidates("zai-org/GLM-5.4", &ids, 5).is_empty());
        // If the configured model itself matches a keyword it is still excluded.
        let ids = vec!["openai/gpt-6-luna".to_string(), "openai/gpt-5.6-luna".to_string()];
        assert_eq!(
            select_fast_candidates("openai/gpt-6-luna", &ids, 5),
            vec!["openai/gpt-5.6-luna".to_string()]
        );
    }

    #[test]
    fn model_versions_parse_prefix_numbers() {
        assert_eq!(model_version("openai/gpt-6-luna"), 6.0);
        assert_eq!(model_version("google/gemini-3.8-flash"), 3.8);
        assert_eq!(model_version("deepseek-ai/deepseek-v4.1-flash-1214"), 4.1);
        assert_eq!(model_version("MiniMaxAI/MiniMax-M3.1-Flash"), 3.1);
        assert_eq!(model_version("no-digits"), 0.0);
    }
}
