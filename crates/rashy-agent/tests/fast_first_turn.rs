//! Fast first turn with bounded strong-model escalation.
//!
//! The first planning turn of a task takes the effective fast model when it is safe (final
//! speech, fresh text DOM, no vision/canvas/game surface, modest goal length); a failed or
//! rejected fast turn returns the next turn to the configured strong model, and routine fast
//! turns may resume after progress. The model endpoint runs on loopback; executed tools are
//! side-effect free (`relative_move` by zero pixels, `clear_annotations` with no overlay).
use rashy_agent::{AgentHarness, ToolExecutor};
use rashy_core::{AppConfig, ProviderKind, SteeringHub, TraceStore};
use rashy_cursor::AppCatalog;
use rashy_providers::ProviderEngine;
use rashy_uia::{Rect, UiNode, UiSnapshot, UiaEngine, WindowInfo};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio::time::timeout;

async fn read_request(reader: &mut BufReader<tokio::net::TcpStream>) -> Value {
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        if line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn last_prompt(body: &Value) -> String {
    let msg = body["messages"].as_array().and_then(|m| m.last()).unwrap();
    msg["content"]
        .as_str()
        .or_else(|| msg["content"][0]["text"].as_str())
        .unwrap_or("")
        .to_string()
}

/// Serves `responses` in order, recording `(model, last_prompt)` for every request.
async fn spawn_model_server(
    responses: Vec<Value>,
) -> (
    String,
    Arc<Mutex<Vec<(String, String)>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_srv = Arc::clone(&seen);
    let handle = tokio::spawn(async move {
        for response in responses {
            let (sock, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(sock);
            let body = read_request(&mut reader).await;
            let model = body["model"].as_str().unwrap_or("").to_string();
            let prompt = last_prompt(&body);
            seen_srv.lock().await.push((model, prompt));
            let content = response.to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                content.len(),
                content
            );
            let mut sock = reader.into_inner();
            sock.write_all(reply.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();
        }
    });
    (format!("http://{addr}"), seen, handle)
}

fn chat_text(text: &str) -> Value {
    json!({"choices":[{"message":{"content":text}}]})
}

fn test_cfg(base_url: String, strong: &str, fast: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.model = strong.into();
    cfg.fast_step_model = fast.into();
    cfg.byok.openai_base_url = base_url;
    cfg.byok.openai_api_key = "test".into();
    cfg.animate_cursor = false;
    cfg.network_health_monitoring = false;
    cfg
}

/// Text-only planning snapshot with enough interactive nodes that it is not treated as a
/// sparse/canvas app (needs_canvas_vision stays false).
fn text_dom_snapshot(title: &str, process: &str) -> UiSnapshot {
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        hwnd: 4242,
        title: title.into(),
        process_name: process.into(),
        class_name: "Main".into(),
        rect: Rect { left: 0, top: 0, right: 1200, bottom: 800 },
        is_minimized: false,
        is_maximized: false,
        is_foreground: true,
    };
    snap.nodes = (0..14)
        .map(|i| UiNode {
            id: format!("e{}", i + 1),
            role: "btn".into(),
            name: format!("Control {i}"),
            rect: Rect {
                left: 20,
                top: 20 + i as i32 * 24,
                right: 180,
                bottom: 40 + i as i32 * 24,
            },
            is_enabled: true,
            ..Default::default()
        })
        .collect();
    snap
}

fn harness_with_snapshot(snap: UiSnapshot) -> AgentHarness {
    let harness = AgentHarness::new(
        ProviderEngine::new(),
        ToolExecutor::new(UiaEngine::start().unwrap(), None, AppCatalog::new_indexed()),
        TraceStore::new(),
        SteeringHub::new(),
    );
    harness.preparer.store_snapshot(snap);
    harness
}

fn models(seen: &[(String, String)]) -> Vec<&str> {
    seen.iter().map(|(m, _)| m.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn eligible_first_turn_uses_fast_model_and_logs_the_route() {
    let (base, seen, server) = spawn_model_server(vec![chat_text(r#"{"done":"The answer is 42."}"#)]).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Notes — Scratch", "Notes"));
    let cfg = test_cfg(base, "strong-route", "fast-route");
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("What is the answer?", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(models(&seen), vec!["fast-route"], "first turn must use the eligible fast model");
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "The answer is 42.");
    let live = harness.status();
    assert_eq!(live.output_text, "The answer is 42.");
    assert!(!live.running);
    let run = harness.traces.latest_run().unwrap();
    assert!(
        run.events.iter().any(|e| e.title.starts_with("Fast first turn → fast-route")),
        "trace must record the fast first turn route: {:?}",
        run.events.iter().map(|e| &e.title).collect::<Vec<_>>()
    );
    let call_models: Vec<_> = run
        .metrics
        .model_call_metrics
        .iter()
        .map(|c| c.model.as_str())
        .collect();
    assert_eq!(call_models, vec!["fast-route"], "per-call table must name the serving model");
}

#[tokio::test(flavor = "multi_thread")]
async fn vision_snapshot_keeps_first_turn_on_the_strong_model() {
    let (base, seen, server) = spawn_model_server(vec![chat_text(r#"{"done":"The answer is 42."}"#)]).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Excalidraw — Untitled", "Dia"));
    let cfg = test_cfg(base, "strong-route", "fast-route");
    let outcome = timeout(
        Duration::from_secs(20),
        harness.run_task("What is the answer?", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(models(&seen), vec!["strong-route"], "canvas vision must stay on the strong model");
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    let run = harness.traces.latest_run().unwrap();
    assert!(
        !run.events.iter().any(|e| e.title.starts_with("Fast first turn")),
        "vision first turn must not log a fast-first route"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_fast_first_turn_keeps_first_turn_on_the_strong_model() {
    let (base, seen, server) = spawn_model_server(vec![chat_text(r#"{"done":"The answer is 42."}"#)]).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Notes — Scratch", "Notes"));
    let mut cfg = test_cfg(base, "strong-route", "fast-route");
    cfg.fast_first_turn = false;
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("What is the answer?", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(models(&seen), vec!["strong-route"], "toggle off must keep the configured model");
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    let run = harness.traces.latest_run().unwrap();
    assert!(!run.events.iter().any(|e| e.title.starts_with("Fast first turn")));
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_fast_first_turn_escalates_next_turn_to_the_strong_model() {
    let responses = vec![
        // Zero observed effect on relative_move(0,0), so the same-response done is rejected.
        chat_text(
            r#"{"steps":[{"tool":"relative_move","args":{"dx":0,"dy":0}},{"tool":"done","args":{"summary":"Moved the pointer."}}]}"#,
        ),
        chat_text(r#"{"done":"Nothing moved; the task is unchanged."}"#),
    ];
    let (base, seen, server) = spawn_model_server(responses).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Notes — Scratch", "Notes"));
    let cfg = test_cfg(base, "strong-route", "fast-route");
    let outcome = timeout(
        Duration::from_secs(20),
        harness.run_task("Move the pointer to the corner", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(
        models(&seen),
        vec!["fast-route", "strong-route"],
        "a rejected fast turn must escalate the next turn to the configured strong model"
    );
    assert!(
        seen[1].1.contains("produced NO observed local effect"),
        "recovery prompt was: {}",
        seen[1].1
    );
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Nothing moved; the task is unchanged.");
    assert_eq!(harness.status().output_text, "Nothing moved; the task is unchanged.");
    let run = harness.traces.latest_run().unwrap();
    let titles: Vec<&str> = run.events.iter().map(|e| e.title.as_str()).collect();
    assert!(titles.iter().any(|t| t.starts_with("Fast first turn → fast-route")), "{titles:?}");
    assert!(titles.contains(&"Fast turn escalation"), "{titles:?}");
    assert!(
        titles.iter().any(|t| t.starts_with("Strong route after fast failure → strong-route")),
        "{titles:?}"
    );
    let call_models: Vec<_> = run
        .metrics
        .model_call_metrics
        .iter()
        .map(|c| c.model.as_str())
        .collect();
    assert_eq!(call_models, vec!["fast-route", "strong-route"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn parse_failure_on_fast_first_turn_escalates_next_turn_to_the_strong_model() {
    let responses = vec![
        chat_text("not valid json"),
        chat_text(r#"{"done":"The answer is 42."}"#),
    ];
    let (base, seen, server) = spawn_model_server(responses).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Notes — Scratch", "Notes"));
    let cfg = test_cfg(base, "strong-route", "fast-route");
    let outcome = timeout(
        Duration::from_secs(20),
        harness.run_task("What is the answer?", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(
        models(&seen),
        vec!["fast-route", "strong-route"],
        "a parse failure on the fast turn must escalate the next turn to the configured strong model"
    );
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "The answer is 42.");
    assert_eq!(harness.status().output_text, "The answer is 42.");
}

#[tokio::test(flavor = "multi_thread")]
async fn routine_fast_turns_resume_after_the_strong_recovery_turn() {
    let responses = vec![
        chat_text(
            r#"{"steps":[{"tool":"relative_move","args":{"dx":0,"dy":0}},{"tool":"done","args":{"summary":"Moved the pointer."}}]}"#,
        ),
        chat_text(r#"{"steps":[{"tool":"clear_annotations","args":{}}]}"#),
        chat_text(r#"{"done":"Cleared the annotations."}"#),
    ];
    let (base, seen, server) = spawn_model_server(responses).await;
    let harness = harness_with_snapshot(text_dom_snapshot("Notes — Scratch", "Notes"));
    let cfg = test_cfg(base, "strong-route", "fast-route");
    let outcome = timeout(
        Duration::from_secs(25),
        harness.run_task("Clear the annotations on screen", cfg, None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let seen = seen.lock().await;
    assert_eq!(
        models(&seen),
        vec!["fast-route", "strong-route", "fast-route"],
        "the strong recovery turn makes progress, then routine fast routing resumes"
    );
    drop(seen);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Cleared the annotations.");
    let run = harness.traces.latest_run().unwrap();
    let titles: Vec<&str> = run.events.iter().map(|e| e.title.as_str()).collect();
    assert!(titles.iter().any(|t| t.starts_with("Fast first turn → fast-route")), "{titles:?}");
    assert!(titles.iter().any(|t| t.starts_with("Strong route after fast failure → strong-route")), "{titles:?}");
    assert!(titles.iter().any(|t| t.starts_with("Fast step route → fast-route")), "{titles:?}");
    let call_models: Vec<_> = run
        .metrics
        .model_call_metrics
        .iter()
        .map(|c| c.model.as_str())
        .collect();
    assert_eq!(call_models, vec!["fast-route", "strong-route", "fast-route"]);
}
