//! The notch shows the streamed reply while a task runs, unless both the notch and
//! on-screen answers are hidden. The model endpoint runs on loopback.
use rashy_agent::{AgentHarness, LiveStatus, ToolExecutor};
use rashy_core::{AppConfig, ProviderKind, SteeringHub, TraceStore};
use rashy_cursor::AppCatalog;
use rashy_providers::ProviderEngine;
use rashy_uia::UiaEngine;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::time::timeout;

const PARTIAL_JSON: &str = r#"{"thought":"Writing reply","done":"The reply is "#;
const PARTIAL_DRAFT: &str = "The reply is ";
const FINAL_TAIL: &str = r#"ready."}"#;
const FINAL_REPLY: &str = "The reply is ready.";

fn sse_chunk(delta: &str) -> String {
    let payload = json!({
        "id": "chatcmpl-notch-draft",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": delta}, "finish_reason": null}]
    });
    format!("data: {}\n\n", payload)
}

async fn run_with_streamed_reply(
    answers_on_screen: bool,
    hide_notch: bool,
) -> (LiveStatus, LiveStatus, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let release = Arc::new(Notify::new());
    let release_srv = Arc::clone(&release);
    let server = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(sock);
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
        let mut sock = reader.into_inner();
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        sock.write_all(headers.as_bytes()).await.unwrap();
        sock.write_all(sse_chunk(PARTIAL_JSON).as_bytes()).await.unwrap();
        sock.flush().await.unwrap();
        release_srv.notified().await;
        sock.write_all(sse_chunk(FINAL_TAIL).as_bytes()).await.unwrap();
        sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        sock.flush().await.unwrap();
    });

    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.model = "notch-draft-test".into();
    cfg.byok.openai_base_url = format!("http://{addr}");
    cfg.byok.openai_api_key = "test".into();
    cfg.animate_cursor = false;
    cfg.network_health_monitoring = false;
    cfg.answers_on_screen = answers_on_screen;
    cfg.hide_notch = hide_notch;

    let harness = AgentHarness::new(
        ProviderEngine::new(),
        ToolExecutor::new(UiaEngine::start().unwrap(), None, AppCatalog::new_indexed()),
        TraceStore::new(),
        SteeringHub::new(),
    );
    let runner = harness.clone();
    let run_cfg = cfg.clone();
    let run = tokio::spawn(async move { runner.run_task("Just tell me the reply", run_cfg, Some(-1)).await });

    // The thought is published by the same streamed delta that feeds the draft.
    let mid = timeout(Duration::from_secs(10), async {
        loop {
            let live = harness.status();
            if live.thinking_text == "Writing reply" {
                break live;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("streamed chunk never reached live status");
    assert!(mid.running, "the task must still be running while the draft is checked");

    release.notify_one();
    let outcome = timeout(Duration::from_secs(10), run)
        .await
        .expect("run timed out")
        .expect("run task panicked")
        .expect("run returned an error");
    server.await.unwrap();
    (mid, harness.status(), outcome.summary)
}

#[tokio::test(flavor = "multi_thread")]
async fn streamed_answer_fills_the_notch_draft_with_screen_answers_off() {
    let (mid, after, summary) = run_with_streamed_reply(false, false).await;
    assert_eq!(mid.draft_text, PARTIAL_DRAFT);
    assert!(mid.output_text.is_empty(), "final reply must not be published mid-run");
    assert_eq!(summary, FINAL_REPLY);
    assert!(!after.running);
    assert_eq!(after.output_text, FINAL_REPLY);
    assert!(after.draft_text.is_empty(), "stale draft after completion: {:?}", after.draft_text);
    assert!(after.output_updated_at.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_notch_with_screen_answers_off_never_writes_a_draft() {
    let (mid, after, summary) = run_with_streamed_reply(false, true).await;
    assert!(mid.draft_text.is_empty(), "no reply surface is visible: {:?}", mid.draft_text);
    assert_eq!(summary, FINAL_REPLY);
    assert!(!after.running);
    assert_eq!(after.output_text, FINAL_REPLY);
    assert!(after.draft_text.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn on_screen_answers_keep_streaming_their_draft() {
    let (mid, after, summary) = run_with_streamed_reply(true, true).await;
    if cfg!(target_os = "macos") {
        assert_eq!(mid.draft_text, PARTIAL_DRAFT);
    } else {
        assert!(mid.draft_text.is_empty());
    }
    assert_eq!(summary, FINAL_REPLY);
    assert!(!after.running);
    assert_eq!(after.output_text, FINAL_REPLY);
    assert!(after.draft_text.is_empty(), "stale draft after completion: {:?}", after.draft_text);
}
