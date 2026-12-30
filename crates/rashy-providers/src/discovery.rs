use crate::types::{ModelInfo, ProviderStatus};
use rashy_core::{AppConfig, ByokConfig, ProviderKind};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

/// Returns a clean environment for spawning vendor CLIs so we NEVER touch T3 Code's live userdata
/// or inherit stale Antigravity/SSH env vars.
pub fn clean_provider_env() -> HashMap<String, String> {
    let mut env: HashMap<String, String> = std::env::vars()
        .filter(|(k, _)| {
            let u = k.to_ascii_uppercase();
            !(u == "GEMINI_HOME"
                || u.starts_with("AGY_ACP_")
                || u.starts_with("AGY_CLI_FORCE")
                || u.starts_with("ANTIGRAVITY_")
                || u == "SSH_CONNECTION"
                || u == "BROWSER"
                || u == "ELECTRON_RUN_AS_NODE")
        })
        .collect();
    // Apps opened from Finder get a bare PATH, but npm launchers must find `node`.
    #[cfg(not(windows))]
    if let Ok(path) = std::env::join_paths(search_dirs()) {
        env.insert("PATH".into(), path.to_string_lossy().into_owned());
    }
    env.insert("NO_COLOR".into(), "1".into());
    env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());
    // Do NOT inject OPENCODE_CONFIG_CONTENT={"permission":{"*":"deny"}} — OpenCode flags
    // that override as headless API abuse and returns false `provider.free-limit` errors;
    // WarmAcpClient already rejects `session/request_permission` cleanly over JSON-RPC.
    env.remove("OPENCODE_CONFIG_CONTENT");
    env
}

/// Profile names are display-only. A generated UUID selects the same private
/// CLI directory for sign-in, model discovery, account status, and inference.
pub fn account_env(kind: &ProviderKind, id: Option<uuid::Uuid>) -> anyhow::Result<HashMap<String, String>> {
    let mut env = clean_provider_env();
    let Some(id) = id else { return Ok(env) };
    let var = match kind {
        ProviderKind::Codex => "CODEX_HOME",
        ProviderKind::Claude => "CLAUDE_CONFIG_DIR",
        ProviderKind::Antigravity => "GEMINI_HOME",
        _ => anyhow::bail!("This CLI does not support separate account directories"),
    };
    let dir = rashy_core::AppConfig::config_path().with_file_name("accounts")
        .join(kind.id()).join(id.to_string());
    std::fs::create_dir_all(&dir)?;
    env.retain(|name, _| ![var, "OPENAI_API_KEY", "CODEX_API_KEY", "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "GOOGLE_API_KEY", "GEMINI_API_KEY"]
        .iter().any(|key| name.eq_ignore_ascii_case(key)));
    env.insert(var.into(), dir.to_string_lossy().into_owned());
    if matches!(kind, ProviderKind::Antigravity) {
        env.insert("AGY_ACP_FORCE_FILE_STORAGE".into(), "1".into());
        env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into());
    }
    Ok(env)
}

pub fn command_for_provider(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Antigravity => "agy",
        ProviderKind::Codex => "codex",
        ProviderKind::Claude => "claude",
        ProviderKind::Cursor => "cursor-agent",
        ProviderKind::OpenCode => "opencode",
        ProviderKind::Grok => "grok",
        ProviderKind::Kiro => "kiro-cli",
        ProviderKind::Pi => "pi",
        ProviderKind::OpenAiByok => "http",
        ProviderKind::AnthropicByok => "http",
        ProviderKind::GeminiByok => "http",
    }
}

pub fn login_command_for_provider(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Antigravity => "agy login",
        ProviderKind::Codex => "codex login",
        ProviderKind::Claude => "claude auth login",
        ProviderKind::Cursor => "cursor-agent login",
        ProviderKind::OpenCode => "opencode auth login",
        ProviderKind::Grok => "grok login",
        ProviderKind::Kiro => "kiro-cli login",
        ProviderKind::Pi => "pi login",
        ProviderKind::OpenAiByok => "Set OpenAI API key in Settings",
        ProviderKind::AnthropicByok => "Set Anthropic API key in Settings",
        ProviderKind::GeminiByok => "Set Gemini API key in Settings",
    }
}

pub fn protocol_for_provider(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Antigravity
        | ProviderKind::Cursor
        | ProviderKind::Kiro
        | ProviderKind::OpenCode => "acp",
        ProviderKind::Codex => "codex app-server",
        ProviderKind::Claude => "claude stream-json",
        ProviderKind::Grok => "grok-session",
        ProviderKind::Pi => "pi-cli",
        ProviderKind::OpenAiByok | ProviderKind::AnthropicByok | ProviderKind::GeminiByok => {
            "byok-http-sse"
        }
    }
}

pub fn fallback_models(kind: &ProviderKind) -> Vec<ModelInfo> {
    let effort_4 = || vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()];
    let effort_3 = || vec!["low".into(), "medium".into(), "high".into()];
    let effort_none = || Vec::<String>::new();

    match kind {
        ProviderKind::Antigravity => vec![
            ModelInfo { id: "gemini-helium".into(), name: "Gemini Helium".into(), description: "Fast default".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gemini-4-neon".into(), name: "Gemini Neon".into(), description: "Balanced reasoning".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gemini-4-carbon".into(), name: "Gemini Carbon".into(), description: "Deep reasoning".into(), supported_efforts: effort_3() },
            ModelInfo { id: "gemini-4-hydrogen".into(), name: "Gemini Hydrogen".into(), description: "Lightweight".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gemini-pro-orchestrator-neon".into(), name: "Orchestrator (Neon)".into(), description: "Multi-step orchestrator".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gemini-pro-orchestrator".into(), name: "Orchestrator (Carbon)".into(), description: "Multi-step orchestrator".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-sonnet-5-6".into(), name: "Claude Sonnet 5.6".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-opus-5-6".into(), name: "Claude Opus 5.6".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-sonnet-5-5".into(), name: "Claude Sonnet 5.5".into(), description: "".into(), supported_efforts: effort_3() },
            ModelInfo { id: "claude-opus-5-5".into(), name: "Claude Opus 5.5".into(), description: "".into(), supported_efforts: effort_3() },
        ],
        ProviderKind::Codex => vec![
            ModelInfo { id: "gpt-6.3-astra".into(), name: "GPT-6.3-Astra".into(), description: "Latest Codex flagship".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6.2-astra".into(), name: "GPT-6.2-Astra".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6.2-sol".into(), name: "GPT-6.2-Sol".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6.1-terra".into(), name: "GPT-6.1 Terra".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6.1-sol".into(), name: "GPT-6.1-Sol".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6-astra".into(), name: "GPT-6-Astra".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6-sol".into(), name: "GPT-6-Sol".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-6-luna".into(), name: "GPT-6-Luna".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "gpt-5.6-luna".into(), name: "GPT-5.6-Luna".into(), description: "".into(), supported_efforts: effort_4() },
        ],
        ProviderKind::Claude => vec![
            ModelInfo { id: "claude-opus-5-6".into(), name: "Claude Opus 5.6".into(), description: "Flagship reasoning".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-sonnet-5-6".into(), name: "Claude Sonnet 5.6".into(), description: "Fast balanced flagship".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-fable-5-2".into(), name: "Claude Fable 5.2".into(), description: "Deep synthesis & agents".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-haiku-5-5".into(), name: "Claude Haiku 5.5".into(), description: "Ultra-fast low latency".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-opus-5-5".into(), name: "Claude Opus 5.5".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-sonnet-5-5".into(), name: "Claude Sonnet 5.5".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-fable-5-1".into(), name: "Claude Fable 5.1".into(), description: "".into(), supported_efforts: effort_4() },
            ModelInfo { id: "claude-sonnet-4-6".into(), name: "Claude Sonnet 4.6".into(), description: "".into(), supported_efforts: effort_3() },
        ],
        ProviderKind::Cursor => vec![
            ModelInfo { id: "auto".into(), name: "Auto".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "sonnet-4.5".into(), name: "Sonnet 4.5".into(), description: "".into(), supported_efforts: effort_none() },
        ],
        ProviderKind::OpenCode => {
            let mut models: Vec<ModelInfo> = read_opencode_preferred_models()
                .into_iter()
                .take(8)
                .map(|id| ModelInfo {
                    name: id.clone(),
                    id,
                    description: "Recent OpenCode model".into(),
                    supported_efforts: effort_none(),
                })
                .collect();
            for (id, name) in [
                ("opencode/deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash Free"),
                ("opencode-go/deepseek-v4.1-flash", "DeepSeek V4.1 Flash (Go)"),
                ("opencode-go/deepseek-v4.1-flash-fast", "DeepSeek V4.1 Flash Fast (Go)"),
                ("opencode/big-pickle", "Big Pickle"),
            ] {
                if !models.iter().any(|m| m.id == id) {
                    models.push(ModelInfo {
                        id: id.into(),
                        name: name.into(),
                        description: "".into(),
                        supported_efforts: vec!["low".into(), "high".into()],
                    });
                }
            }
            models
        }
        ProviderKind::Grok => vec![
            ModelInfo { id: "grok-4.7".into(), name: "Grok 4.7".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "grok-4.6".into(), name: "Grok 4.6".into(), description: "".into(), supported_efforts: effort_none() },
        ],
        ProviderKind::Kiro => vec![
            ModelInfo { id: "auto".into(), name: "Auto".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-haiku-4.5".into(), name: "Claude Haiku 4.5".into(), description: "".into(), supported_efforts: effort_none() },
        ],
        ProviderKind::Pi => vec![
            ModelInfo { id: "default".into(), name: "Default".into(), description: "".into(), supported_efforts: effort_3() },
        ],
        ProviderKind::OpenAiByok => vec![
            ModelInfo { id: "gpt-5.4-mini".into(), name: "GPT-5.4 Mini".into(), description: "Fast multimodal".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gpt-5.4".into(), name: "GPT-5.4".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gpt-4.1-mini".into(), name: "GPT-4.1 Mini".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gpt-4.1".into(), name: "GPT-4.1".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gpt-4o-mini".into(), name: "GPT-4o Mini".into(), description: "".into(), supported_efforts: effort_none() },
        ],
        ProviderKind::AnthropicByok => vec![
            ModelInfo { id: "claude-opus-5-6".into(), name: "Claude Opus 5.6".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-sonnet-5-6".into(), name: "Claude Sonnet 5.6".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-fable-5-2".into(), name: "Claude Fable 5.2".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-haiku-5-5".into(), name: "Claude Haiku 5.5".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-opus-5-5".into(), name: "Claude Opus 5.5".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-sonnet-5-5".into(), name: "Claude Sonnet 5.5".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "claude-sonnet-4-6".into(), name: "Claude Sonnet 4.6".into(), description: "".into(), supported_efforts: effort_none() },
        ],
        ProviderKind::GeminiByok => vec![
            ModelInfo { id: "gemini-2.5-flash".into(), name: "Gemini 2.5 Flash".into(), description: "".into(), supported_efforts: effort_none() },
            ModelInfo { id: "gemini-2.5-pro".into(), name: "Gemini 2.5 Pro".into(), description: "".into(), supported_efforts: effort_none() },
        ],
    }
}

/// Timeout for one best-effort BYOK endpoint model probe.
const BYOK_MODELS_TIMEOUT: Duration = Duration::from_secs(6);

/// API key + base URL override for a BYOK provider, when both are configured.
fn byok_endpoint_credentials(kind: &ProviderKind, byok: &ByokConfig) -> Option<(String, String)> {
    let (key, base) = match kind {
        ProviderKind::OpenAiByok => (&byok.openai_api_key, &byok.openai_base_url),
        ProviderKind::AnthropicByok => (&byok.anthropic_api_key, &byok.anthropic_base_url),
        ProviderKind::GeminiByok => (&byok.gemini_api_key, &byok.gemini_base_url),
        _ => return None,
    };
    let key = key.trim();
    let base = base.trim();
    (!key.is_empty() && !base.is_empty()).then(|| (key.to_string(), base.to_string()))
}

pub fn byok_models_url(kind: &ProviderKind, base_url: &str) -> Option<String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    match kind {
        ProviderKind::OpenAiByok => Some(format!("{base}/models")),
        ProviderKind::AnthropicByok => {
            let root = if base.ends_with("/v1") { base.to_string() } else { format!("{base}/v1") };
            Some(format!("{root}/models"))
        }
        ProviderKind::GeminiByok => Some(format!("{base}/v1beta/models")),
        _ => None,
    }
}

fn push_model_id(ids: &mut Vec<String>, kind: &ProviderKind, raw: &str) {
    let id = raw.trim();
    let id = if *kind == ProviderKind::GeminiByok {
        id.strip_prefix("models/").unwrap_or(id)
    } else {
        id
    };
    if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
        ids.push(id.to_string());
    }
}

/// Reads model IDs from an OpenAI/Anthropic `data[].id` list or a Gemini `models[].name` list.
pub fn parse_endpoint_models(kind: &ProviderKind, body: &str) -> Vec<ModelInfo> {
    let Ok(value) = serde_json::from_str::<Value>(body.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = Vec::new();
    match kind {
        ProviderKind::GeminiByok => {
            if let Some(items) = value.get("models").and_then(Value::as_array) {
                for item in items {
                    if let Some(name) = item.get("name").and_then(Value::as_str) {
                        push_model_id(&mut ids, kind, name);
                    }
                }
            }
        }
        _ => {
            let items = value
                .get("data")
                .and_then(Value::as_array)
                .or_else(|| value.as_array());
            if let Some(items) = items {
                for item in items {
                    if let Some(id) = item
                        .get("id")
                        .and_then(Value::as_str)
                        .or_else(|| item.as_str())
                    {
                        push_model_id(&mut ids, kind, id);
                    }
                }
            }
        }
    }
    ids.into_iter()
        .map(|id| ModelInfo {
            name: id.clone(),
            id,
            description: String::new(),
            supported_efforts: Vec::new(),
        })
        .collect()
}

/// Keeps the selected model visible in the picker even if the endpoint no longer lists it.
pub fn merge_endpoint_models(mut models: Vec<ModelInfo>, selected_model: &str) -> Vec<ModelInfo> {
    let selected = selected_model.trim();
    if !selected.is_empty() && !models.iter().any(|m| m.id == selected) {
        models.push(ModelInfo {
            id: selected.to_string(),
            name: selected.to_string(),
            description: String::new(),
            supported_efforts: Vec::new(),
        });
    }
    models
}

/// Best-effort fetch of a BYOK endpoint's own model list. Any failure returns `None`
/// so callers keep the preset fallback models.
pub async fn probe_byok_endpoint_models(
    kind: &ProviderKind,
    byok: &ByokConfig,
    selected_model: &str,
) -> Option<Vec<ModelInfo>> {
    let (key, base) = byok_endpoint_credentials(kind, byok)?;
    let url = byok_models_url(kind, &base)?;
    let http = reqwest::Client::builder()
        .timeout(BYOK_MODELS_TIMEOUT)
        .build()
        .ok()?;
    let request = match kind {
        ProviderKind::OpenAiByok => http.get(&url).bearer_auth(&key),
        ProviderKind::AnthropicByok => http
            .get(&url)
            .header("x-api-key", &key)
            .header("anthropic-version", "2023-06-01"),
        ProviderKind::GeminiByok => http.get(&url).header("x-goog-api-key", &key),
        _ => return None,
    };
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().await.ok()?;
    let models = parse_endpoint_models(kind, &body);
    if models.is_empty() {
        return None;
    }
    let ids: Vec<String> = models.iter().map(|m| m.id.clone()).collect();
    rashy_core::config::remember_endpoint_models(kind, &base, &ids);
    Some(merge_endpoint_models(models, selected_model))
}

fn selected_model_for(cfg: &AppConfig, kind: &ProviderKind) -> String {
    if &cfg.provider == kind {
        cfg.model.clone()
    } else {
        cfg.account(kind)
            .map(|a| a.model.clone())
            .or_else(|| cfg.default_models.get(kind).map(|(model, _)| model.clone()))
            .unwrap_or_default()
    }
}

#[cfg(windows)]
/// npm can leave a shell error message named opencode.exe when postinstall is blocked.
/// Check the actual target before starting even a background model-discovery probe.
fn windows_image(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut dos = [0u8; 64];
    if file.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" { return false; }
    let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    let mut signature = [0u8; 4];
    offset >= 64 && file.seek(SeekFrom::Start(offset.into())).is_ok()
        && file.read_exact(&mut signature).is_ok() && signature == *b"PE\0\0"
}

#[cfg(not(windows))]
fn usable_candidate(_command: &str, path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn usable_candidate(command: &str, path: &Path) -> bool {
    if !path.is_file() { return false; }
    if !command.eq_ignore_ascii_case("opencode") { return true; }
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("exe") || ext.is_empty() { return windows_image(path); }
    let Ok(script) = std::fs::read_to_string(path) else { return false };
    let script = script.to_ascii_lowercase().replace('/', "\\");
    let target = r"node_modules\@opencode\cli\bin\opencode.exe";
    !script.contains(target) || path.parent().is_some_and(|dir| windows_image(&dir.join(target)))
}

#[cfg(windows)]
/// WinGet package that provides a CLI command.
pub fn winget_package(command: &str) -> Option<&'static str> {
    Some(match command {
        "codex" => "OpenAI.Codex",
        "agy" => "Google.AntigravityCLI",
        "claude" => "Anthropic.ClaudeCode",
        "opencode" => "Anomaly.OpenCode",
        _ => return None,
    })
}

#[cfg(windows)]
/// Without symlink rights WinGet creates no alias in `Links`. It adds the package
/// folder to PATH instead, which a running app does not see, and the executable
/// keeps its original name (Codex ships as `codex-x86_64-pc-windows-msvc.exe`).
fn resolve_winget_package(command: &str, packages: &Path) -> Option<PathBuf> {
    let prefix = format!("{}_", winget_package(command)?);
    let names = [
        format!("{command}.exe"),
        format!("{command}-{}-pc-windows-msvc.exe", std::env::consts::ARCH),
    ];
    std::fs::read_dir(packages).ok()?.flatten()
        .filter(|dir| dir.file_name().to_string_lossy().starts_with(&prefix))
        .flat_map(|dir| names.iter().map(move |name| dir.path().join(name)))
        .find(|path| usable_candidate(command, path))
}

/// `PATH`, then well-known per-user install folders.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    for dir in install_dirs() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

#[cfg(windows)]
fn install_dirs() -> Vec<PathBuf> {
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let userprofile = std::env::var("USERPROFILE").unwrap_or_default();

    vec![
        PathBuf::from(&local_app).join(r"Microsoft\WinGet\Links"),
        PathBuf::from(&local_app).join(r"Microsoft\WindowsApps"),
        PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"WinGet\Links"),
        PathBuf::from(&local_app).join("agy").join("bin"),
        PathBuf::from(&appdata).join("npm"),
        PathBuf::from(&userprofile).join(".grok").join("bin"),
        PathBuf::from(&userprofile).join(".local").join("bin"),
    ]
}

#[cfg(not(windows))]
fn install_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    let Some(home) = rashy_core::paths::home_dir() else { return dirs };
    dirs.extend(
        [".gemini/bin", ".local/bin", ".grok/bin", ".opencode/bin", ".bun/bin", ".volta/bin", ".npm-global/bin"]
            .map(|dir| home.join(dir)),
    );
    let nvm = std::fs::read_dir(home.join(".nvm/versions/node"));
    dirs.extend(nvm.into_iter().flatten().flatten().map(|node| node.path().join("bin")));
    dirs
}

pub fn resolve_executable(command: &str) -> Option<PathBuf> {
    if command == "http" {
        return None;
    }
    #[cfg(windows)]
    let exts = [".exe", ".EXE", ".cmd", ".CMD", ".bat", ".BAT", ""];
    #[cfg(not(windows))]
    let exts = [""];

    for dir in search_dirs() {
        for ext in exts {
            let candidate = dir.join(format!("{}{}", command, ext));
            if usable_candidate(command, &candidate) {
                return Some(candidate);
            }
        }
    }

    // WinGet portable packages installed without an alias
    #[cfg(windows)]
    return [("LOCALAPPDATA", r"Microsoft\WinGet\Packages"), ("ProgramFiles", r"WinGet\Packages")]
        .into_iter()
        .find_map(|(root, packages)| {
            let root = PathBuf::from(std::env::var_os(root).unwrap_or_default());
            resolve_winget_package(command, &root.join(packages))
        });
    #[cfg(not(windows))]
    None
}

pub async fn signed_in(kind: &ProviderKind, path: &Path, id: Option<uuid::Uuid>) -> Option<bool> {
    login_info(kind,path,id).await.map(|v| v.0)
}

pub async fn login_info(kind: &ProviderKind, path: &Path, id: Option<uuid::Uuid>) -> Option<(bool,Option<String>)> {
    let args: &[&str] = match kind {
        ProviderKind::Antigravity => &["login", "--status"],
        ProviderKind::Codex => &["login", "status"],
        ProviderKind::Claude => &["auth", "status"],
        _ => return None,
    };
    let mut cmd = spawn_cli_command(path, args);
    cmd.current_dir(std::env::temp_dir()).env_clear().envs(account_env(kind, id).ok()?)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = tokio::time::timeout(Duration::from_secs(6), cmd.output()).await.ok()?.ok()?;
    match out.status.code() {
        Some(0) => {
            let email = if *kind == ProviderKind::Antigravity {
                [&out.stdout,&out.stderr].into_iter().find_map(|bytes| {
                    let text = String::from_utf8_lossy(bytes);
                    let email = text.lines().find_map(|l| l.trim().strip_prefix("Signed in as "))?.split_whitespace().next()?;
                    (email.contains('@') && email.len() <= 254 && !email.chars().any(char::is_control)).then(||email.to_owned())
                })
            } else {None};
            Some((true,email))
        }
        Some(1) => Some((false,None)),
        _ => None,
    }
}

pub async fn discover_provider(kind: ProviderKind, live_discover: bool) -> ProviderStatus {
    let cfg = AppConfig::load();
    discover_provider_with_config(kind, live_discover, &cfg).await
}

pub async fn discover_provider_with_config(
    kind: ProviderKind,
    live_discover: bool,
    cfg: &AppConfig,
) -> ProviderStatus {
    let id = cfg.account_id(&kind);
    discover_account(kind, live_discover, id, cfg).await
}

async fn discover_account(
    kind: ProviderKind,
    live_discover: bool,
    id: Option<uuid::Uuid>,
    cfg: &AppConfig,
) -> ProviderStatus {
    let command = command_for_provider(&kind);
    let exe = resolve_executable(command);
    let installed = kind.is_byok() || exe.is_some();
    let login = match &exe {
        Some(path) => login_info(&kind, path, id).await,
        None => None,
    };

    let signed_in = login.as_ref().map(|v|v.0);
    let (supports_effort, effort_levels) = match kind {
        ProviderKind::Antigravity => (true, vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]),
        ProviderKind::Codex => (true, vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]),
        ProviderKind::Claude => (true, vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]),
        ProviderKind::Grok => (true, vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]),
        ProviderKind::OpenCode | ProviderKind::Pi => (true, vec!["low".into(), "medium".into(), "high".into()]),
        ProviderKind::OpenAiByok | ProviderKind::GeminiByok => (true, vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]),
        _ => (false, vec![]),
    };
    let supports_vision = !matches!(kind, ProviderKind::Grok | ProviderKind::Kiro | ProviderKind::Pi);

    let mut models = fallback_models(&kind);
    let mut source = "presets".to_string();

    if kind.is_byok() {
        if live_discover {
            let selected = selected_model_for(cfg, &kind);
            if let Some(live) = probe_byok_endpoint_models(&kind, cfg.api(), &selected).await {
                models = live;
                source = "endpoint".to_string();
            }
        }
    } else if live_discover && signed_in != Some(false) {
        if let Some(ref exe_path) = exe {
            if let Ok(Some(live)) = probe_live_models(&kind, exe_path, id).await {
                if !live.is_empty() {
                    models = live;
                    source = "CLI".to_string();
                }
            }
        }
    }

    ProviderStatus {
        id: kind.id().to_string(),
        label: kind.display_name().to_string(),
        short_label: kind.short_name().to_string(),
        command: command.to_string(),
        executable_path: exe.map(|p| p.to_string_lossy().to_string()),
        installed,
        signed_in,
        account_email: login.and_then(|v|v.1),
        login_command: login_command_for_provider(&kind).to_string(),
        protocol: protocol_for_provider(&kind).to_string(),
        supports_effort,
        effort_levels,
        supports_vision,
        models,
        source,
        kind,
    }
}

pub async fn probe_all_providers(live_discover: bool) -> Vec<ProviderStatus> {
    let cfg = AppConfig::load();
    let mut handles = Vec::new();
    for kind in ProviderKind::all().iter().cloned() {
        let id = cfg.account_id(&kind);
        let cfg = cfg.clone();
        handles.push(tokio::spawn(async move {
            discover_account(kind, live_discover, id, &cfg).await
        }));
    }
    let mut out = Vec::new();
    for h in handles {
        if let Ok(st) = h.await {
            out.push(st);
        }
    }
    out
}

async fn probe_live_models(kind: &ProviderKind, exe: &Path, id: Option<uuid::Uuid>) -> Result<Option<Vec<ModelInfo>>, anyhow::Error> {
    match kind {
        ProviderKind::Antigravity | ProviderKind::OpenCode | ProviderKind::Cursor | ProviderKind::Kiro => {
            probe_acp_models(kind, exe, id).await
        }
        ProviderKind::Codex => probe_codex_models(exe, id).await,
        _ => Ok(None),
    }
}

async fn probe_acp_models(kind: &ProviderKind, exe: &Path, id: Option<uuid::Uuid>) -> Result<Option<Vec<ModelInfo>>, anyhow::Error> {
    let cwd = std::env::temp_dir();
    let mut cmd = spawn_cli_command(exe, &["acp"]);
    cmd.current_dir(&cwd)
        .env_clear()
        .envs(account_env(kind, id)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();

    let res = tokio::time::timeout(Duration::from_secs(12), async {
        send_rpc(&mut stdin, 1, "initialize", json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } },
            "clientInfo": { "name": "Rashy-Computer", "title": "Rashy-Computer", "version": "0.1.0" }
        })).await?;
        let _ = read_rpc_response(&mut lines, 1).await?;

        if matches!(kind, ProviderKind::Antigravity) {
            send_rpc(&mut stdin, 2, "authenticate", json!({ "methodId": "oauth-personal" })).await?;
            let _ = read_rpc_response(&mut lines, 2).await?;
        }

        send_rpc(&mut stdin, 3, "session/new", json!({ "cwd": cwd.to_string_lossy(), "mcpServers": [] })).await?;
        let sess = read_rpc_response(&mut lines, 3).await?;
        let mut models = parse_acp_session_models(&sess);
        if matches!(kind, ProviderKind::OpenCode) {
            let preferred = read_opencode_preferred_models();
            models = prioritize_opencode_models(models, &preferred);
        }
        Ok::<_, anyhow::Error>(Some(models))
    }).await;

    let _ = child.kill().await;
    match res {
        Ok(Ok(m)) => Ok(m),
        _ => Ok(None),
    }
}

/// Parses ACP `session/new` into clean base model families (e.g. `gemini-helium` -> `"Gemini Helium"`)
/// paired with their exact supported reasoning effort levels (no duplicate `-low`/`-high` model entries!).
/// Reads the user's configured / favorite / recently-used OpenCode models from
/// `~/.config/opencode/opencode.json` and `~/.local/state/opencode/model.json` so Rashy
/// starts on the same model the user actually uses in OpenCode instead of anonymous free-tier
/// defaults that hit `provider.free-limit`.
pub fn read_opencode_preferred_models() -> Vec<String> {
    let Some(home) = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
    else {
        return Vec::new();
    };
    read_opencode_preferred_models_from(&home)
}

pub fn read_opencode_preferred_models_from(home: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |id: String| {
        let trimmed = id.trim().to_string();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == &trimmed) {
            out.push(trimmed);
        }
    };

    // 1. Explicit default model in ~/.config/opencode/opencode.json
    let cfg_path = home.join(".config").join("opencode").join("opencode.json");
    if let Ok(raw) = std::fs::read_to_string(&cfg_path) {
        if let Ok(v) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
            if let Some(m) = v.get("model").and_then(|m| m.as_str()) {
                push_unique(m.to_string());
            }
        }
    }

    // 2. Favorite and recent models in ~/.local/state/opencode/model.json
    let state_path = home
        .join(".local")
        .join("state")
        .join("opencode")
        .join("model.json");
    if let Ok(raw) = std::fs::read_to_string(&state_path) {
        if let Ok(v) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
            for key in ["favorite", "recent"] {
                if let Some(arr) = v.get(key).and_then(|a| a.as_array()) {
                    for item in arr {
                        let pid = item.get("providerID").and_then(|s| s.as_str()).unwrap_or("");
                        let mid = item.get("modelID").and_then(|s| s.as_str()).unwrap_or("");
                        if !pid.is_empty() && !mid.is_empty() {
                            push_unique(format!("{pid}/{mid}"));
                        }
                    }
                }
            }
        }
    }
    out
}

fn is_opencode_anonymous_free_model(id: &str) -> bool {
    let low = id.to_ascii_lowercase();
    low == "opencode/big-pickle" || (low.starts_with("opencode/") && low.ends_with("-free"))
}

/// Orders OpenCode ACP models so the user's own configured/recent models and connected
/// non-free providers appear BEFORE anonymous rate-limited `opencode/*-free` models.
pub fn prioritize_opencode_models(mut models: Vec<ModelInfo>, preferred: &[String]) -> Vec<ModelInfo> {
    models.sort_by_key(|m| {
        if let Some(pos) = preferred.iter().position(|p| p == &m.id) {
            (0usize, pos)
        } else if !is_opencode_anonymous_free_model(&m.id) {
            (1usize, 0usize)
        } else {
            (2usize, 0usize)
        }
    });
    models
}

pub fn parse_acp_session_models(sess: &Value) -> Vec<ModelInfo> {
    // 1. Collect per-base-model supported efforts from `models.availableModels`
    let mut efforts_by_base: HashMap<String, Vec<String>> = HashMap::new();
    let mut raw_models: Vec<(String, String, String)> = Vec::new();
    if let Some(arr) = sess.pointer("/models/availableModels").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("modelId").or_else(|| item.get("id")).and_then(|v| v.as_str()) {
                let name = item.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                let desc = item.get("description").and_then(|v| v.as_str()).unwrap_or("");
                let (base, effort) = split_model_effort_suffix(id);
                if let Some(eff) = effort {
                    let list = efforts_by_base.entry(base.to_string()).or_default();
                    if !list.iter().any(|e| e == eff) {
                        list.push(eff.to_string());
                    }
                }
                raw_models.push((id.to_string(), name.to_string(), desc.to_string()));
            }
        }
    }

    let order_efforts = |list: &mut Vec<String>| {
        const ORDER: &[&str] = &["low", "medium", "high", "xhigh"];
        list.sort_by_key(|e| ORDER.iter().position(|o| *o == e.as_str()).unwrap_or(99));
    };

    // 2. Prefer clean base models from `configOptions[category == "model"]` when exposed by ACP (e.g. agy 1.6+, OpenCode 2.6+)
    if let Some(opts) = sess.get("configOptions").and_then(|v| v.as_array()) {
        // Also pick up global `thought_level` / `effort` options when exposed (e.g. OpenCode 2.6.7).
        let mut global_efforts: Vec<String> = opts
            .iter()
            .find(|o| {
                o.get("category").and_then(|c| c.as_str()) == Some("thought_level")
                    || o.get("id").and_then(|c| c.as_str()) == Some("effort")
            })
            .and_then(|o| o.get("options").and_then(|v| v.as_array()))
            .map(|arr| {
                let mut out = Vec::new();
                for opt in arr {
                    if let Some(val) = opt.get("value").and_then(|v| v.as_str()) {
                        let mapped = match val.to_ascii_lowercase().as_str() {
                            "low" => Some("low"),
                            "medium" => Some("medium"),
                            "high" => Some("high"),
                            "xhigh" | "max" => Some("xhigh"),
                            _ => None,
                        };
                        if let Some(m) = mapped {
                            if !out.iter().any(|e| e == m) {
                                out.push(m.to_string());
                            }
                        }
                    }
                }
                out
            })
            .unwrap_or_default();
        order_efforts(&mut global_efforts);

        if let Some(model_opt) = opts.iter().find(|o| {
            o.get("category").and_then(|c| c.as_str()) == Some("model")
                || o.get("id").and_then(|c| c.as_str()) == Some("model")
        }) {
            if let Some(arr) = model_opt.get("options").and_then(|v| v.as_array()) {
                let mut grouped = Vec::new();
                for opt in arr {
                    if let Some(id) = opt.get("value").and_then(|v| v.as_str()) {
                        let name = opt.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        let desc = opt.get("description").and_then(|v| v.as_str()).unwrap_or("");
                        let mut effs = efforts_by_base.remove(id).unwrap_or_default();
                        if effs.is_empty() && !global_efforts.is_empty() && !id.contains("orchestrator") {
                            effs = global_efforts.clone();
                        }
                        order_efforts(&mut effs);
                        grouped.push(ModelInfo {
                            id: id.to_string(),
                            name: name.to_string(),
                            description: desc.to_string(),
                            supported_efforts: effs,
                        });
                    }
                }
                if !grouped.is_empty() {
                    return grouped;
                }
            }
        }
    }

    // 3. Fallback: group `availableModels` by stripping effort suffixes
    let mut grouped: Vec<ModelInfo> = Vec::new();
    for (id, name, desc) in raw_models {
        let (base, _) = split_model_effort_suffix(&id);
        if grouped.iter().any(|m| m.id == base) {
            continue;
        }
        let clean_name = strip_effort_paren(&name);
        let mut effs = efforts_by_base.remove(base).unwrap_or_default();
        order_efforts(&mut effs);
        grouped.push(ModelInfo {
            id: base.to_string(),
            name: clean_name.to_string(),
            description: desc,
            supported_efforts: effs,
        });
    }
    grouped
}

fn split_model_effort_suffix(id: &str) -> (&str, Option<&'static str>) {
    for (suf, eff) in [
        ("-xhigh", "xhigh"),
        ("-high", "high"),
        ("-medium", "medium"),
        ("-low", "low"),
    ] {
        if let Some(base) = id.strip_suffix(suf) {
            return (base, Some(eff));
        }
    }
    (id, None)
}

fn strip_effort_paren(name: &str) -> &str {
    for suf in [" (XHigh)", " (High)", " (Medium)", " (Low)"] {
        if let Some(base) = name.strip_suffix(suf) {
            return base;
        }
    }
    name
}

async fn probe_codex_models(exe: &Path, id: Option<uuid::Uuid>) -> Result<Option<Vec<ModelInfo>>, anyhow::Error> {
    let cwd = std::env::temp_dir();
    let mut cmd = spawn_cli_command(exe, &["app-server", "--listen", "stdio://"]);
    cmd.current_dir(&cwd)
        .env_clear()
        .envs(account_env(&ProviderKind::Codex, id)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);

    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();

    let res = tokio::time::timeout(Duration::from_secs(10), async {
        let init_line = json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "rashy", "version": "0.1.0"}}});
        stdin.write_all(format!("{}\n", init_line).as_bytes()).await?;
        stdin.flush().await?;
        let _ = read_rpc_response(&mut lines, 1).await?;

        let list_line = json!({"id": 2, "method": "model/list", "params": {"limit": 100, "includeHidden": false}});
        stdin.write_all(format!("{}\n", list_line).as_bytes()).await?;
        stdin.flush().await?;
        let resp = read_rpc_response(&mut lines, 2).await?;
        let mut models = Vec::new();
        if let Some(arr) = resp.get("data").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item.get("model").or_else(|| item.get("id")).and_then(|v| v.as_str()) {
                    let name = item.get("displayName").or_else(|| item.get("name")).and_then(|v| v.as_str()).unwrap_or(id);
                    let supported_efforts: Vec<String> = item
                        .get("supportedReasoningEfforts")
                        .and_then(|v| v.as_array())
                        .map(|effs| {
                            effs.iter()
                                .filter_map(|e| e.get("reasoningEffort").and_then(|s| s.as_str()))
                                .filter(|s| matches!(*s, "low" | "medium" | "high" | "xhigh"))
                                .map(|s| s.to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    models.push(ModelInfo {
                        id: id.to_string(),
                        name: name.to_string(),
                        description: item.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        supported_efforts,
                    });
                }
            }
        }
        Ok::<_, anyhow::Error>(Some(models))
    }).await;

    let _ = child.kill().await;
    match res {
        Ok(Ok(m)) => Ok(m),
        _ => Ok(None),
    }
}

/// Spawns `.cmd`/`.bat` shims via `cmd.exe /C` on Windows, and `.exe` directly.
pub fn spawn_cli_command(exe: &Path, args: &[&str]) -> Command {
    let ext = exe
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "cmd" || ext == "bat" {
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/D").arg("/C").arg(exe);
        for a in args {
            cmd.arg(a);
        }
        cmd
    } else {
        let mut cmd = Command::new(exe);
        for a in args {
            cmd.arg(a);
        }
        cmd
    }
}

async fn send_rpc(stdin: &mut tokio::process::ChildStdin, id: u64, method: &str, params: Value) -> Result<(), anyhow::Error> {
    let payload = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    stdin.write_all(format!("{}\n", payload).as_bytes()).await?;
    stdin.flush().await?;
    Ok(())
}

async fn read_rpc_response(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    expected_id: u64,
) -> Result<Value, anyhow::Error> {
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            if val.get("id").and_then(|v| v.as_u64()) == Some(expected_id) {
                if let Some(err) = val.get("error") {
                    return Err(anyhow::anyhow!("RPC error: {}", err));
                }
                return Ok(val.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }
    Err(anyhow::anyhow!("RPC stream closed before response {}", expected_id))
}

#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn finds_executables_only_and_gives_launchers_a_full_path() {
        let dir = std::env::temp_dir().join(format!("rashy-bin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("opencode");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        assert!(!super::usable_candidate("opencode", &file));
        assert!(!super::usable_candidate("opencode", &dir));
        assert!(super::usable_candidate("opencode", &std::env::current_exe().unwrap()));
        assert!(clean_provider_env()["PATH"].split(':').any(|d| d == "/opt/homebrew/bin"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn skips_opencode_placeholder_and_its_npm_launchers() {
        let dir = std::env::temp_dir().join(format!("rashy-shim-{}", std::process::id()));
        let exe = dir.join(r"node_modules\@opencode\cli\bin\opencode.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let shim = dir.join("opencode.cmd");
        std::fs::write(&shim, r#""%dp0%\node_modules\@opencode\cli\bin\opencode.exe" %*"#).unwrap();
        std::fs::write(&exe, "echo postinstall was not run").unwrap();
        assert!(!super::usable_candidate("opencode", &shim));
        assert!(!super::usable_candidate("opencode", &exe));
        assert!(super::usable_candidate("opencode", &std::env::current_exe().unwrap()));
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_file(shim).unwrap();
    }

    use super::*;

    #[cfg(windows)]
    #[test]
    fn finds_winget_packages_installed_without_an_alias() {
        let root = std::env::temp_dir().join(format!("rashy-winget-{}", std::process::id()));
        let add = |package: &str, name: &str| {
            let dir = root.join(format!("{package}_Microsoft.Winget.Source_8wekyb3d8bbwe"));
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join(name);
            std::fs::write(&exe, "").unwrap();
            exe
        };
        add("OpenAI.CodexOther", "codex.exe");
        assert_eq!(resolve_winget_package("codex", &root), None);
        let codex = add("OpenAI.Codex", &format!("codex-{}-pc-windows-msvc.exe", std::env::consts::ARCH));
        let agy = add("Google.AntigravityCLI", "agy.exe");
        assert_eq!(resolve_winget_package("codex", &root), Some(codex));
        assert_eq!(resolve_winget_package("agy", &root), Some(agy));
        assert_eq!(resolve_winget_package("claude", &root), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn install_dirs_includes_antigravity_bin() {
        let Some(home) = rashy_core::paths::home_dir() else { return };
        assert!(install_dirs().contains(&home.join(".gemini/bin")));
    }

    #[test]
    fn groups_antigravity_variants_into_clean_base_models_with_exact_efforts() {
        let sess = json!({
            "models": {
                "availableModels": [
                    { "modelId": "gemini-helium-low", "name": "Gemini Helium (Low)" },
                    { "modelId": "gemini-helium-high", "name": "Gemini Helium (High)" },
                    { "modelId": "gemini-4-carbon-medium", "name": "Gemini Carbon (Medium)" },
                    { "modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)" }
                ]
            },
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "options": [
                        { "value": "gemini-helium", "name": "Gemini Helium" },
                        { "value": "gemini-4-carbon", "name": "Gemini Carbon" },
                        { "value": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)" }
                    ]
                }
            ]
        });
        let models = parse_acp_session_models(&sess);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "gemini-helium");
        assert_eq!(models[0].name, "Gemini Helium");
        assert_eq!(models[0].supported_efforts, vec!["low", "high"]);
        assert_eq!(models[1].id, "gemini-4-carbon");
        assert_eq!(models[1].supported_efforts, vec!["medium"]);
        assert!(models[2].supported_efforts.is_empty());
    }

    #[test]
    fn prioritizes_opencode_user_recent_and_connected_models_above_free_tier() {
        let dir = std::env::temp_dir().join(format!("rashy-oc-pref-{}", std::process::id()));
        let state_dir = dir.join(".local").join("state").join("opencode");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(
            state_dir.join("model.json"),
            r#"{"favorite":[],"recent":[{"providerID":"opencode-go","modelID":"gpt-6-luna"}]}"#,
        )
        .unwrap();

        let pref = read_opencode_preferred_models_from(&dir);
        assert_eq!(pref, vec!["opencode-go/gpt-6-luna"]);

        let raw = vec![
            ModelInfo { id: "opencode/big-pickle".into(), name: "Big Pickle".into(), description: "".into(), supported_efforts: vec![] },
            ModelInfo { id: "opencode/deepseek-v4.1-flash-free".into(), name: "Free".into(), description: "".into(), supported_efforts: vec![] },
            ModelInfo { id: "opencode-go/kimi-k3".into(), name: "Kimi".into(), description: "".into(), supported_efforts: vec![] },
            ModelInfo { id: "opencode-go/gpt-6-luna".into(), name: "Luna".into(), description: "".into(), supported_efforts: vec![] },
        ];
        let sorted = prioritize_opencode_models(raw, &pref);
        assert_eq!(sorted[0].id, "opencode-go/gpt-6-luna");
        assert_eq!(sorted[1].id, "opencode-go/kimi-k3");
        assert_eq!(sorted[2].id, "opencode/big-pickle");
        let _ = std::fs::remove_dir_all(dir);
        assert!(
            !clean_provider_env().contains_key("OPENCODE_CONFIG_CONTENT"),
            "OPENCODE_CONFIG_CONTENT triggers false OpenCode free-limit errors"
        );
    }

    async fn spawn_models_server(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 2048];
            loop {
                let n = sock.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(response.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
            String::from_utf8_lossy(&request).to_string()
        });
        (format!("http://{}", addr), handle)
    }

    fn byok_cfg(kind: ProviderKind, base: &str, selected: &str) -> AppConfig {
        let mut cfg = AppConfig::default();
        cfg.model = selected.into();
        match &kind {
            ProviderKind::OpenAiByok => {
                cfg.byok.openai_api_key = "sk-test".into();
                cfg.byok.openai_base_url = base.into();
            }
            ProviderKind::AnthropicByok => {
                cfg.byok.anthropic_api_key = "sk-ant-test".into();
                cfg.byok.anthropic_base_url = base.into();
            }
            ProviderKind::GeminiByok => {
                cfg.byok.gemini_api_key = "AIza-test".into();
                cfg.byok.gemini_base_url = base.into();
            }
            _ => unreachable!(),
        }
        cfg.provider = kind;
        cfg
    }

    #[test]
    fn parses_endpoint_model_ids_with_slash_and_mixed_case() {
        let body = r#"{"object":"list","data":[
            {"id":"openai/gpt-6.3-astra","object":"model"},
            {"id":"deepseek-ai/deepseek-v4.1-flash-1214"},
            {"id":"MiniMaxAI/MiniMax-M3"},
            {"id":"openai/gpt-6.3-astra"},
            {"id":"   "},
            {"object":"model"},
            "tencent/hy4"
        ]}"#;
        let models = parse_endpoint_models(&ProviderKind::OpenAiByok, body);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "openai/gpt-6.3-astra",
                "deepseek-ai/deepseek-v4.1-flash-1214",
                "MiniMaxAI/MiniMax-M3",
                "tencent/hy4"
            ]
        );
        assert_eq!(models[2].name, "MiniMaxAI/MiniMax-M3");
        assert!(models.iter().all(|m| m.name == m.id && m.description.is_empty() && m.supported_efforts.is_empty()));
    }

    #[test]
    fn malformed_or_empty_model_bodies_yield_no_models() {
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "").is_empty());
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "not json").is_empty());
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "{\"data\":[]}").is_empty());
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "{\"data\":[{\"id\":\"\"}]}").is_empty());
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "{\"object\":\"list\"}").is_empty());
        assert!(parse_endpoint_models(&ProviderKind::OpenAiByok, "[]").is_empty());
    }

    #[test]
    fn parses_anthropic_and_gemini_endpoint_shapes() {
        let anthropic = parse_endpoint_models(
            &ProviderKind::AnthropicByok,
            r#"{"data":[{"id":"claude-sonnet-4-5-20250929","display_name":"Claude Sonnet 4.5"}]}"#,
        );
        assert_eq!(anthropic.len(), 1);
        assert_eq!(anthropic[0].id, "claude-sonnet-4-5-20250929");

        let gemini = parse_endpoint_models(
            &ProviderKind::GeminiByok,
            r#"{"models":[{"name":"models/gemini-2.5-pro","displayName":"Gemini 2.5 Pro"},{"name":"models/gemini-2.5-flash"}]}"#,
        );
        let ids: Vec<&str> = gemini.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["gemini-2.5-pro", "gemini-2.5-flash"]);
    }

    #[test]
    fn merge_keeps_selected_model_present() {
        let models = parse_endpoint_models(
            &ProviderKind::OpenAiByok,
            r#"{"data":[{"id":"MiniMaxAI/MiniMax-M3"},{"id":"tencent/hy4"}]}"#,
        );
        let merged = merge_endpoint_models(models.clone(), "openai/gpt-6.3-astra");
        assert_eq!(merged.len(), 3);
        assert_eq!(merged.last().unwrap().id, "openai/gpt-6.3-astra");
        assert_eq!(merged.last().unwrap().name, "openai/gpt-6.3-astra");

        let listed = merge_endpoint_models(models.clone(), "tencent/hy4");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].id, "tencent/hy4");

        assert_eq!(merge_endpoint_models(models, "  ").len(), 2);
    }

    #[test]
    fn byok_urls_use_base_override() {
        assert_eq!(
            byok_models_url(&ProviderKind::OpenAiByok, " https://api.gmi-serving.com/v1/ ").as_deref(),
            Some("https://api.gmi-serving.com/v1/models")
        );
        assert_eq!(
            byok_models_url(&ProviderKind::AnthropicByok, "https://api.anthropic.com").as_deref(),
            Some("https://api.anthropic.com/v1/models")
        );
        assert_eq!(
            byok_models_url(&ProviderKind::AnthropicByok, "https://gateway.example/v1").as_deref(),
            Some("https://gateway.example/v1/models")
        );
        assert_eq!(
            byok_models_url(&ProviderKind::GeminiByok, "https://generativelanguage.googleapis.com/").as_deref(),
            Some("https://generativelanguage.googleapis.com/v1beta/models")
        );
        assert_eq!(byok_models_url(&ProviderKind::OpenAiByok, "  "), None);
        assert_eq!(byok_models_url(&ProviderKind::Codex, "https://api.openai.com/v1"), None);
    }

    #[tokio::test]
    async fn byok_probe_without_key_or_base_url_keeps_fallback() {
        let no_key = ByokConfig { openai_base_url: "http://127.0.0.1:1/v1".into(), ..Default::default() };
        assert!(probe_byok_endpoint_models(&ProviderKind::OpenAiByok, &no_key, "gpt-5.4").await.is_none());
        let no_base = ByokConfig { openai_api_key: "sk-test".into(), ..Default::default() };
        assert!(probe_byok_endpoint_models(&ProviderKind::OpenAiByok, &no_base, "gpt-5.4").await.is_none());

        let cfg = AppConfig::default();
        let status = discover_provider_with_config(ProviderKind::OpenAiByok, true, &cfg).await;
        assert_eq!(status.source, "presets");
        let ids: Vec<&str> = status.models.iter().map(|m| m.id.as_str()).collect();
        let fallback: Vec<String> = fallback_models(&ProviderKind::OpenAiByok).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, fallback.iter().map(String::as_str).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn openai_byok_live_probe_uses_endpoint_models_and_keeps_selected() {
        let body = r#"{"object":"list","data":[{"id":"MiniMaxAI/MiniMax-M3"},{"id":"deepseek-ai/deepseek-v4.1-flash-1214"}]}"#;
        let (base, server) = spawn_models_server("200 OK", body).await;
        let cfg = byok_cfg(ProviderKind::OpenAiByok, &format!("{base}/v1"), "openai/gpt-6.3-astra");
        let status = discover_provider_with_config(ProviderKind::OpenAiByok, true, &cfg).await;
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /v1/models "), "{request}");
        assert!(request.to_ascii_lowercase().contains("authorization: bearer sk-test"), "{request}");
        assert_eq!(status.source, "endpoint");
        let ids: Vec<&str> = status.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "MiniMaxAI/MiniMax-M3",
                "deepseek-ai/deepseek-v4.1-flash-1214",
                "openai/gpt-6.3-astra"
            ]
        );
    }

    #[tokio::test]
    async fn anthropic_and_gemini_probe_their_endpoints_with_their_auth() {
        let (base, server) = spawn_models_server(
            "200 OK",
            r#"{"data":[{"id":"claude-sonnet-4-5-20250929","display_name":"Claude Sonnet 4.5"}]}"#,
        )
        .await;
        let cfg = byok_cfg(ProviderKind::AnthropicByok, &base, "claude-sonnet-4-5-20250929");
        let status = discover_provider_with_config(ProviderKind::AnthropicByok, true, &cfg).await;
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /v1/models "), "{request}");
        assert!(request.to_ascii_lowercase().contains("x-api-key: sk-ant-test"), "{request}");
        assert_eq!(status.source, "endpoint");
        assert_eq!(status.models[0].id, "claude-sonnet-4-5-20250929");

        let (base, server) = spawn_models_server(
            "200 OK",
            r#"{"models":[{"name":"models/gemini-2.5-pro"},{"name":"models/gemini-2.5-flash"}]}"#,
        )
        .await;
        let cfg = byok_cfg(ProviderKind::GeminiByok, &base, "gemini-2.5-pro");
        let status = discover_provider_with_config(ProviderKind::GeminiByok, true, &cfg).await;
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /v1beta/models "), "{request}");
        assert!(request.to_ascii_lowercase().contains("x-goog-api-key: aiza-test"), "{request}");
        assert_eq!(status.source, "endpoint");
        let ids: Vec<&str> = status.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["gemini-2.5-pro", "gemini-2.5-flash"]);
    }

    #[tokio::test]
    async fn endpoint_errors_or_empty_model_lists_fall_back_to_presets() {
        for (status_line, body) in [
            ("500 Internal Server Error", r#"{"error":"boom"}"#),
            ("200 OK", "not json"),
            ("200 OK", r#"{"data":[]}"#),
        ] {
            let (base, server) = spawn_models_server(status_line, body).await;
            let cfg = byok_cfg(ProviderKind::OpenAiByok, &format!("{base}/v1"), "openai/gpt-6.3-astra");
            let status = discover_provider_with_config(ProviderKind::OpenAiByok, true, &cfg).await;
            let _ = server.await.unwrap();
            assert_eq!(status.source, "presets", "{status_line} {body}");
            let ids: Vec<&str> = status.models.iter().map(|m| m.id.as_str()).collect();
            let fallback: Vec<String> = fallback_models(&ProviderKind::OpenAiByok).into_iter().map(|m| m.id).collect();
            assert_eq!(ids, fallback.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }

    #[tokio::test]
    async fn quick_byok_probe_stays_offline_until_live_discovery() {
        let mut cfg = AppConfig::default();
        cfg.provider = ProviderKind::OpenAiByok;
        cfg.model = "openai/gpt-6.3-astra".into();
        cfg.byok.openai_api_key = "sk-test".into();
        cfg.byok.openai_base_url = "http://127.0.0.1:1/v1".into();
        let quick = discover_provider_with_config(ProviderKind::OpenAiByok, false, &cfg).await;
        assert_eq!(quick.source, "presets");
        assert_eq!(quick.models.len(), fallback_models(&ProviderKind::OpenAiByok).len());
    }
}
