//! Single-response completion: when one model response carries actions AND `done`, the
//! harness executes the actions, verifies the local effect, and finishes immediately with
//! that done text — no second model call — while an uneffective action loops for recovery.
//! The model endpoint runs on loopback; all executed tools are side-effect free
//! (`clear_annotations` with no overlay, `relative_move` by zero pixels).
use rashy_agent::{AgentHarness, ToolExecutor};
use rashy_core::{AppConfig, ProviderKind, SteeringHub, TraceStore};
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

/// Serves `responses` (raw OpenAI chat-completion JSON bodies) in order and records every
/// request prompt. Returns the recorded prompts plus the loopback base URL.
async fn spawn_scripted_server(
    responses: Vec<Value>,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let prompts_srv = Arc::clone(&prompts);
    let handle = tokio::spawn(async move {
        for response in responses {
            let (sock, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(sock);
            let body = read_request(&mut reader).await;
            let prompt = last_prompt(&body);
            prompts_srv.lock().await.push(prompt);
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
    (format!("http://{addr}"), prompts, handle)
}

fn test_cfg(base_url: String) -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.model = "completion-test".into();
    cfg.byok.openai_base_url = base_url;
    cfg.byok.openai_api_key = "test".into();
    cfg.animate_cursor = false;
    cfg.network_health_monitoring = false;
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

fn chat_text(text: &str) -> Value {
    json!({"choices":[{"message":{"content":text}}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn action_plus_done_finishes_in_one_model_call_and_publishes_the_reply() {
    let response = chat_text(
        r#"{"thought":"Clearing highlights","steps":[{"tool":"clear_annotations","args":{}},{"tool":"done","args":{"summary":"Cleared the highlights."}}]}"#,
    );
    let (base, prompts, server) = spawn_scripted_server(vec![response]).await;
    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("Clear the highlights on screen", test_cfg(base), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    assert_eq!(prompts.lock().await.len(), 1, "must finish without a second model call");
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Cleared the highlights.");
    let live = harness.status();
    assert!(!live.running);
    assert_eq!(live.output_text, "Cleared the highlights.");
    assert!(live.draft_text.is_empty());
    assert!(live.output_updated_at.is_some());
    assert!(!live.output_quiet, "non-quiet done must surface in the notch");
    let run = harness.traces.latest_run().unwrap();
    assert!(
        run.events.iter().any(|e| e.title == "Tool: clear_annotations"),
        "the action must actually execute"
    );
    assert!(
        run.events.iter().any(|e| e.title == "Done" && e.content == "Cleared the highlights."),
        "RunCompleted should carry the same-response done text"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn native_action_and_done_tool_calls_finish_in_one_call() {
    let response = json!({"choices":[{"message":{"content":null,"tool_calls":[
        {"id":"c1","type":"function","function":{"name":"clear_annotations","arguments":"{}"}},
        {"id":"c2","type":"function","function":{"name":"done","arguments":"{\"summary\":\"Cleared via native calls.\"}"}}
    ]}}]});
    let (base, prompts, server) = spawn_scripted_server(vec![response]).await;
    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("Clear the highlights on screen", test_cfg(base), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    assert_eq!(prompts.lock().await.len(), 1);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Cleared via native calls.");
    assert_eq!(harness.status().output_text, "Cleared via native calls.");
}

#[tokio::test(flavor = "multi_thread")]
async fn top_level_done_beside_steps_finishes_in_one_call() {
    let response = chat_text(
        r#"{"thought":"Clearing highlights","steps":[{"tool":"clear_annotations","args":{}}],"done":"Cleared in one response."}"#,
    );
    let (base, prompts, server) = spawn_scripted_server(vec![response]).await;
    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(15),
        harness.run_task("Clear the highlights on screen", test_cfg(base), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    assert_eq!(prompts.lock().await.len(), 1);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Cleared in one response.");
    assert_eq!(harness.status().output_text, "Cleared in one response.");
}

#[tokio::test(flavor = "multi_thread")]
async fn uneffective_action_before_done_loops_for_recovery_then_finishes() {
    let responses = vec![
        // relative_move by (0,0) is a harmless mutating action that produces no observed effect,
        // so the same-response `done` must NOT finish the task.
        chat_text(
            r#"{"steps":[{"tool":"relative_move","args":{"dx":0,"dy":0}},{"tool":"done","args":{"summary":"Moved the pointer.","quiet":true}}]}"#,
        ),
        chat_text(r#"{"done":"Nothing moved; the task is unchanged."}"#),
    ];
    let (base, prompts, server) = spawn_scripted_server(responses).await;
    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(20),
        harness.run_task("Move the pointer to the corner", test_cfg(base), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    let prompts = prompts.lock().await;
    assert_eq!(prompts.len(), 2, "uneffective action+done must trigger one recovery turn");
    assert!(
        prompts[1].contains("produced NO observed local effect"),
        "recovery prompt was: {}",
        prompts[1]
    );
    drop(prompts);
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Nothing moved; the task is unchanged.");
    assert_eq!(harness.status().output_text, "Nothing moved; the task is unchanged.");
    let run = harness.traces.latest_run().unwrap();
    assert!(
        run.events.iter().any(|e| e.title == "Rejected done after uneffective action"),
        "trace must record the rejected false done"
    );
    assert!(
        !run.events.iter().any(|e| e.content == "Moved the pointer."),
        "the uneffective done text must never be published as the completed result"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_action_before_done_also_recovers_in_a_new_model_turn() {
    let responses = vec![
        chat_text(
            r#"{"steps":[{"tool":"click","args":{"id":"e999999"}},{"tool":"done","args":{"summary":"Clicked the button."}}]}"#,
        ),
        chat_text(r#"{"done":"Could not click the button; the target is missing."}"#),
    ];
    let (base, prompts, server) = spawn_scripted_server(responses).await;
    let harness = test_harness();
    let outcome = timeout(
        Duration::from_secs(20),
        harness.run_task("Click the button", test_cfg(base), None),
    )
    .await
    .expect("run timed out")
    .expect("run failed");
    server.await.unwrap();

    assert_eq!(prompts.lock().await.len(), 2, "failed action must not be completed by its done");
    assert!(outcome.success, "{}", outcome.summary);
    assert_eq!(outcome.summary, "Could not click the button; the target is missing.");
    assert_eq!(harness.status().output_text, "Could not click the button; the target is missing.");
}
