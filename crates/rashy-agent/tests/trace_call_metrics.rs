//! Per-model-call trace metrics (model_ms / ttft_ms / tool_ms / settle_ms) are recorded by
//! the harness and rendered in the trace markdown. The model endpoint runs on loopback and
//! the executed action is a side-effect-free wait.
use rashy_agent::{AgentHarness, ToolExecutor};
use rashy_core::{AppConfig, ProviderKind, ReasoningEffort, SteeringHub, TraceStore};
use rashy_cursor::AppCatalog;
use rashy_providers::ProviderEngine;
use rashy_uia::UiaEngine;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio::time::timeout;

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Redirects `HOME` (and Windows config env vars) to a unique temp dir for this test process so
/// TraceStore's `latest-trace.md` write and MemoryStore land there instead of the user's
/// `~/Library/Application Support/Rashy-Computer/`.
struct TempHome {
    path: std::path::PathBuf,
    old_home: Option<std::ffi::OsString>,
    #[cfg(windows)]
    old_appdata: Option<std::ffi::OsString>,
    #[cfg(windows)]
    old_userprofile: Option<std::ffi::OsString>,
}

impl TempHome {
    fn new() -> Self {
        let unique = format!(
            "rashy-trace-call-metrics-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&path).expect("create temp home");
        let old_home = std::env::var_os("HOME");
        #[cfg(windows)]
        let old_appdata = std::env::var_os("APPDATA");
        #[cfg(windows)]
        let old_userprofile = std::env::var_os("USERPROFILE");
        // SAFETY: the test holds ENV_LOCK for its whole run and this integration-test binary
        // contains only this test; the parked runtime threads do not read these vars.
        unsafe {
            std::env::set_var("HOME", &path);
        }
        #[cfg(windows)]
        unsafe {
            std::env::set_var("APPDATA", &path);
            std::env::set_var("USERPROFILE", &path);
        }
        Self {
            path,
            old_home,
            #[cfg(windows)]
            old_appdata,
            #[cfg(windows)]
            old_userprofile,
        }
    }

    fn trace_log_path(&self) -> std::path::PathBuf {
        #[cfg(windows)]
        let dir = self.path.join("Rashy-Computer").join("logs");
        #[cfg(not(windows))]
        let dir = self
            .path
            .join("Library")
            .join("Application Support")
            .join("Rashy-Computer")
            .join("logs");
        dir.join("latest-trace.md")
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        // SAFETY: same single-test ENV_LOCK serialization as TempHome::new.
        unsafe {
            match &self.old_home {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
        }
        #[cfg(windows)]
        unsafe {
            match &self.old_appdata {
                Some(v) => std::env::set_var("APPDATA", v),
                None => std::env::remove_var("APPDATA"),
            }
            match &self.old_userprofile {
                Some(v) => std::env::set_var("USERPROFILE", v),
                None => std::env::remove_var("USERPROFILE"),
            }
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

async fn read_request(reader: &mut BufReader<tokio::net::TcpStream>) -> Value {
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.unwrap() == 0 {
            break;
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length];
    if length > 0 {
        reader.read_exact(&mut body).await.unwrap();
    }
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn sse_chunk(delta: &str) -> String {
    let payload = json!({
        "id": "chatcmpl-call-metrics",
        "object": "chat.completion.chunk",
        "choices": [{
            "index": 0,
            "delta": { "content": delta },
            "finish_reason": null
        }]
    });
    format!("data: {}\n\n", payload)
}

fn test_cfg(base_url: String) -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.model = "metrics-test".into();
    cfg.reasoning_effort = ReasoningEffort::Low;
    cfg.byok.openai_base_url = base_url;
    cfg.byok.openai_api_key = "test".into();
    cfg.animate_cursor = false;
    cfg.network_health_monitoring = false;
    cfg.streaming_execution = true;
    cfg
}

fn test_harness() -> AgentHarness {
    AgentHarness::new(
        ProviderEngine::new(),
        ToolExecutor::new(UiaEngine::start().unwrap(), None, AppCatalog::new_indexed()),
        TraceStore::new(),
        SteeringHub::new(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn streaming_turn_records_per_call_model_ttft_and_tool_timing() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_home = TempHome::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let prompts_srv = Arc::clone(&prompts);
    let server = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(sock);
        let body = read_request(&mut reader).await;
        prompts_srv.lock().await.push(body);
        let mut sock = reader.into_inner();
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        sock.write_all(headers.as_bytes()).await.unwrap();
        sock.flush().await.unwrap();

        tokio::time::sleep(Duration::from_millis(35)).await;
        let part1 = sse_chunk(r#"{"steps":[{"tool":"wait","args":{"ms":80}},"#);
        sock.write_all(part1.as_bytes()).await.unwrap();
        sock.flush().await.unwrap();

        tokio::time::sleep(Duration::from_millis(25)).await;
        let part2 = sse_chunk(r#"{"tool":"done","args":{"summary":"Waited."}}]}"#);
        sock.write_all(part2.as_bytes()).await.unwrap();
        sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        sock.flush().await.unwrap();
    });

    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("Wait a moment", test_cfg(format!("http://{addr}")), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    assert_eq!(prompts.lock().await.len(), 1, "single response completes in one call");
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Waited.");

    let run = harness.traces.latest_run().expect("trace recorded");
    assert_eq!(run.metrics.model_calls, 1);
    assert_eq!(run.metrics.model_call_metrics.len(), 1, "one per-call metric row");
    let call = &run.metrics.model_call_metrics[0];
    assert_eq!(call.call, 1);
    assert_eq!(call.model, "metrics-test");
    assert_eq!(call.effort, "low");
    let model_ms = call.model_ms.expect("model_ms recorded");
    let ttft_ms = call.ttft_ms.expect("ttft_ms recorded from streaming deltas");
    assert!(model_ms >= 40, "model call should span both streamed chunks: {model_ms}ms");
    assert!(ttft_ms >= 20, "ttft should wait for the first delayed chunk: {ttft_ms}ms");
    assert!(ttft_ms <= model_ms, "ttft {ttft_ms}ms must not exceed model_ms {model_ms}ms");
    assert!(call.tool_ms >= 65, "wait(80ms) action should be attributed to the call: {}ms", call.tool_ms);
    assert_eq!(call.settle_ms, 0, "wait(80ms) before done skips post-action observation");
    assert!(run.metrics.execution_ms.unwrap_or(0) >= 65);

    let md = run.to_markdown();
    assert!(md.contains("| Call | Model | model_ms | ttft_ms | tool_ms | settle_ms |"), "{md}");
    assert!(md.contains("| 1 | metrics-test (low) |"), "{md}");
    assert!(md.contains("model="), "{md}");
    assert!(md.contains("ttft="), "{md}");
    assert!(md.contains("tool="), "{md}");
    assert!(md.contains(&format!("model={model_ms}ms")), "{md}");
    assert!(md.contains(&format!("ttft={ttft_ms}ms")), "{md}");

    let persisted = std::fs::read_to_string(temp_home.trace_log_path())
        .expect("latest-trace.md should be written under the temp home");
    assert!(
        persisted.contains("| Call | Model | model_ms | ttft_ms | tool_ms | settle_ms |"),
        "{persisted}"
    );
    assert!(persisted.contains("| 1 | metrics-test (low) |"), "{persisted}");
    assert!(persisted.contains(&format!("model={model_ms}ms")), "{persisted}");
}
