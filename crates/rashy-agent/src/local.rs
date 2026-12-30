//! Deterministic shortcuts only for complete, unambiguous requests or clear
//! multi-clause prefixes ("open docs and type ...", "open blender, delete cube").
//! Also resolves installed Windows apps via `AppCatalog` so ANY installed app
//! launches in <25ms mid-sentence while the user is still speaking!
use rashy_cursor::AppCatalog;
use rashy_uia::UiSnapshot;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct LocalLaunch {
    pub tool: &'static str,
    pub args: Value,
    /// True when the user's goal has more instructions after the launch (or is still streaming),
    /// so the harness must continue into the LLM loop after launching instead of calling Done.
    pub has_trailing_clause: bool,
}

fn command(goal: &str) -> String {
    if let Some(english) = rashy_core::russian::command(goal)
        .or_else(|| rashy_core::arabic::command(goal))
    {
        return english;
    }
    let normalized = goal
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase()
        // Normalize Cohere/ASR mid-pause punctuation & hesitations like
        // "open? uh, tic-tac-toe" or "can you? okay, can you? open docs"
        .replace("? uh, ", " ")
        .replace("? uh ", " ")
        .replace("? um, ", " ")
        .replace("? um ", " ")
        .replace(", uh, ", " ")
        .replace(", um, ", " ")
        .replace(" uh, ", " ")
        .replace(" um, ", " ")
        .replace(" uh ", " ")
        .replace(" um ", " ");
    let mut rest = normalized.as_str().trim();
    // Strip a leading greeting/wake word ("hello", "hi", "hello rashy", "hey rashy", "rashy")
    // only when more words follow, so bare "hello"/"hi" stays a greeting that the model answers
    // and never turns into a command. "hello open whatsapp" -> "open whatsapp".
    for prefix in ["hello rashy", "hi rashy", "hey rashy", "hello", "hi", "rashy"] {
        if let Some(after) = rest.strip_prefix(prefix) {
            if after.is_empty() || after.starts_with([' ', ',', '?', '.', '!']) {
                let after = after.trim_start_matches([' ', ',', '?', '.', '!']);
                if !after.is_empty() && !after.eq_ignore_ascii_case("rashy") {
                    rest = after;
                }
            }
        }
    }
    loop {
        let before = rest;
        for prefix in [
            "uh",
            "um",
            "erm",
            "oh",
            "hey",
            "yo",
            "bro",
            "okay",
            "ok",
            "alright",
            "cool",
            "nice",
            "yeah",
            "yes",
            "so",
            "but",
            "and",
            "now",
            "actually",
            "wait no",
            "wait",
            "how can you",
            "again you",
            "can you",
            "could you",
            "would you",
            "please",
            "just",
        ] {
            if let Some(after) = rest.strip_prefix(prefix) {
                if after.starts_with([' ', ',', '?', '.', '!']) {
                    rest = after.trim_start_matches([' ', ',', '?', '.', '!']);
                }
            }
        }
        if rest == before {
            break;
        }
    }
    // Collapse any lingering pause punctuation right after the launch verb (e.g. "open? docs")
    rest.replace("open? ", "open ")
        .replace("open, ", "open ")
        .replace("launch? ", "launch ")
        .replace("play? ", "play ")
}

#[allow(dead_code)]
pub fn launch(goal: &str) -> Option<(&'static str, Value)> {
    launch_with_catalog(goal, None)
}

pub fn launch_with_catalog(goal: &str, apps: Option<&AppCatalog>) -> Option<(&'static str, Value)> {
    launch_with_catalog_state(goal, true, apps)
}

fn known_site_url(name: &str) -> Option<&'static str> {
    match name {
        "youtube" | "you tube" | "yt" => Some("https://www.youtube.com/"),
        "google docs" | "docs" | "google doc" => Some("https://docs.google.com/"),
        "google sheets" | "sheets" => Some("https://sheets.google.com/"),
        "google slides" | "slides" => Some("https://slides.google.com/"),
        "gmail" | "google mail" => Some("https://mail.google.com/"),
        "whatsapp" | "whats app" => Some("https://web.whatsapp.com/"),
        "x" | "twitter" => Some("https://x.com/"),
        "chatgpt" | "chat gpt" => Some("https://chatgpt.com/"),
        "claude" => Some("https://claude.ai/"),
        "gemini" => Some("https://gemini.google.com/"),
        "github" | "git hub" => Some("https://github.com/"),
        "google" => Some("https://www.google.com/"),
        "excalidraw" | "xcalidraw" | "xkly draw" | "x carry draw" | "x-carry draw"
        | "excaliber draw" | "excalibur draw" => Some("https://excalidraw.com/"),
        "figma" => Some("https://www.figma.com/"),
        "krea" | "krea ai" => Some("https://www.krea.ai/"),
        "reddit" => Some("https://www.reddit.com/"),
        "linkedin" | "linked in" => Some("https://www.linkedin.com/"),
        "notion" => Some("https://www.notion.so/"),
        "vercel" => Some("https://vercel.com/"),
        "perplexity" => Some("https://www.perplexity.ai/"),
        "netflix" => Some("https://www.netflix.com/"),
        "twitch" => Some("https://www.twitch.tv/"),
        "instagram" => Some("https://www.instagram.com/"),
        "amazon" => Some("https://www.amazon.com/"),
        "wikipedia" => Some("https://www.wikipedia.org/"),
        "google drive" | "drive" => Some("https://drive.google.com/"),
        "google calendar" | "calendar" => Some("https://calendar.google.com/"),
        "google maps" | "maps" => Some("https://maps.google.com/"),
        "chess" | "chess.com" | "chess dot com" => Some("https://www.chess.com/"),
        "tic tac toe" | "tic-tac-toe" | "tictactoe" => {
            Some("https://www.google.com/search?q=tic+tac+toe")
        }
        "krillion" | "krillian" | "krilion" | "krilian" | "grillian" | "guralian" | "crillion"
        | "krillion game" => Some("https://krillion.io/"),
        _ => None,
    }
}

fn known_desktop_app(name: &str) -> Option<&'static str> {
    match name {
        "file explorer" | "my file explorer" | "explorer" | "files" => Some("explorer"),
        "calculator" | "calc" => Some("calculator"),
        "notepad" => Some("notepad"),
        "spotify" => Some("spotify"),
        "discord" => Some("discord"),
        "settings" => Some("settings"),
        "paint" | "ms paint" | "microsoft paint" => Some("paint"),
        "blender" => Some("blender"),
        "audacity" => Some("audacity"),
        "capcut" => Some("capcut"),
        "terminal" => Some("terminal"),
        "powershell" => Some("powershell"),
        "dia" | "dia browser" => Some("Dia"),
        _ => None,
    }
}

fn is_self_app_alias(name: &str) -> bool {
    let compact: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    matches!(compact.as_str(), "rashy" | "rashyexe" | "rashycomputer")
}

/// Instant target-return / tab-switch resolver for `"go back to whatsapp"`, `"return to youtube"`,
/// `"switch back to paint"`, `"switch to github"`, etc. NEVER fires browser Back (`alt+left`)
/// when a destination target is named; switches to the already-open tab or window instead!
fn switch_target_action(
    cmd: &str,
    is_final: bool,
    apps: Option<&AppCatalog>,
) -> Option<(&'static str, Value)> {
    let raw_target = [
        "go back to ",
        "back to ",
        "return to ",
        "switch back to ",
        "switch to ",
        "bring back ",
        "take me back to ",
        "jump back to ",
        "hop back to ",
        "go back on ",
        "back on ",
    ]
    .iter()
    .find_map(|prefix| cmd.strip_prefix(prefix))?
    .trim();

    if raw_target.is_empty()
        || raw_target.contains(" and ")
        || raw_target.contains(" then ")
        || raw_target.contains(", ")
        || raw_target.ends_with(" and")
        || raw_target.ends_with(" then")
        || raw_target.ends_with(',')
    {
        return None;
    }

    // "go back to the previous page" / "go back to last page" IS browser history Back!
    if matches!(
        raw_target,
        "previous page"
            | "the previous page"
            | "last page"
            | "the last page"
            | "previous"
            | "before"
    ) {
        return is_final.then(|| ("hotkey", json!({"keys": BACK})));
    }

    let mut target = raw_target;
    for suffix in [
        " on my browser",
        " in my browser",
        " on browser",
        " in browser",
        " on the browser",
        " in the browser",
        " tab",
        " window",
        " page",
        " app",
        " please",
    ] {
        if let Some(stripped) = target.strip_suffix(suffix) {
            target = stripped.trim();
        }
    }
    if matches!(
        target,
        "browser" | "my browser" | "the browser" | "web browser"
    ) {
        return Some(("window_control", json!({"action": "focus", "title": "browser"})));
    }
    for leading in ["the ", "my "] {
        if let Some(stripped) = target.strip_prefix(leading) {
            target = stripped.trim();
        }
    }

    // Revision/history phrases ("go back to the first version") are not tab/window targets;
    // let the model decide between undo, history or a saved copy.
    if target.contains("version") || matches!(target, "beginning" | "start") {
        return None;
    }

    // Skip generic pronouns, STT mishearings like "our screen", and self ("Rashy")
    if target.len() < 2
        || is_self_app_alias(target)
        || matches!(
            target,
            "it" | "that"
                | "this"
                | "there"
                | "here"
                | "where"
                | "screen"
                | "our screen"
                | "my screen"
                | "home"
                | "top"
                | "bottom"
                | "our"
                | "a"
                | "an"
        )
    {
        return None;
    }

    let site_url = known_site_url(target);
    let desktop_app = known_desktop_app(target).or_else(|| known_app_canonical(target));
    let catalog_app = if site_url.is_none() && desktop_app.is_none() && target.len() >= 4 {
        apps.and_then(|c| c.search(Some(target), 1).into_iter().next())
            .filter(|best| {
                let b = best.name.to_ascii_lowercase();
                b == target
                    || b.strip_prefix(target)
                        .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('-'))
            })
            .map(|best| best.name)
    } else {
        None
    };

    // Mid-sentence partial speech safety: only fire early when the target is an unambiguous known
    // site or app (never on partial fragments like "Now go back to our"!).
    if !is_final && site_url.is_none() && desktop_app.is_none() && catalog_app.is_none() {
        return None;
    }

    let mut payload = serde_json::Map::new();
    payload.insert("target".into(), json!(target));
    if let Some(url) = site_url {
        payload.insert("fallback_url".into(), json!(url));
    }
    if let Some(app) = desktop_app {
        payload.insert("fallback_app".into(), json!(app));
    } else if let Some(app) = catalog_app {
        payload.insert("fallback_app".into(), json!(app));
    }
    Some(("switch_tab", Value::Object(payload)))
}

pub fn launch_with_catalog_state(
    goal: &str,
    is_final: bool,
    apps: Option<&AppCatalog>,
) -> Option<(&'static str, Value)> {
    // Preserve exact case for direct URLs (e.g. file:///C:/Users/... or https://...)
    let trimmed = goal.trim().trim_end_matches(['.', '!', '?']);
    let low = trimmed.to_ascii_lowercase();
    for prefix in ["open ", "go to ", "launch ", "start "] {
        if low.starts_with(prefix) {
            let raw_target = trimmed[prefix.len()..].trim();
            if raw_target.contains("://") && !raw_target.contains(char::is_whitespace) {
                return Some(("open_url", json!({"url": raw_target})));
            }
        }
    }

    let cmd = command(goal);
    // Whole-sentence command catalogue: matches only when the cleaned sentence equals
    // exactly one command, and only for finalized speech so partials never trigger it.
    if is_final {
        if let Some(action) = whole_sentence_call(&cmd, platform_now()) {
            return Some(action);
        }
    }
    if let Some(action) = switch_target_action(&cmd, is_final, apps) {
        return Some(action);
    }
    // CRITICAL: instant browser nav hotkeys ("go back" -> alt+left, "close tab" -> ctrl+w)
    // MUST ONLY fire on a finalized utterance! On a live partial ("Now go back."), the user may
    // still be saying "...to WhatsApp", so firing alt+left mid-sentence breaks the current tab!
    if let Some(action) = instant_scroll(&cmd).or_else(|| is_final.then(|| instant_nav_hotkey(&cmd)).flatten()) {
        return Some(action);
    }
    // Instant OS window placement, app-level (quit/hide), and media-key verbs (zero model turn).
    if is_final {
        if let Some(action) = instant_window_or_media(&cmd, apps) {
            return Some(action);
        }
    }
    // Finalized bare well-known site/app utterance (e.g. user says "LinkedIn." or "Excalidraw."
    // as a quick follow-up correction) — execute locally in <50ms instead of a 10s LLM turn!
    if is_final && cmd.split_whitespace().count() <= 2 {
        if let Some(url) = known_site_url(&cmd).filter(|_| cmd != "x" && cmd != "google") {
            return Some(("switch_tab", json!({"target": cmd, "fallback_url": url})));
        }
        if let Some(app) = known_desktop_app(&cmd) {
            return Some(("open_app", json!({"app": app})));
        }
    }
    let name = cmd
        .strip_prefix("open ")
        .or_else(|| cmd.strip_prefix("go to "))
        .or_else(|| cmd.strip_prefix("launch "))
        .or_else(|| cmd.strip_prefix("start "))?
        .trim();
    let name = name
        .strip_prefix("a ")
        .or_else(|| name.strip_prefix("an "))
        .or_else(|| name.strip_prefix("the "))
        .unwrap_or(name)
        .trim();
    let (name, explicit_browser) = [
        " on my browser",
        " in my browser",
        " on browser",
        " in browser",
        " on the browser",
        " in the browser",
        " in this",
        " here",
    ]
    .iter()
    .find_map(|sfx| name.strip_suffix(sfx).map(|s| (s.trim(), sfx.contains("browser"))))
    .unwrap_or((name, false));
    match name {
        "youtube" | "you tube" => Some(("open_url", json!({"url":"https://www.youtube.com/"}))),
        "google docs" | "docs" | "google doc" | "a google doc" | "new doc" | "new google doc"
        | "a new doc" | "a new google doc" | "blank doc" | "blank google doc" => {
            Some(("open_url", json!({"url":"https://docs.new"})))
        }
        "google sheets" | "sheets" | "new sheet" | "a new sheet" => {
            Some(("open_url", json!({"url":"https://sheets.new"})))
        }
        "google slides" | "slides" | "new slide" | "a new slide" => {
            Some(("open_url", json!({"url":"https://slides.new"})))
        }
        "gmail" | "google mail" => Some(("open_url", json!({"url":"https://mail.google.com/"}))),
        "whatsapp" | "whats app" => {
            if cfg!(target_os = "macos") && !explicit_browser {
                let app = apps
                    .and_then(|c| c.search(Some("whatsapp"), 1).into_iter().next())
                    .map(|a| a.name)
                    .or_else(|| apps.is_none().then(|| "WhatsApp".to_string()));
                if let Some(app) = app {
                    return Some(("open_app", json!({"app": app})));
                }
            }
            Some(("open_url", json!({"url":"https://web.whatsapp.com/"})))
        }
        // Single-letter "x" on partial speech is frequently the prefix of "xcalidraw" (Excalidraw) —
        // only fast-launch x.com on finalized speech (or explicit "twitter")!
        "x" if is_final => Some(("open_url", json!({"url":"https://x.com/"}))),
        "twitter" => Some(("open_url", json!({"url":"https://x.com/"}))),
        "chatgpt" | "chat gpt" => Some(("open_url", json!({"url":"https://chatgpt.com/"}))),
        "claude" => Some(("open_url", json!({"url":"https://claude.ai/"}))),
        "gemini" => Some(("open_url", json!({"url":"https://gemini.google.com/"}))),
        "github" => Some(("open_url", json!({"url":"https://github.com/"}))),
        "google" => Some(("open_url", json!({"url":"https://www.google.com/"}))),
        "excalidraw" | "xcalidraw" | "xkly draw" | "x carry draw" | "x-carry draw"
        | "excaliber draw" | "excalibur draw" => {
            Some(("open_url", json!({"url":"https://excalidraw.com/"})))
        }
        "figma" => Some(("open_url", json!({"url":"https://www.figma.com/"}))),
        "krea" | "krea ai" => Some(("open_url", json!({"url":"https://www.krea.ai/"}))),
        "reddit" => Some(("open_url", json!({"url":"https://www.reddit.com/"}))),
        "linkedin" | "linked in" => Some(("open_url", json!({"url":"https://www.linkedin.com/"}))),
        "notion" => Some(("open_url", json!({"url":"https://www.notion.so/"}))),
        "vercel" => Some(("open_url", json!({"url":"https://vercel.com/"}))),
        "perplexity" => Some(("open_url", json!({"url":"https://www.perplexity.ai/"}))),
        "netflix" => Some(("open_url", json!({"url":"https://www.netflix.com/"}))),
        "twitch" => Some(("open_url", json!({"url":"https://www.twitch.tv/"}))),
        "instagram" => Some(("open_url", json!({"url":"https://www.instagram.com/"}))),
        "amazon" => Some(("open_url", json!({"url":"https://www.amazon.com/"}))),
        "wikipedia" => Some(("open_url", json!({"url":"https://www.wikipedia.org/"}))),
        "google drive" | "drive" => Some(("open_url", json!({"url":"https://drive.google.com/"}))),
        "google calendar" | "calendar" => Some(("open_url", json!({"url":"https://calendar.google.com/"}))),
        "google maps" | "maps" => Some(("open_url", json!({"url":"https://maps.google.com/"}))),
        "browser" | "my browser" | "the browser" | "web browser" => {
            Some(("window_control", json!({"action":"focus","title":"browser"})))
        }
        "dia" | "dia browser" => Some(("open_app", json!({"app":"Dia"}))),
        "chess" | "chess.com" | "chess dot com" => Some(("open_url", json!({"url":"https://www.chess.com/"}))),
        "tic tac toe" | "tic-tac-toe" | "tictactoe" => {
            Some(("open_url", json!({"url":"https://www.google.com/search?q=tic+tac+toe"})))
        }
        "krillion" | "krillian" | "krilion" | "krilian" | "grillian" | "guralian" | "crillion"
        | "krillion game" => Some(("open_url", json!({"url":"https://krillion.io/"}))),
        "downloads" | "my downloads" | "downloads folder" | "file explorer downloads" => {
            Some(("open_path", json!({"path":"Downloads"})))
        }
        "desktop" | "my desktop" | "desktop folder" => Some(("open_path", json!({"path":"Desktop"}))),
        "documents" | "my documents" | "documents folder" => {
            Some(("open_path", json!({"path":"Documents"})))
        }
        "pictures" | "my pictures" | "pictures folder" => {
            Some(("open_path", json!({"path":"Pictures"})))
        }
        "videos" | "my videos" | "videos folder" => Some(("open_path", json!({"path":"Videos"}))),
        "music" | "my music" | "music folder" => Some(("open_path", json!({"path":"Music"}))),
        "file explorer" | "my file explorer" | "files" => Some(("open_app", json!({"app":"explorer"}))),
        "calculator" | "calc" | "notepad" | "spotify" | "discord" | "explorer" | "settings"
        | "paint" | "ms paint" | "microsoft paint" | "blender" | "audacity" | "capcut"
        | "terminal" | "powershell" => {
            let app_key = match name {
                "ms paint" | "microsoft paint" => "paint",
                other => other,
            };
            Some(("open_app", json!({"app": app_key})))
        }
        _ => {
            // Direct bare domain like "excalidraw.com", "krea.ai", "rust-lang.org"
            if !name.contains(char::is_whitespace)
                && [".com", ".ai", ".io", ".org", ".dev", ".app", ".net", ".co", ".gg", ".tv", ".so"]
                    .iter()
                    .any(|tld| name.ends_with(tld) && name.len() > tld.len() + 1)
            {
                return Some(("open_url", json!({"url": format!("https://{name}")})));
            }
            // Explicit "open <X> on my browser" -> instant Google search with 0 LLM turns!
            if explicit_browser && name.len() >= 2 && !name.starts_with("my ") {
                return Some((
                    "open_url",
                    json!({"url": format!("https://www.google.com/search?q={}", encode_query_param(name))}),
                ));
            }
            // macOS well-known apps (Notes, Mail, Messages, Safari, ...) open by canonical name
            // even when no catalog scan is attached (e.g. "open notes").
            if cfg!(target_os = "macos") {
                if let Some(app) = known_app_canonical(name) {
                    return Some(("open_app", json!({"app": app})));
                }
            }
            // Dynamically match any installed Windows app in AppCatalog (exact or clean prefix match, >= 4 chars)
            if name.len() >= 4
                && !is_self_app_alias(name)
                && !name.contains('.')
                && !name.starts_with("my ")
                && !name.starts_with("the ")
            {
                if let Some(catalog) = apps {
                    if let Some(best) = catalog.search(Some(name), 1).into_iter().next() {
                        let best_low = best.name.to_ascii_lowercase();
                        let clean_prefix = best_low == name
                            || best_low
                                .strip_prefix(name)
                                .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('-'));
                        if clean_prefix {
                            return Some(("open_app", json!({"app": best.name})));
                        }
                    }
                }
            }
            None
        }
    }
}

/// Instant <20ms local fast-path for unambiguous scroll voice/text commands.
pub(crate) fn is_scroll_command(text: &str) -> bool {
    let cmd = command(text);
    matches!(instant_scroll(&cmd), Some(("scroll", _)))
        || scroll_amount(&cmd).is_some()
        || matches!(cmd.as_str(), "more down" | "more up" | "further down" | "further up")
}

fn instant_scroll(original: &str) -> Option<(&'static str, Value)> {
    // A corrective "no" only qualifies a positive wheel command. Never strip negation generally.
    let cmd = original.strip_prefix("no, ").or_else(|| original.strip_prefix("no "))
        .filter(|s| s.starts_with("scroll ")).unwrap_or(original);
    let normalized = cmd.strip_prefix("keep ").unwrap_or(cmd).trim();
    match normalized {
        "page down" | "go down a page" => return Some(("hotkey", json!({"keys": "pagedown"}))),
        "page up" | "go up a page" => return Some(("hotkey", json!({"keys": "pageup"}))),
        "go to top" | "go to the top" | "scroll to top" | "scroll to the top" => {
            return Some(("hotkey", json!({"keys": "home"})));
        }
        "go to bottom" | "go to the bottom" | "scroll to bottom" | "scroll to the bottom" => {
            return Some(("hotkey", json!({"keys": "end"})));
        }
        _ => {}
    }
    let rest = normalized.strip_prefix("scroll ")?.trim();
    for noun in [" this list", " the list", " this menu", " this dropdown", " this panel", " the panel"] {
        if let Some(dir @ ("up" | "down")) = rest.strip_suffix(noun) {
            return Some(("scroll", json!({"direction":dir, "amount":7, "require_panel":true})));
        }
    }
    let (dir, amount) = match rest {
        "down" | "down more" | "more down" | "further down" | "more" => ("down", 7),
        "down a bit" | "down a little" | "down slightly" | "slightly down" | "a bit down" | "a little down" => ("down", 4),
        "down a lot" | "way down" | "all the way down" | "to bottom" | "to the bottom" => ("down", 12),
        "up" | "back up" | "up more" | "more up" | "further up" => ("up", 7),
        "up a bit" | "up a little" | "up slightly" | "slightly up" | "a bit up" | "a little up" | "back up a bit" | "back up a little" => ("up", 4),
        "up a lot" | "way up" | "all the way up" | "back up a lot" | "to top" | "to the top" => ("up", 12),
        "left" | "more left" | "left more" => ("left", 6),
        "right" | "more right" | "right more" => ("right", 6),
        _ => return None,
    };
    Some(("scroll", json!({"direction": dir, "amount": amount})))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Mac,
    Windows,
}

const fn platform_now() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Windows
    }
}

fn cmd_or_ctrl(platform: Platform, key: &str) -> String {
    format!(
        "{}+{key}",
        match platform {
            Platform::Mac => "cmd",
            Platform::Windows => "ctrl",
        }
    )
}

fn repeat_chord(platform: Platform, key: &str, times: u8) -> String {
    let mut chord = cmd_or_ctrl(platform, key);
    for _ in 1..times {
        chord.push('+');
        chord.push_str(key);
    }
    chord
}

const fn back_chord(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "cmd+[",
        Platform::Windows => "alt+left",
    }
}

const fn forward_chord(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "cmd+]",
        Platform::Windows => "alt+right",
    }
}

const fn redo_chord(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "cmd+shift+z",
        Platform::Windows => "ctrl+y",
    }
}

const fn home_page_chord(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "cmd+shift+h",
        Platform::Windows => "alt+home",
    }
}

const BACK: &str = back_chord(platform_now());
const FORWARD: &str = forward_chord(platform_now());
const REDO: &str = redo_chord(platform_now());

fn key(letter: &str) -> String {
    cmd_or_ctrl(platform_now(), letter)
}

/// Instant <20ms local fast-path for standard browser/desktop navigation, editing, zoom,
/// window, and volume/media hotkeys.
fn instant_nav_hotkey(cmd: &str) -> Option<(&'static str, Value)> {
    match cmd {
        "go back" | "navigate back" => Some(("hotkey", json!({"keys": BACK}))),
        "go forward" | "navigate forward" => Some(("hotkey", json!({"keys": FORWARD}))),
        "refresh" | "reload" | "refresh page" | "reload page" | "refresh this page" | "reload this page" => {
            Some(("hotkey", json!({"keys": key("r")})))
        }
        "close tab" | "close this tab" => Some(("hotkey", json!({"keys": key("w")}))),
        "new tab" | "open new tab" | "open a new tab" => Some(("hotkey", json!({"keys": key("t")}))),
        "next tab" | "switch to next tab" => Some(("hotkey", json!({"keys": "ctrl+tab"}))),
        "previous tab" | "prev tab" | "switch to previous tab" => {
            Some(("hotkey", json!({"keys": "ctrl+shift+tab"})))
        }
        "last tab" | "go to the last tab" | "switch to the last tab" => {
            Some(("hotkey", json!({"keys": key("9")})))
        }
        "reopen tab" | "reopen closed tab" | "reopen last tab" => {
            Some(("hotkey", json!({"keys": key("shift+t")})))
        }
        "undo" | "undo that" | "undo last" | "undo it" => Some(("hotkey", json!({"keys": key("z")}))),
        "redo" | "redo that" | "redo it" => Some(("hotkey", json!({"keys": REDO}))),
        "copy" | "copy that" | "copy this" | "copy it" => Some(("hotkey", json!({"keys": key("c")}))),
        "paste" | "paste it" | "paste that" | "paste here" => Some(("hotkey", json!({"keys": key("v")}))),
        "cut" | "cut that" | "cut this" => Some(("hotkey", json!({"keys": key("x")}))),
        "select all" | "select everything" => Some(("hotkey", json!({"keys": key("a")}))),
        "save" | "save this" | "save file" | "save it" => Some(("hotkey", json!({"keys": key("s")}))),
        "zoom in" | "zoom in a bit" => Some(("hotkey", json!({"keys": key("=")}))),
        "zoom out" | "zoom out a bit" => Some(("hotkey", json!({"keys": key("-")}))),
        "reset zoom" | "actual size" => Some(("hotkey", json!({"keys": key("0")}))),
        "find on page" | "open find" => Some(("hotkey", json!({"keys": key("f")}))),
        "press enter" | "hit enter" => Some(("hotkey", json!({"keys": "enter"}))),
        "press escape" | "hit escape" | "deselect" => Some(("hotkey", json!({"keys": "escape"}))),
        "volume up" | "turn up the volume" | "turn volume up" | "louder" => {
            Some(("hotkey", json!({"keys": "volume_up"})))
        }
        "volume down" | "turn down the volume" | "turn volume down" | "quieter" => {
            Some(("hotkey", json!({"keys": "volume_down"})))
        }
        "next song" | "next track" | "skip song" | "skip track" => {
            Some(("hotkey", json!({"keys": "media_next"})))
        }
        "previous song" | "previous track" | "last song" => {
            Some(("hotkey", json!({"keys": "media_prev"})))
        }
        "minimize" | "minimize window" | "minimize this" | "minimize this window" => {
            Some(("window_control", json!({"action": "minimize", "title": ""})))
        }
        "maximize" | "maximize window" | "maximize this" | "maximize this window" => {
            Some(("window_control", json!({"action": "maximize", "title": ""})))
        }
        _ => None,
    }
}

// Whole-sentence command catalogue, adapted from ThinkFlowLab openSkydive's commands router
// (Apache-2.0). A command matches only when the cleaned sentence equals exactly one phrase
// (two matches fall back), and only finalized speech is routed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WholeAction {
    NextTab,
    PreviousTab,
    NewTab,
    CloseTab,
    ReopenClosedTab,
    SwitchTab(usize),
    Back,
    Forward,
    Reload,
    HomePage,
    StopLoading,
    ZoomIn(u8),
    ZoomOut(u8),
    ZoomReset,
    Copy,
    Paste,
    Cut,
    Undo,
    Redo,
    SelectAll,
    Save,
    Press(&'static str),
    VolumeUp,
    VolumeDown,
    Mute,
    ScrollToTop,
    ScrollToBottom,
    PageDown,
    PageUp,
    ScrollBy(&'static str, u8),
    OpenFolder(&'static str),
}

struct WholeCommand {
    action: WholeAction,
    phrases: &'static [&'static str],
}

const WHOLE_COMMANDS: &[WholeCommand] = &[
    WholeCommand {
        action: WholeAction::NextTab,
        phrases: &[
            "next tab",
            "the next tab",
            "go to next tab",
            "go to the next tab",
            "switch to next tab",
            "switch to the next tab",
        ],
    },
    WholeCommand {
        action: WholeAction::PreviousTab,
        phrases: &[
            "previous tab",
            "prev tab",
            "the previous tab",
            "the prev tab",
            "go to previous tab",
            "go to the previous tab",
            "go to prev tab",
            "switch to previous tab",
            "switch to the previous tab",
            "switch to prev tab",
            "switch to the prev tab",
        ],
    },
    WholeCommand {
        action: WholeAction::NewTab,
        phrases: &["new tab", "open new tab", "open a new tab"],
    },
    WholeCommand {
        action: WholeAction::CloseTab,
        phrases: &[
            "close tab",
            "close this tab",
            "close the tab",
            "close current tab",
            "close the current tab",
            "close this current tab",
        ],
    },
    WholeCommand {
        action: WholeAction::ReopenClosedTab,
        phrases: &[
            "reopen tab",
            "reopen the tab",
            "reopen that tab",
            "reopen my tab",
            "reopen closed tab",
            "reopen the closed tab",
            "reopen last tab",
            "reopen the last tab",
            "reopen last closed tab",
            "reopen the last closed tab",
            "restore closed tab",
            "restore the closed tab",
            "restore last closed tab",
            "bring back closed tab",
            "bring back the closed tab",
            "bring back the last closed tab",
        ],
    },
    WholeCommand {
        action: WholeAction::Back,
        phrases: &[
            "back",
            "go back",
            "go back a page",
            "go back one page",
            "back a page",
            "back one page",
            "navigate back",
            "go back to the previous page",
            "go back to previous page",
            "back to the previous page",
            "back to previous page",
            "go back to the last page",
            "go back to last page",
            "back to the last page",
            "back to last page",
        ],
    },
    WholeCommand {
        action: WholeAction::Forward,
        phrases: &[
            "forward",
            "go forward",
            "go forward a page",
            "go forward one page",
            "forward a page",
            "forward one page",
            "navigate forward",
        ],
    },
    WholeCommand {
        action: WholeAction::Reload,
        phrases: &[
            "reload",
            "refresh",
            "reload page",
            "refresh page",
            "reload this page",
            "refresh this page",
            "reload the page",
            "refresh the page",
            "reload this tab",
            "refresh this tab",
            "reload the tab",
            "refresh the tab",
            "reload this site",
            "refresh this site",
            "reload the site",
            "refresh the site",
            "reload this website",
            "refresh this website",
            "reload the website",
            "refresh the website",
            "reload it",
            "refresh it",
        ],
    },
    WholeCommand {
        action: WholeAction::HomePage,
        phrases: &[
            "home",
            "home page",
            "homepage",
            "go home",
            "go to home page",
            "go to the home page",
            "go to my home page",
            "open home page",
            "open the home page",
            "open my home page",
            "go to browser home page",
            "go to the browser home page",
            "go to my browser home page",
            "go to my browser's home page",
            "open browser home page",
            "open the browser home page",
            "open my browser home page",
            "open my browser's home page",
            "browser home page",
        ],
    },
    WholeCommand {
        action: WholeAction::StopLoading,
        phrases: &[
            "stop loading",
            "stop loading the page",
            "stop the page load",
            "stop page load",
            "stop the load",
            "stop it loading",
        ],
    },
    WholeCommand {
        action: WholeAction::ZoomIn(1),
        phrases: &["zoom in", "zoom in a bit", "zoom in a little"],
    },
    WholeCommand {
        action: WholeAction::ZoomOut(1),
        phrases: &["zoom out", "zoom out a bit", "zoom out a little"],
    },
    WholeCommand {
        action: WholeAction::ZoomReset,
        phrases: &[
            "reset zoom",
            "zoom reset",
            "actual size",
            "zoom to 100%",
            "zoom to 100 percent",
            "zoom to 100",
            "set zoom to 100%",
            "set zoom to 100 percent",
            "zoom 100%",
            "zoom 100 percent",
            "reset zoom to 100%",
            "reset zoom to 100 percent",
        ],
    },
    WholeCommand {
        action: WholeAction::Copy,
        phrases: &[
            "copy",
            "copy this",
            "copy that",
            "copy it",
            "copy the selection",
            "copy the selected text",
        ],
    },
    WholeCommand {
        action: WholeAction::Cut,
        phrases: &[
            "cut",
            "cut this",
            "cut that",
            "cut it",
            "cut the selection",
            "cut the selected text",
        ],
    },
    WholeCommand {
        action: WholeAction::Paste,
        phrases: &[
            "paste",
            "paste it",
            "paste that",
            "paste here",
            "paste it here",
            "paste that here",
        ],
    },
    WholeCommand {
        action: WholeAction::SelectAll,
        phrases: &["select all", "select everything", "select all of it", "select all text"],
    },
    WholeCommand {
        action: WholeAction::Undo,
        phrases: &["undo", "undo that", "undo it", "undo this", "undo last", "undo the last change"],
    },
    WholeCommand {
        action: WholeAction::Redo,
        phrases: &["redo", "redo that", "redo it", "redo this", "redo the last change"],
    },
    WholeCommand {
        action: WholeAction::Save,
        phrases: &[
            "save",
            "save this",
            "save it",
            "save file",
            "save document",
            "save the file",
            "save the document",
        ],
    },
    WholeCommand {
        action: WholeAction::VolumeUp,
        phrases: &[
            "volume up",
            "turn up the volume",
            "turn volume up",
            "turn the volume up",
            "louder",
            "a little louder",
            "a bit louder",
            "make it louder",
            "turn it up",
            "turn the sound up",
            "turn up the sound",
        ],
    },
    WholeCommand {
        action: WholeAction::VolumeDown,
        phrases: &[
            "volume down",
            "turn down the volume",
            "turn volume down",
            "turn the volume down",
            "quieter",
            "a little quieter",
            "a bit quieter",
            "make it quieter",
            "turn it down",
            "turn the sound down",
            "turn down the sound",
        ],
    },
    WholeCommand {
        action: WholeAction::Mute,
        phrases: &[
            "mute",
            "mute the volume",
            "mute volume",
            "mute audio",
            "mute the audio",
            "mute sound",
            "mute the sound",
            "silence",
        ],
    },
    WholeCommand {
        action: WholeAction::PageDown,
        phrases: &["page down", "go down a page"],
    },
    WholeCommand {
        action: WholeAction::PageUp,
        phrases: &["page up", "go up a page"],
    },
    WholeCommand {
        action: WholeAction::ScrollToTop,
        phrases: &[
            "go to top",
            "go to the top",
            "go to the very top",
            "scroll to top",
            "scroll to the top",
            "scroll to the very top",
            "scroll to the top of the page",
            "jump to top",
            "jump to the top",
            "back to top",
            "scroll all the way up",
        ],
    },
    WholeCommand {
        action: WholeAction::ScrollToBottom,
        phrases: &[
            "go to bottom",
            "go to the bottom",
            "go to the very bottom",
            "scroll to bottom",
            "scroll to the bottom",
            "scroll to the very bottom",
            "scroll to the bottom of the page",
            "jump to bottom",
            "jump to the bottom",
            "back to bottom",
            "scroll all the way down",
            "scroll to the end",
            "go to the end",
        ],
    },
];

fn strict_sentence(cmd: &str) -> &str {
    let mut s = cmd.trim();
    loop {
        let before = s;
        for suffix in [" please", ", please", " now", ", now"] {
            if let Some(head) = s.strip_suffix(suffix) {
                s = head.trim_end_matches([',', ' ']);
            }
        }
        if s == before {
            break;
        }
    }
    s
}

fn tab_number(word: &str) -> Option<usize> {
    Some(match word {
        "1" | "one" => 1,
        "2" | "two" => 2,
        "3" | "three" => 3,
        "4" | "four" => 4,
        "5" | "five" => 5,
        "6" | "six" => 6,
        "7" | "seven" => 7,
        "8" | "eight" => 8,
        "9" | "nine" => 9,
        _ => return None,
    })
}

fn tab_target(said: &str) -> Option<WholeAction> {
    let rest = said
        .strip_prefix("go to ")
        .or_else(|| said.strip_prefix("switch to "))
        .unwrap_or(said);
    if let Some(rest) = rest.strip_prefix("tab ") {
        let rest = rest.strip_prefix("number ").unwrap_or(rest);
        return tab_number(rest).map(WholeAction::SwitchTab);
    }
    let rest = rest.strip_prefix("the ").unwrap_or(rest);
    if rest == "last tab" {
        return Some(WholeAction::SwitchTab(9));
    }
    let ordinal = rest.strip_suffix(" tab")?;
    let number = match ordinal {
        "first" => 1,
        "second" => 2,
        "third" => 3,
        "fourth" => 4,
        "fifth" => 5,
        "sixth" => 6,
        "seventh" => 7,
        "eighth" => 8,
        _ => return None,
    };
    Some(WholeAction::SwitchTab(number))
}

fn repeat_count(words: &str) -> Option<u8> {
    let count = words.strip_suffix(" times").unwrap_or(words);
    let times = match count {
        "once" | "one" => 1,
        "twice" | "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        _ if count.len() <= 1 => count.parse::<u8>().ok()?,
        _ => return None,
    };
    (1..=5).contains(&times).then_some(times)
}

fn zoom_times(said: &str) -> Option<WholeAction> {
    let (rest, zoom_in) = if let Some(rest) = said.strip_prefix("zoom in ") {
        (rest, true)
    } else if let Some(rest) = said.strip_prefix("zoom out ") {
        (rest, false)
    } else {
        return None;
    };
    let times = repeat_count(rest)?;
    Some(if zoom_in {
        WholeAction::ZoomIn(times)
    } else {
        WholeAction::ZoomOut(times)
    })
}

fn scroll_amount(said: &str) -> Option<(&'static str, u8)> {
    let rest = said.strip_prefix("scroll ")?;
    let (direction, rest) = if let Some(rest) = rest.strip_prefix("down ") {
        ("down", rest)
    } else if let Some(rest) = rest.strip_prefix("up ") {
        ("up", rest)
    } else {
        return None;
    };
    let count = [
        " times", " time", " lines", " line", " notches", " notch", " clicks", " click",
    ]
    .iter()
    .find_map(|suffix| rest.strip_suffix(suffix))
    .unwrap_or(rest);
    let amount = match count {
        "once" | "one" => 1,
        "twice" | "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        _ if count.len() <= 2 => count.parse::<u8>().ok()?,
        _ => return None,
    };
    (1..=10).contains(&amount).then_some((direction, amount))
}

fn press_key(said: &str) -> Option<WholeAction> {
    let rest = said
        .strip_prefix("press ")
        .or_else(|| said.strip_prefix("hit "))?;
    let rest = rest.strip_prefix("the ").unwrap_or(rest);
    let rest = rest.strip_suffix(" key").unwrap_or(rest);
    let key = match rest {
        "enter" | "return" => "enter",
        "escape" | "esc" => "escape",
        "space" | "spacebar" | "space bar" => "space",
        "tab" => "tab",
        "backspace" | "back space" => "backspace",
        "delete" | "del" => "delete",
        "up" | "up arrow" | "arrow up" => "up",
        "down" | "down arrow" | "arrow down" => "down",
        "left" | "left arrow" | "arrow left" => "left",
        "right" | "right arrow" | "arrow right" => "right",
        _ => return None,
    };
    Some(WholeAction::Press(key))
}

fn folder_reveal(said: &str) -> Option<WholeAction> {
    if matches!(
        said,
        "show my latest download"
            | "show latest download"
            | "show my last download"
            | "show last download"
            | "show the latest download"
            | "show my most recent download"
            | "show most recent download"
            | "show my recent download"
            | "show my recent downloads"
            | "open my latest download"
            | "open latest download"
    ) {
        return Some(WholeAction::OpenFolder("Downloads"));
    }
    let rest = ["show ", "open ", "go to ", "take me to "]
        .iter()
        .find_map(|prefix| said.strip_prefix(prefix))?;
    let rest = rest
        .strip_prefix("my ")
        .or_else(|| rest.strip_prefix("the "))
        .unwrap_or(rest);
    let rest = rest.strip_suffix(" folder").unwrap_or(rest).trim();
    let folder = match rest {
        "downloads" => "Downloads",
        "desktop" => "Desktop",
        "documents" => "Documents",
        "pictures" => "Pictures",
        "videos" => "Videos",
        "music" => "Music",
        _ => return None,
    };
    Some(WholeAction::OpenFolder(folder))
}

fn whole_sentence_action(cmd: &str) -> Option<WholeAction> {
    let said = strict_sentence(cmd);
    if said.is_empty() {
        return None;
    }
    let mut matches: Vec<WholeAction> = WHOLE_COMMANDS
        .iter()
        .filter(|command| command.phrases.contains(&said))
        .map(|command| command.action)
        .collect();
    matches.extend(
        [
            tab_target(said),
            press_key(said),
            zoom_times(said),
            scroll_amount(said).map(|(direction, amount)| WholeAction::ScrollBy(direction, amount)),
            folder_reveal(said),
        ]
        .into_iter()
        .flatten(),
    );
    match matches.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

fn whole_sentence_call(cmd: &str, platform: Platform) -> Option<(&'static str, Value)> {
    let action = whole_sentence_action(cmd)?;
    Some(match action {
        WholeAction::NextTab => ("hotkey", json!({"keys": "ctrl+tab"})),
        WholeAction::PreviousTab => ("hotkey", json!({"keys": "ctrl+shift+tab"})),
        WholeAction::NewTab => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "t")})),
        WholeAction::CloseTab => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "w")})),
        WholeAction::ReopenClosedTab => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "shift+t")})),
        WholeAction::SwitchTab(number) => {
            ("hotkey", json!({"keys": cmd_or_ctrl(platform, &number.to_string())}))
        }
        WholeAction::Back => ("hotkey", json!({"keys": back_chord(platform)})),
        WholeAction::Forward => ("hotkey", json!({"keys": forward_chord(platform)})),
        WholeAction::Reload => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "r")})),
        WholeAction::HomePage => ("hotkey", json!({"keys": home_page_chord(platform)})),
        WholeAction::StopLoading => ("hotkey", json!({"keys": "escape"})),
        WholeAction::ZoomIn(times) => ("hotkey", json!({"keys": repeat_chord(platform, "=", times)})),
        WholeAction::ZoomOut(times) => ("hotkey", json!({"keys": repeat_chord(platform, "-", times)})),
        WholeAction::ZoomReset => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "0")})),
        WholeAction::Copy => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "c")})),
        WholeAction::Paste => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "v")})),
        WholeAction::Cut => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "x")})),
        WholeAction::Undo => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "z")})),
        WholeAction::Redo => ("hotkey", json!({"keys": redo_chord(platform)})),
        WholeAction::SelectAll => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "a")})),
        WholeAction::Save => ("hotkey", json!({"keys": cmd_or_ctrl(platform, "s")})),
        WholeAction::Press(key) => ("hotkey", json!({"keys": key})),
        WholeAction::VolumeUp => ("hotkey", json!({"keys": "volume_up"})),
        WholeAction::VolumeDown => ("hotkey", json!({"keys": "volume_down"})),
        WholeAction::Mute => ("hotkey", json!({"keys": "mute"})),
        WholeAction::ScrollToTop => ("hotkey", json!({"keys": "home"})),
        WholeAction::ScrollToBottom => ("hotkey", json!({"keys": "end"})),
        WholeAction::PageDown => ("hotkey", json!({"keys": "pagedown"})),
        WholeAction::PageUp => ("hotkey", json!({"keys": "pageup"})),
        WholeAction::ScrollBy(direction, amount) => {
            ("scroll", json!({"direction": direction, "amount": amount}))
        }
        WholeAction::OpenFolder(path) => ("open_path", json!({"path": path})),
    })
}

/// Known desktop application names (macOS + Windows) accepted as window/app targets by the
/// zero-model local fast path. Anything else falls through to the model.
fn known_app_canonical(name: &str) -> Option<&'static str> {
    Some(match name {
        "safari" => "Safari",
        "chrome" | "google chrome" => "Google Chrome",
        "brave" | "brave browser" => "Brave Browser",
        "firefox" => "Firefox",
        "edge" | "microsoft edge" => "Microsoft Edge",
        "arc" => "Arc",
        "dia" => "Dia",
        "telegram" => "Telegram",
        "whatsapp" => "WhatsApp",
        "messages" => "Messages",
        "mail" => "Mail",
        "notes" => "Notes",
        "reminders" => "Reminders",
        "calendar" => "Calendar",
        "photos" => "Photos",
        "music" | "apple music" => "Music",
        "spotify" => "Spotify",
        "slack" => "Slack",
        "discord" => "Discord",
        "zoom" => "zoom.us",
        "facetime" => "FaceTime",
        "teams" | "microsoft teams" => "Microsoft Teams",
        "signal" => "Signal",
        "finder" => "Finder",
        "terminal" => "Terminal",
        "iterm" | "iterm2" => "iTerm",
        "textedit" => "TextEdit",
        "calculator" | "calc" => "Calculator",
        "system settings" | "settings" => "System Settings",
        "activity monitor" => "Activity Monitor",
        "preview" => "Preview",
        "app store" => "App Store",
        "appstore" => "App Store",
        "vscode" | "vs code" | "visual studio code" => "Visual Studio Code",
        "blender" => "Blender",
        "figma" => "Figma",
        "notion" => "Notion",
        "obsidian" => "Obsidian",
        "xcode" => "Xcode",
        "word" | "microsoft word" => "Microsoft Word",
        "excel" | "microsoft excel" => "Microsoft Excel",
        "powerpoint" | "microsoft powerpoint" => "Microsoft PowerPoint",
        "pages" => "Pages",
        "numbers" => "Numbers",
        "keynote" => "Keynote",
        "vlc" => "VLC",
        "quicktime" | "quicktime player" => "QuickTime Player",
        "steam" => "Steam",
        "capcut" => "CapCut",
        "audacity" => "Audacity",
        _ => return None,
    })
}

/// Resolves the target of a local window/app verb ("youtube", "the window", "it",
/// "the browser", "chrome") into the `title` substring used by `window_control`.
/// Returns `None` for anything that is not clearly a window, browser, site or known app,
/// so ambiguous phrases like "move the file to the left" fall through to the model.
fn window_target(raw: &str, apps: Option<&AppCatalog>) -> Option<String> {
    let t = raw.trim().trim_matches(['.', ',', '!', '?']).trim();
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "window"
            | "the window"
            | "this window"
            | "that window"
            | "it"
            | "app"
            | "the app"
            | "this app"
            | "application"
            | "the application"
            | "this application"
            | "current window"
            | "the current window"
            | "active window"
            | "the active window"
            | "front window"
            | "the front window"
            | "current app"
            | "the current app"
            | "current application"
            | "the current application"
    ) {
        return Some(String::new());
    }
    if matches!(
        low.as_str(),
        "browser" | "the browser" | "my browser" | "web browser" | "the web browser"
    ) {
        return Some("browser".into());
    }
    let mut name = low.as_str();
    for prefix in ["the ", "my ", "this "] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.trim();
        }
    }
    if name.is_empty() || is_self_app_alias(name) {
        return None;
    }
    if let Some(stripped) = name
        .strip_suffix(" window")
        .or_else(|| name.strip_suffix(" app"))
        .or_else(|| name.strip_suffix(" application"))
        .or_else(|| name.strip_suffix(" screen"))
    {
        let s = stripped.trim();
        if !s.is_empty() {
            name = s;
        }
    }
    if matches!(name, "window" | "app" | "application" | "it" | "this" | "that") {
        return Some(String::new());
    }
    if matches!(name, "browser" | "web browser") {
        return Some("browser".into());
    }
    if known_site_url(name).is_some()
        || known_desktop_app(name).is_some()
        || known_app_canonical(name).is_some()
    {
        return Some(name.to_string());
    }
    if name.len() >= 4 {
        if let Some(catalog) = apps {
            if let Some(best) = catalog.search(Some(name), 1).into_iter().next() {
                let best_low = best.name.to_ascii_lowercase();
                let clean_prefix = best_low == name
                    || best_low
                        .strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('-'));
                if clean_prefix && !is_self_app_alias(&best_low) {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

fn split_target_and_tail<'a>(rest: &'a str, preps: &[&str]) -> Option<(&'a str, &'a str)> {
    for prep in preps {
        if let Some(tail) = rest.strip_prefix(prep) {
            return Some(("", tail));
        }
        if let Some(pos) = rest.find(prep) {
            let head = rest[..pos].trim();
            let tail = rest[pos + prep.len()..].trim();
            if !head.is_empty() && !tail.is_empty() {
                return Some((head, tail));
            }
        }
    }
    None
}

fn parse_display_move(rest: &str, apps: Option<&AppCatalog>) -> Option<(&'static str, String)> {
    let (title_raw, tail) = split_target_and_tail(rest, &[" to ", " onto ", " on "])?;
    let title = if title_raw.is_empty() {
        // "move to the next display" acts on the current window ("") — but never the
        // "move the file..." phrasing, which has a non-empty head that must resolve above.
        String::new()
    } else {
        window_target(title_raw, apps)?
    };
    let mut t = tail.trim().to_ascii_lowercase();
    for prefix in ["the ", "my "] {
        if let Some(stripped) = t.strip_prefix(prefix) {
            t = stripped.to_string();
        }
    }
    for suffix in [" display", " monitor", " screen"] {
        if let Some(stripped) = t.strip_suffix(suffix) {
            t = stripped.to_string();
        }
    }
    match t.as_str() {
        "next" | "other" | "second" | "another" => Some(("next-display", title)),
        "previous" | "prev" | "last" | "first" => Some(("previous-display", title)),
        _ => None,
    }
}

fn placement_action(placement: rashy_cursor::Placement) -> &'static str {
    placement.as_str()
}

fn parse_snap_move(rest: &str, apps: Option<&AppCatalog>) -> Option<(&'static str, String)> {
    if let Some((title_raw, tail)) = split_target_and_tail(
        rest,
        &[" to ", " onto ", " on ", " into ", " in ", " at "],
    ) {
        let title = window_target(title_raw, apps)?;
        let mut tail = tail.trim().to_ascii_lowercase();
        for prefix in ["the ", "my "] {
            if let Some(stripped) = tail.strip_prefix(prefix) {
                tail = stripped.to_string();
            }
        }
        let placement = rashy_cursor::Placement::parse(&tail)?;
        return Some((placement_action(placement), title));
    }
    // Direct form without a preposition: "snap the browser left", "put chrome bottom right".
    for (idx, _) in rest.match_indices(' ') {
        let head = rest[..idx].trim();
        let tail = rest[idx + 1..].trim();
        if let Some(placement) = rashy_cursor::Placement::parse(tail) {
            if let Some(title) = window_target(head, apps) {
                return Some((placement_action(placement), title));
            }
        }
    }
    None
}

/// Instant <20ms local OS-window / app / media verbs that skip the model entirely.
fn instant_window_or_media(cmd: &str, apps: Option<&AppCatalog>) -> Option<(&'static str, Value)> {
    let mut c = cmd.trim();
    for suffix in [" please", " now", " for me"] {
        if let Some(head) = c.strip_suffix(suffix) {
            c = head.trim_end();
        }
    }
    let wc = |action: &str, title: String| {
        Some(("window_control", json!({"action": action, "title": title})))
    };
    let hot = |keys: &str| Some(("hotkey", json!({"keys": keys})));

    match c {
        "play" | "resume" | "play the video" | "play video" | "play the music" | "play music"
        | "play the song" | "play song" | "play the track" | "resume the video"
        | "resume playback" | "continue playback" | "play/pause" | "play pause"
        | "toggle playback" | "pause" | "pause the video" | "pause video" | "pause the music"
        | "pause music" | "pause the song" | "pause song" | "pause the track" | "pause playback" => {
            return hot("media_play_pause")
        }
        "mute" | "mute the volume" | "mute volume" | "mute audio" | "mute the audio" | "mute sound"
        | "mute the sound" | "silence" => return hot("mute"),
        "next track" | "next song" | "skip track" | "skip this song" | "skip this track" => {
            return hot("media_next")
        }
        "previous track" | "previous song" | "prev track" | "prev song" | "last song"
        | "go back a track" | "back a track" => return hot("media_prev"),
        _ => {}
    }

    if let Some(rest) = c.strip_prefix("minimize ").or_else(|| c.strip_prefix("minimise ")) {
        let title = window_target(rest, apps)?;
        return wc("minimize", title);
    }
    if let Some(rest) = c.strip_prefix("maximize ").or_else(|| c.strip_prefix("maximise ")) {
        let title = window_target(rest, apps)?;
        return wc("maximize", title);
    }
    if let Some(rest) = c
        .strip_prefix("restore ")
        .or_else(|| c.strip_prefix("unminimize "))
        .or_else(|| c.strip_prefix("unminimise "))
    {
        let title = window_target(rest, apps)?;
        return wc("restore", title);
    }

    for p in [
        "exit full screen",
        "exit fullscreen",
        "exit full-screen",
        "leave full screen",
        "leave fullscreen",
        "stop full screen",
        "stop fullscreen",
    ] {
        if c == p {
            return wc("exit-fullscreen", String::new());
        }
        if let Some(rest) = c.strip_prefix(p).and_then(|r| r.strip_prefix(' ')) {
            let title = window_target(rest, apps)?;
            return wc("exit-fullscreen", title);
        }
    }
    for p in [
        "full screen",
        "fullscreen",
        "full-screen",
        "go full screen",
        "go fullscreen",
        "enter full screen",
        "enter fullscreen",
        "switch to full screen",
        "switch to fullscreen",
    ] {
        if c == p {
            return wc("fullscreen", String::new());
        }
        if let Some(rest) = c.strip_prefix(p).and_then(|r| r.strip_prefix(' ')) {
            let title = window_target(rest, apps)?;
            return wc("fullscreen", title);
        }
    }
    if let Some(head) = c
        .strip_suffix(" full screen")
        .or_else(|| c.strip_suffix(" fullscreen"))
    {
        let mut head = head.trim();
        for prefix in ["make ", "put ", "take ", "set ", "toggle "] {
            if let Some(rest) = head.strip_prefix(prefix) {
                head = rest.trim();
            }
        }
        if let Some(rest) = head
            .strip_suffix(" in")
            .or_else(|| head.strip_suffix(" to"))
        {
            head = rest.trim();
        }
        if let Some(title) = window_target(head, apps) {
            return wc("fullscreen", title);
        }
    }

    if let Some(rest) = c.strip_prefix("centre ").or_else(|| c.strip_prefix("center ")) {
        let title = window_target(rest, apps)?;
        return wc("center", title);
    }
    if matches!(c, "centre" | "center") {
        return wc("center", String::new());
    }

    if let Some(rest) = c.strip_prefix("hide ") {
        let title = window_target(rest, apps)?;
        return wc("hide", title);
    }
    if let Some(rest) = c
        .strip_prefix("force quit ")
        .or_else(|| c.strip_prefix("quit "))
    {
        let rest = rest.trim();
        let title = window_target(rest, apps)?;
        // Never route a bare/ambiguous "quit it": require a resolved named app or "the app".
        let generic_app = matches!(
            rest,
            "the app"
                | "this app"
                | "the current app"
                | "current app"
                | "the application"
                | "this application"
                | "the current application"
        );
        if title.is_empty() && !generic_app {
            return None;
        }
        return wc("quit", title);
    }
    if let Some(rest) = c.strip_prefix("close ") {
        let title = window_target(rest, apps)?;
        return wc("close", title);
    }

    for verb in ["move ", "put ", "snap ", "send ", "drag ", "shift "] {
        if let Some(rest) = c.strip_prefix(verb) {
            let rest = rest.trim();
            if let Some((action, title)) = parse_display_move(rest, apps) {
                return wc(action, title);
            }
            if let Some((action, title)) = parse_snap_move(rest, apps) {
                return wc(action, title);
            }
        }
    }
    None
}

/// Instant YouTube deep-search launcher: turns `"open skydive's launch video on youtube"`,
/// `"play lofi beats on youtube"`, `"put a youtube video about rust"`, or `"search youtube for X"`
/// directly into `open_url("https://www.youtube.com/results?search_query=...")` with zero wasted
/// screenshot/list_apps turns. When the user asked to open/play/watch/put a video, sets
/// `has_trailing_clause = true` so the LLM immediately clicks the matching `/watch?v=` result.
fn youtube_search_launch(goal: &str, is_final: bool) -> Option<LocalLaunch> {
    let cmd = command(goal);
    let (query, should_open_video) = if let Some(q) = cmd
        .strip_prefix("search youtube for ")
        .or_else(|| cmd.strip_prefix("search on youtube for "))
        .or_else(|| cmd.strip_prefix("search youtube "))
    {
        if !is_final {
            return None;
        }
        (q.trim(), false)
    } else if let Some(head) = cmd
        .strip_suffix(" on youtube")
        .or_else(|| cmd.strip_suffix(" in youtube"))
    {
        let q = head
            .strip_prefix("open ")
            .or_else(|| head.strip_prefix("play "))
            .or_else(|| head.strip_prefix("watch "))
            .or_else(|| head.strip_prefix("put on "))
            .or_else(|| head.strip_prefix("put "))
            .or_else(|| head.strip_prefix("find "))
            .or_else(|| head.strip_prefix("look up "))
            .or_else(|| head.strip_prefix("pull up "))?
            .trim();
        (q, true)
    } else if is_final {
        let rest = cmd
            .strip_prefix("open ")
            .or_else(|| cmd.strip_prefix("play "))
            .or_else(|| cmd.strip_prefix("watch "))
            .or_else(|| cmd.strip_prefix("put on "))
            .or_else(|| cmd.strip_prefix("put "))?;
        let after_yt = rest
            .strip_prefix("a youtube video ")
            .or_else(|| rest.strip_prefix("youtube video "))
            .or_else(|| rest.strip_prefix("a yt video "))
            .or_else(|| rest.strip_prefix("yt video "))?;
        let q = after_yt
            .strip_prefix("of ")
            .or_else(|| after_yt.strip_prefix("about "))
            .or_else(|| after_yt.strip_prefix("on "))
            .or_else(|| after_yt.strip_prefix("for "))
            .unwrap_or(after_yt)
            .trim();
        (q, true)
    } else {
        return None;
    };

    let clean = query
        .trim_start_matches("a ")
        .trim_start_matches("the ")
        .trim();
    if clean.len() < 2 || matches!(clean, "video" | "videos" | "music" | "something" | "this" | "that" | "it") {
        return None;
    }

    let url = format!(
        "https://www.youtube.com/results?search_query={}",
        encode_query_param(clean)
    );
    Some(LocalLaunch {
        tool: "open_url",
        args: json!({"url": url}),
        has_trailing_clause: should_open_video || !is_final,
    })
}

/// Instant mid-sentence launcher for action-in-app phrases like `"make it in blender"`,
/// `"play krillion for me"`, or `"play chess against the bot"` so the target app/game opens
/// immediately (<25ms) while the LLM plans the task!
fn action_in_target_launch(goal: &str) -> Option<LocalLaunch> {
    let cmd = command(goal);
    if cmd.ends_with(" in blender") || cmd.starts_with("make a ") && cmd.contains(" in blender") {
        return Some(LocalLaunch {
            tool: "open_app",
            args: json!({"app": "blender"}),
            has_trailing_clause: true,
        });
    }
    if [
        "play krillion",
        "play krillian",
        "play krilion",
        "play krilian",
        "play grillian",
    ]
    .iter()
    .any(|p| cmd == *p || cmd.starts_with(&format!("{p} ")))
    {
        return Some(LocalLaunch {
            tool: "switch_tab",
            args: json!({"target": "krillion", "fallback_url": "https://krillion.io/"}),
            has_trailing_clause: true,
        });
    }
    if cmd.starts_with("play chess") || (cmd.contains("chess.com") && cmd.contains("checkmate")) {
        return Some(LocalLaunch {
            tool: "switch_tab",
            args: json!({"target": "chess", "fallback_url": "https://www.chess.com/play/computer"}),
            has_trailing_clause: true,
        });
    }
    if cmd.starts_with("play tic tac toe")
        || cmd.starts_with("play tic-tac-toe")
        || cmd.starts_with("play tictactoe")
    {
        return Some(LocalLaunch {
            tool: "open_url",
            args: json!({"url": "https://www.google.com/search?q=tic+tac+toe"}),
            has_trailing_clause: true,
        });
    }
    None
}

fn encode_query_param(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut prev_space = false;
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
                prev_space = false;
            }
            b' ' | b'\t' | b'\n' | b'\r' => {
                if !prev_space && !out.is_empty() {
                    out.push('+');
                    prev_space = true;
                }
            }
            other => {
                out.push_str(&format!("%{:02X}", other));
                prev_space = false;
            }
        }
    }
    while out.ends_with('+') {
        out.pop();
    }
    out
}

/// Instant <15ms fast-path for `"open (my) file explorer and go to downloads/desktop/documents"`
/// and `"search <query> on google"` / `"google <query>"` (when final).
fn direct_folder_or_web_search(goal: &str, is_final: bool) -> Option<LocalLaunch> {
    let cmd = command(goal);
    for (needle, folder) in [
        ("go to downloads", "Downloads"),
        ("to downloads", "Downloads"),
        ("go to desktop", "Desktop"),
        ("go to documents", "Documents"),
        ("go to pictures", "Pictures"),
        ("go to videos", "Videos"),
    ] {
        if cmd.contains("explorer") && cmd.ends_with(needle) {
            return Some(LocalLaunch {
                tool: "open_path",
                args: json!({"path": folder}),
                has_trailing_clause: !is_final,
            });
        }
    }
    if is_final {
        let google_q = cmd
            .strip_prefix("google ")
            .or_else(|| cmd.strip_prefix("search google for "))
            .or_else(|| cmd.strip_prefix("search on google for "))
            .or_else(|| {
                cmd.strip_suffix(" on google").and_then(|h| {
                    h.strip_prefix("search ")
                        .or_else(|| h.strip_prefix("search for "))
                        .or_else(|| h.strip_prefix("look up "))
                })
            });
        if let Some(q) = google_q.map(str::trim).filter(|q| q.len() >= 2) {
            return Some(LocalLaunch {
                tool: "open_url",
                args: json!({"url": format!("https://www.google.com/search?q={}", encode_query_param(q))}),
                has_trailing_clause: false,
            });
        }
    }
    None
}

/// Dispatches unambiguous launches immediately — including mid-sentence prefixes like
/// "open google docs and", "open calculator and", or "open blender, delete the cube"
/// so the browser or desktop app opens in <25ms WHILE the user keeps speaking!
pub fn early_launch(input: &rashy_core::SteerEvent, apps: Option<&AppCatalog>) -> Option<LocalLaunch> {
    if let Some(special) = direct_folder_or_web_search(&input.text, input.is_final) {
        return Some(special);
    }
    if let Some((tool, args)) = launch_with_catalog_state(&input.text, input.is_final, apps) {
        return Some(LocalLaunch {
            tool,
            args,
            has_trailing_clause: !input.is_final,
        });
    }
    if let Some(yt) = youtube_search_launch(&input.text, input.is_final) {
        return Some(yt);
    }
    if let Some(act) = action_in_target_launch(&input.text) {
        return Some(act);
    }
    let raw = input.text.trim().trim_end_matches(['.', '!', '?']);
    let low = raw.to_ascii_lowercase();

    // 1. Trailing conjunction (works even on a paused partial like "Open Calculator and")
    for suffix in [
        " and", " then", " а потом", " и потом", " и", " потом", " затем", " وبعدين",
        " وبعد ذلك", " ثم", " و", ",", "،",
    ] {
        if let Some(head) = low.strip_suffix(suffix) {
            let head_raw = &raw[..head.len()];
            if let Some((tool, args)) =
                launch_with_catalog_state(head_raw.trim_end_matches([',', '،']), false, apps)
            {
                return Some(LocalLaunch {
                    tool,
                    args,
                    has_trailing_clause: true,
                });
            }
        }
    }
    // 2. Multi-clause sentence: "open google docs and type what's up" / "go back to whatsapp and message saim"
    for sep in [
        " and ", " then ", " а потом ", " и потом ", " и ", " потом ", " затем ", " وبعدين ",
        " وبعد ذلك ", " ثم ", " و ", ", ", "، ",
    ] {
        if let Some(pos) = low.find(sep) {
            let head_raw = &raw[..pos];
            let tail = &raw[pos + sep.len()..];
            if !tail.trim().is_empty() {
                if let Some((tool, args)) =
                    launch_with_catalog_state(head_raw.trim_end_matches([',', '،']), input.is_final, apps)
                {
                    return Some(LocalLaunch {
                        tool,
                        args,
                        has_trailing_clause: true,
                    });
                }
            }
        }
    }
    None
}

/// Location questions point to an existing control or text. Preserve filenames and punctuation.
pub(crate) fn location_query(goal: &str) -> Option<String> {
    let cmd = command(goal);
    let mut q = ["point where ", "point out where ", "show me where ", "show where ", "where exactly is ", "where is ",
        "where's ", "where’s ", "where can i find ", "where does it say ", "point out ",
        "point to ", "highlight ", "locate ", "find on screen "]
        .iter().find_map(|prefix| cmd.strip_prefix(prefix))?.trim();
    for suffix in [" please", " on my screen", " on the screen", " on this page", " on screen",
        " written", " located", " shown", " is", " appears"] {
        q = q.strip_suffix(suffix).unwrap_or(q).trim();
    }
    for prefix in ["is ", "it says ", "it reads ", "i can find ", "i can see ", "the ", "number of ", "file named ",
        "file called ", "file ", "words ", "word ", "phrase ", "text "] {
        q = q.strip_prefix(prefix).unwrap_or(q).trim();
    }
    for suffix in [" on this repo", " on this repository", " file", " button", " link"] {
        q = q.strip_suffix(suffix).unwrap_or(q).trim();
    }
    let q = q.trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
    (!q.is_empty()).then(|| q.to_lowercase())
}

fn contains_phrase(text: &str, q: &str) -> bool {
    text.match_indices(q).any(|(i, _)| {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        !text[..i].chars().next_back().is_some_and(is_word)
            && !text[i + q.len()..].chars().next().is_some_and(is_word)
    })
}

pub(crate) fn point_out(goal: &str, snap: &UiSnapshot) -> Option<LocalLaunch> {
    let q = location_query(goal)?;
    let repo_stars = q == "stars" && snap.nodes.iter().any(|n| n.role == "doc"
        && n.value.as_deref().is_some_and(|v| v.starts_with("https://github.com/")));
    let mut best = 0;
    let mut hit = None;
    for node in &snap.nodes {
        if node.rect.is_empty() || matches!(node.role.as_str(), "doc" | "window" | "pane") {
            continue;
        }
        let mut score = 0;
        if repo_stars && node.role == "btn" && ["star ", "unstar "].iter()
            .any(|p| node.name.to_ascii_lowercase().starts_with(p)) && node.name.contains('/') {
            score = 3;
        }
        for field in [node.name.as_str(), node.value.as_deref().unwrap_or("")] {
            let text = field.trim().to_lowercase();
            if text == q {
                score = 2;
                break;
            }
            // Never silently select the wrong file by matching a prefix like setup.exe.bak.
            if !q.contains('.') && q.chars().count() >= 3 && contains_phrase(&text, &q) {
                score = 1;
            }
        }
        if score > best {
            best = score;
            hit = Some(node);
        } else if score == best && hit.is_some_and(|n| n.rect != node.rect) {
            hit = None;
        }
    }
    let node = hit?;
    let label = if best == 2 && node.name.eq_ignore_ascii_case(&q) {
        node.name.as_str()
    } else { &q };
    Some(LocalLaunch {
        tool: "annotate_screen",
        args: json!({"id": node.id, "label": label, "arrow": false}),
        has_trailing_clause: false,
    })
}

/// Contextual `"more down"` / `"more up"` / `"a bit more"` fast-path (D4.3 §1):
/// ONLY fires when a recently verified scroll panel exists in the same document & window!
/// Outside that context, returns `None` so ambiguous phrases never scroll randomly.
pub(crate) fn contextual_scroll_followup(
    goal: &str,
    verified: Option<&crate::task_record::VerifiedScrollTarget>,
) -> Option<LocalLaunch> {
    let target = verified?;
    let cmd = command(goal);
    let (dir, amount) = match cmd.as_str() {
        "more down" | "down more" | "further down" | "keep going down" | "keep scrolling down" => {
            ("down", 6)
        }
        "a bit more down" | "a little more down" | "slightly more down" => ("down", 4),
        "more up" | "up more" | "further up" | "keep going up" | "keep scrolling up" => ("up", 6),
        "a bit more up" | "a little more up" | "slightly more up" => ("up", 4),
        "more" | "scroll more" | "keep scrolling" | "a bit more" => {
            (target.last_direction.as_str(), 5)
        }
        _ => return None,
    };
    Some(LocalLaunch {
        tool: "scroll",
        args: json!({
            "direction": dir,
            "amount": amount,
            "x": target.point_x,
            "y": target.point_y,
            "require_panel": true
        }),
        has_trailing_clause: false,
    })
}

/// Resolves a unique, enabled, safe menu link locally (D4.3 §2) — e.g. `"Click my profile."`
/// or `"My profile"` or `"Open my profile"` matching `"Your profile"` inside an open menu
/// with ZERO planner calls! Never matches consequential controls (`Sign out`, `Delete`, `Send`).
pub(crate) fn competing_menu_scopes(goal: &str, snap: &UiSnapshot) -> bool {
    let has_competing = |candidate: &str| {
        let Some(hit) = click_unique_menu_link(candidate, snap) else { return false };
        let label = hit.args["name"].as_str().unwrap_or("").to_lowercase();
        !label.is_empty() && snap.nodes.iter().any(|n| {
            n.is_enabled && !n.rect.is_empty() && matches!(n.role.as_str(), "link" | "btn" | "menu" | "tab")
                && !n.name.eq_ignore_ascii_case(&label)
                && contains_phrase(&n.name.to_lowercase(), &label)
        })
    };
    if has_competing(goal) {
        return true;
    }
    // Hold mid-sentence scope qualifiers (e.g. "Can you click insights for this latest?")
    // locally until the utterance finalizes instead of starting a planner turn mid-phrase.
    let cmd = command(goal);
    for sep in [" for ", " on ", " of ", " in ", " under "] {
        if let Some((prefix, tail)) = cmd.split_once(sep) {
            if !tail.trim().is_empty() && has_competing(prefix) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn navigation_reached(goal: &str, snap: &UiSnapshot) -> bool {
    let Some(url) = snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref()) else {
        return false;
    };
    let cmd = command(goal);
    let path = url.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    if matches!(cmd.as_str(), "open youtube" | "go to youtube") {
        return matches!(path, "https://www.youtube.com" | "https://youtube.com");
    }
    if matches!(cmd.as_str(), "go to my profile" | "click my profile" | "open my profile") {
        // Confirm profile layout as well as the single-component URL. Never infer
        // the current user's identity from a repository owner for dispatch.
        return path.strip_prefix("https://github.com/").is_some_and(|s| !s.is_empty() && !s.contains('/'))
            && snap.nodes.iter().any(|n| n.name.eq_ignore_ascii_case("Edit profile")
                || n.name.eq_ignore_ascii_case("Drag to reorder"));
    }
    latest_video_goal(&cmd) && path.starts_with("https://studio.youtube.com/video/")
        && path.contains("/analytics")
}

fn latest_video_goal(cmd: &str) -> bool {
    let Some(target) = cmd.strip_prefix("click ").or_else(|| cmd.strip_prefix("open "))
        .or_else(|| cmd.strip_prefix("go to ")) else { return false };
    matches!(target, "insights for this latest performing video" | "insights for this latest video"
        | "insights for the latest video" | "insights for my latest video" | "latest video insights"
        | "insights for this latest performance video" | "insights for the latest performing video")
}

pub(crate) fn latest_video_insights(goal: &str, snap: &UiSnapshot) -> Option<LocalLaunch> {
    let cmd = command(goal);
    if !latest_video_goal(&cmd) { return None; }
    let header = snap.nodes.iter().position(|n| n.name.eq_ignore_ascii_case("Latest video performance"))?;
    let mut links = snap.nodes.iter().enumerate().filter(|(_, n)| {
        n.role == "link" && n.name.eq_ignore_ascii_case("Go to video insights") && n.is_enabled
            && !n.is_protected && !n.rect.is_empty()
            && n.value.as_deref().is_some_and(|v| v.starts_with("https://studio.youtube.com/video/") && v.contains("/analytics/"))
    });
    let (pos, link) = links.next()?;
    if links.next().is_some() || pos <= header || pos - header > 20 { return None; }
    Some(LocalLaunch { tool: "click", args: json!({"id":link.id,"name":link.name}), has_trailing_clause: false })
}

pub(crate) fn click_unique_menu_link(goal: &str, snap: &UiSnapshot) -> Option<LocalLaunch> {
    let cmd = command(goal);
    let raw = cmd
        .strip_prefix("click on ")
        .or_else(|| cmd.strip_prefix("click the "))
        .or_else(|| cmd.strip_prefix("click "))
        .or_else(|| cmd.strip_prefix("open the "))
        .or_else(|| cmd.strip_prefix("open "))
        .or_else(|| cmd.strip_prefix("go to the "))
        .or_else(|| cmd.strip_prefix("go to "))
        .or_else(|| cmd.strip_prefix("show me "))
        .or_else(|| cmd.strip_prefix("show "))
        .unwrap_or(&cmd)
        .trim();
    if raw.len() < 4 || raw.contains(" and ") || raw.contains(" then ") {
        return None;
    }
    let clean_target = raw
        .strip_suffix(" link")
        .or_else(|| raw.strip_suffix(" page"))
        .or_else(|| raw.strip_suffix(" menu"))
        .unwrap_or(raw)
        .trim();
    let alt_your = clean_target
        .strip_prefix("my ")
        .map(|rest| format!("your {rest}"));
    let alt_bare = clean_target
        .strip_prefix("my ")
        .or_else(|| clean_target.strip_prefix("your "))
        .map(str::to_string);

    let matches_label = |label: &str| -> bool {
        let l = label.trim().to_ascii_lowercase();
        if l.is_empty() {
            return false;
        }
        if l == clean_target {
            return true;
        }
        if alt_your.as_deref() == Some(l.as_str()) {
            return true;
        }
        if let Some(ref bare) = alt_bare {
            if bare.len() >= 5 && (l == *bare || l == format!("your {bare}") || l == format!("my {bare}")) {
                return true;
            }
        }
        false
    };

    // First look strictly inside open menu overlays (`UiLayer::Menu`)!
    let menu_hits: Vec<&rashy_uia::UiNode> = snap
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.layer, Some(rashy_uia::UiLayer::Menu))
                && matches!(n.role.as_str(), "link" | "menu" | "item" | "btn")
                && n.is_enabled
                && !n.is_protected
                && !n.rect.is_empty()
                && matches_label(&n.name)
        })
        .collect();
    if menu_hits.len() == 1 {
        let node = menu_hits[0];
        let args = json!({"id": node.id, "name": node.name});
        if !rashy_providers::is_consequential_step("click", &args) {
            return Some(LocalLaunch {
                tool: "click",
                args,
                has_trailing_clause: false,
            });
        }
    }
    None
}

/// Zero-LLM local click when a finalized spoken/typed command directly names a unique
/// visible enabled UIA button (e.g. `"show full message"`, `"click show full message"`).
pub(crate) fn click_visible_button(goal: &str, snap: &UiSnapshot) -> Option<LocalLaunch> {
    let cmd = command(goal);
    let raw = cmd
        .strip_prefix("click on ")
        .or_else(|| cmd.strip_prefix("click the "))
        .or_else(|| cmd.strip_prefix("click "))
        .or_else(|| cmd.strip_prefix("press the "))
        .or_else(|| cmd.strip_prefix("press "))
        .or_else(|| cmd.strip_prefix("tap the "))
        .or_else(|| cmd.strip_prefix("tap "))
        .unwrap_or(&cmd)
        .trim();
    let target = raw
        .strip_suffix(" button")
        .or_else(|| raw.strip_suffix(" btn"))
        .unwrap_or(raw)
        .trim();
    if target.len() < 4 || target.contains(" and ") || target.contains(" then ") {
        return None;
    }
    let mut matches = snap.nodes.iter().filter(|n| {
        matches!(n.role.as_str(), "btn" | "link" | "tab")
            && n.is_enabled
            && !n.is_protected
            && !n.rect.is_empty()
            && n.name.trim().eq_ignore_ascii_case(target)
    });
    let node = matches.next()?;
    // Must be unique and non-consequential so Send/Delete/Submit still go through full safety gates
    if matches.next().is_some() {
        return None;
    }
    let args = json!({"id": node.id, "name": node.name});
    if rashy_providers::is_consequential_step("click", &args) {
        return None;
    }
    Some(LocalLaunch {
        tool: "click",
        args,
        has_trailing_clause: false,
    })
}

pub fn playback(goal: &str, snap: &UiSnapshot) -> Option<(&'static str, Value)> {
    let cmd = command(goal);
    let is_youtube_watch = snap.nodes.iter().any(|n| {
        n.role == "doc"
            && n.value
                .as_deref()
                .is_some_and(|url| url.starts_with("https://www.youtube.com/watch?"))
    });
    let is_media_window = is_youtube_watch || {
        let t = snap.window.title.to_ascii_lowercase();
        let p = snap.window.process_name.to_ascii_lowercase();
        [
            "youtube",
            "spotify",
            "netflix",
            "twitch",
            "vlc",
            "media player",
            "prime video",
            "disney+",
            "soundcloud",
        ]
        .iter()
        .any(|k| t.contains(k) || p.contains(k))
    };

    // Helper: click an unambiguous UIA button matching any of the prefixes on YouTube watch
    let find_yt_btn = |prefixes: &[&str]| -> Option<(&'static str, Value)> {
        if !is_youtube_watch {
            return None;
        }
        let mut matches = snap.nodes.iter().filter(|n| {
            n.role == "btn"
                && n.is_enabled
                && prefixes.iter().any(|p| n.name.eq_ignore_ascii_case(p))
        });
        let first = matches.next()?;
        matches
            .next()
            .is_none()
            .then(|| ("click", json!({"id": first.id})))
    };

    match cmd.as_str() {
        "pause" | "pause it" | "pause video" | "pause the video" | "pause this video"
        | "pause music" | "pause the music" => {
            if let Some(hit) = find_yt_btn(&["Pause (k)", "Pause keyboard shortcut k"]) {
                return Some(hit);
            }
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "k"})));
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "media_play_pause"})))
        }
        "play" | "play it" | "play video" | "play the video" | "play this video"
        | "resume" | "resume video" | "resume the video" | "resume music" | "unpause" => {
            if let Some(hit) = find_yt_btn(&["Play (k)", "Play keyboard shortcut k"]) {
                return Some(hit);
            }
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "k"})));
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "media_play_pause"})))
        }
        "mute" | "mute it" | "mute video" | "mute the video" => {
            if let Some(hit) = find_yt_btn(&["Mute (m)", "Mute keyboard shortcut m"]) {
                return Some(hit);
            }
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "m"})));
            }
            Some(("hotkey", json!({"keys": "volume_mute"})))
        }
        "unmute" | "unmute it" | "unmute video" | "unmute the video" => {
            if let Some(hit) = find_yt_btn(&["Unmute (m)", "Unmute keyboard shortcut m"]) {
                return Some(hit);
            }
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "m"})));
            }
            Some(("hotkey", json!({"keys": "volume_mute"})))
        }
        "fullscreen" | "full screen" | "make it fullscreen" | "make it full screen" => {
            if let Some(hit) = find_yt_btn(&["Full screen (f)", "Full screen keyboard shortcut f"]) {
                return Some(hit);
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "f"})))
        }
        "exit fullscreen" | "exit full screen" | "leave fullscreen" => {
            if let Some(hit) = find_yt_btn(&["Exit full screen (f)", "Exit full screen keyboard shortcut f"]) {
                return Some(hit);
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "escape"})))
        }
        "skip forward" | "fast forward" | "forward 10 seconds" | "skip 10 seconds" => {
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "l"})));
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "right"})))
        }
        "rewind" | "skip back" | "go back 10 seconds" | "rewind 10 seconds" => {
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "j"})));
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "left"})))
        }
        "next video" => {
            if is_youtube_watch {
                return Some(("hotkey", json!({"keys": "shift+n"})));
            }
            is_media_window.then(|| ("hotkey", json!({"keys": "media_next"})))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn location_questions_highlight_one_visible_match_without_opening_it() {
        let make = |name: &str, top| serde_json::from_value::<rashy_uia::UiNode>(json!({
            "id": format!("e{top}"), "role":"item", "name":name, "actions":[],
            "rect":{"left":12, "top":top, "right":252, "bottom":top+24}
        })).unwrap();
        let mut snap = UiSnapshot::default();
        snap.nodes.push(make("Report.pdf", 10));
        snap.nodes.push(make("Report.pdf.bak", 40));
        snap.nodes.push(make("Your payment is due on Friday", 70));
        for goal in ["Show me where the file Report.pdf is", "Where is report.pdf?",
            "Can you point to the Report.pdf file?"] {
            let launch = point_out(goal, &snap).unwrap();
            assert_eq!(launch.tool, "annotate_screen");
            assert_eq!(launch.args["id"], "e10");
        }
        for goal in ["Where is 'payment' written?", "Show me where it says payment is due",
            "Show me where payment is written",
            "Where does it say Friday?"] {
            assert_eq!(point_out(goal, &snap).unwrap().args["id"], "e70");
        }
        snap.nodes.push(make("Payment history", 100));
        for goal in ["Where is payment written", "Where is pay", "Open Report.pdf",
            "Where is missing.pdf", "Show me where report.pdf is and open it"] {
            assert!(point_out(goal, &snap).is_none(), "{goal}");
        }
    }

    #[test]
    fn launch_at_a_clear_clause_boundary() {
        use rashy_core::SteerEvent;
        let partial = |text| SteerEvent::voice_partial(text, text, 3);
        let final_ev = |text| SteerEvent::voice_final(text, 6);

        let yt = early_launch(&partial("Open YouTube and"), None).unwrap();
        assert_eq!((yt.tool, yt.args), launch("Open YouTube").unwrap());
        assert!(yt.has_trailing_clause);

        let docs_mid = early_launch(&partial("Uh, can you open Google Docs and"), None).unwrap();
        assert_eq!(docs_mid.tool, "open_url");
        assert_eq!(docs_mid.args["url"], "https://docs.new");
        assert!(docs_mid.has_trailing_clause);

        let docs_full = early_launch(&final_ev("Open docs and type what's up"), None).unwrap();
        assert_eq!(docs_full.tool, "open_url");
        assert_eq!(docs_full.args["url"], "https://docs.new");
        assert!(docs_full.has_trailing_clause);

        let blender_comma = early_launch(&final_ev("Open Blender, delete the cube"), None).unwrap();
        assert_eq!(blender_comma.tool, "open_app");
        assert_eq!(blender_comma.args["app"], "blender");
        assert!(blender_comma.has_trailing_clause);

        let file_url = early_launch(
            &final_ev("Open file:///C:/Temp/Form.html and fill Full Name"),
            None,
        )
        .unwrap();
        assert_eq!(file_url.tool, "open_url");
        assert_eq!(file_url.args["url"], "file:///C:/Temp/Form.html");
        assert!(file_url.has_trailing_clause);

        assert!(early_launch(&partial("Open YouTube Music"), None).is_none());
        assert!(early_launch(&partial("Open my account"), None).is_none());
        assert!(early_launch(&partial("Don't open YouTube"), None).is_none());
    }

    #[test]
    fn launch_only_exact_goals() {
        assert!(launch("Uh again you open Youtube.").is_some());
        assert_eq!(
            launch("Uh, can you open Google Docs.").unwrap().1["url"],
            "https://docs.new"
        );
        assert!(launch("open youtube and find music").is_none());
        assert!(launch("do not open YouTube").is_none());
        assert!(launch("open youtube.example").is_none());
        assert!(playback("pause it", &UiSnapshot::default()).is_none());
    }

    #[test]
    fn fast_paths_scroll_nav_and_youtube_video_queries() {
        use rashy_core::SteerEvent;
        let final_ev = |text| SteerEvent::voice_final(text, 6);
        let partial_ev = |text| SteerEvent::voice_partial(text, text, 4);

        let sc = early_launch(&final_ev("Can you scroll down?"), None).unwrap();
        assert_eq!(sc.tool, "scroll");
        assert_eq!(sc.args["direction"], "down");
        assert!(!sc.has_trailing_clause);

        let sc_up = early_launch(&final_ev("Please scroll back up."), None).unwrap();
        assert_eq!(sc_up.tool, "scroll");
        assert_eq!(sc_up.args["direction"], "up");
        assert_eq!(sc_up.args["amount"], 7);

        let sc_lot = early_launch(&final_ev("Scroll back up a lot"), None).unwrap();
        assert_eq!(sc_lot.args["amount"], 12);

        let yt = early_launch(&final_ev("Can you open sky dive's launch video on youtube?"), None).unwrap();
        assert_eq!(yt.tool, "open_url");
        assert_eq!(
            yt.args["url"],
            "https://www.youtube.com/results?search_query=sky+dive%27s+launch+video"
        );
        assert!(yt.has_trailing_clause);

        let yt_put = early_launch(&final_ev("Put a youtube video about rust async"), None).unwrap();
        assert_eq!(yt_put.tool, "open_url");
        assert_eq!(
            yt_put.args["url"],
            "https://www.youtube.com/results?search_query=rust+async"
        );
        assert!(yt_put.has_trailing_clause);

        let yt_search = early_launch(&final_ev("Search youtube for blender donut"), None).unwrap();
        assert_eq!(yt_search.tool, "open_url");
        assert!(!yt_search.has_trailing_clause);

        // Partial "Search youtube for..." waits until utterance finishes so query isn't cut off
        assert!(early_launch(&partial_ev("Search youtube for blender"), None).is_none());

        let back = early_launch(&final_ev("Go back"), None).unwrap();
        assert_eq!(back.tool, "hotkey");
        assert_eq!(back.args["keys"], BACK);

        let browser_q = early_launch(&final_ev("Can you open Krillian on my browser?"), None).unwrap();
        assert_eq!(browser_q.tool, "open_url");
        assert_eq!(browser_q.args["url"], "https://krillion.io/");
        assert!(!browser_q.has_trailing_clause);

        let browser_other = early_launch(&final_ev("Can you open zombocom on my browser?"), None).unwrap();
        assert_eq!(browser_other.tool, "open_url");
        assert_eq!(browser_other.args["url"], "https://www.google.com/search?q=zombocom");

        let excal = early_launch(&final_ev("Open excalidraw"), None).unwrap();
        assert_eq!(excal.args["url"], "https://excalidraw.com/");

        let bare = early_launch(&final_ev("Open krea.ai"), None).unwrap();
        assert_eq!(bare.args["url"], "https://krea.ai");

        let dl = early_launch(&final_ev("Can you open my file explorer and go to downloads"), None).unwrap();
        assert_eq!(dl.tool, "open_path");
        assert_eq!(dl.args["path"], "Downloads");
        assert!(!dl.has_trailing_clause);

        let chess = early_launch(&final_ev("Cool so can you go to chess.com"), None).unwrap();
        assert_eq!(chess.args["url"], "https://www.chess.com/");

        let li = early_launch(&final_ev("But can you open LinkedIn"), None).unwrap();
        assert_eq!(li.args["url"], "https://www.linkedin.com/");

        let g = early_launch(&final_ev("Search rust async on google"), None).unwrap();
        assert_eq!(g.args["url"], "https://www.google.com/search?q=rust+async");

        let br = early_launch(&final_ev("Ok, can you open my browser?"), None).unwrap();
        assert_eq!(br.tool, "window_control");
        assert_eq!(br.args["title"], "browser");

        let kr = early_launch(&final_ev("Can you open grillian in this."), None).unwrap();
        assert_eq!(kr.tool, "open_url");
        assert_eq!(kr.args["url"], "https://krillion.io/");
    }

    #[test]
    fn disambiguates_go_back_history_vs_go_back_to_target_and_blocks_partial_alt_left() {
        use rashy_core::SteerEvent;
        let partial = |text| SteerEvent::voice_partial(text, text, 3);
        let final_ev = |text| SteerEvent::voice_final(text, 5);

        // CRITICAL: Mid-sentence partial "Now go back." MUST NOT fire alt+left!
        assert!(early_launch(&partial("Now go back."), None).is_none());
        assert!(early_launch(&partial("Go back"), None).is_none());
        // Partial STT mishearing "Now go back to our screen" MUST NOT fire!
        assert!(early_launch(&partial("Now go back to our"), None).is_none());
        assert!(early_launch(&final_ev("Now go back to our screen"), None).is_none());

        // Finalized pure "Now go back." or "Go back to the previous page" DOES use alt+left
        let hist = early_launch(&final_ev("Now go back."), None).unwrap();
        assert_eq!(hist.tool, "hotkey");
        assert_eq!(hist.args["keys"], BACK);
        let prev_pg = early_launch(&final_ev("Go back to the previous page"), None).unwrap();
        assert_eq!(prev_pg.tool, "hotkey");
        assert_eq!(prev_pg.args["keys"], BACK);

        // "Now go back to WhatsApp." MUST route to switch_tab (never alt+left, never blind duplicate open_url!)
        let wa = early_launch(&final_ev("Now go back to WhatsApp."), None).unwrap();
        assert_eq!(wa.tool, "switch_tab");
        assert_eq!(wa.args["target"], "whatsapp");
        assert_eq!(wa.args["fallback_url"], "https://web.whatsapp.com/");
        assert!(!wa.has_trailing_clause);

        // Multi-clause "Go back to WhatsApp and message Saim" switches tab immediately and continues!
        let wa_multi = early_launch(&final_ev("Go back to WhatsApp and message Saim"), None).unwrap();
        assert_eq!(wa_multi.tool, "switch_tab");
        assert_eq!(wa_multi.args["target"], "whatsapp");
        assert!(wa_multi.has_trailing_clause);

        // Returning to desktop app or browser works too, and NEVER targets Rashy itself!
        let paint = early_launch(&final_ev("Switch back to Paint"), None).unwrap();
        assert_eq!(paint.tool, "switch_tab");
        assert_eq!(paint.args["fallback_app"], "paint");
        let br = early_launch(&final_ev("Go back to my browser"), None).unwrap();
        assert_eq!(br.tool, "window_control");
        assert_eq!(br.args["title"], "browser");
        assert!(early_launch(&final_ev("Go back to Rashy"), None).is_none());

        // Demo-grade generalized mid-sentence launches:
        let lofi = early_launch(&final_ev("Open lofi music in YouTube"), None).unwrap();
        assert_eq!(lofi.tool, "open_url");
        assert_eq!(lofi.args["url"], "https://www.youtube.com/results?search_query=lofi+music");
        assert!(lofi.has_trailing_clause);

        let bl = early_launch(&final_ev("Now make it in Blender"), None).unwrap();
        assert_eq!(bl.tool, "open_app");
        assert_eq!(bl.args["app"], "blender");
        assert!(bl.has_trailing_clause);

        let kr_play = early_launch(&final_ev("Play Krillion for me and guess the hardest things"), None).unwrap();
        assert_eq!(kr_play.tool, "switch_tab");
        assert_eq!(kr_play.args["target"], "krillion");
        assert!(kr_play.has_trailing_clause);

        // Single-letter "go to x" on partial speech must NOT launch x.com (prefix of "xcalidraw"!)
        assert!(early_launch(&partial("go to x"), None).is_none());
        let x_final = early_launch(&final_ev("go to x"), None).unwrap();
        assert_eq!(x_final.args["url"], "https://x.com/");
        let xcali = early_launch(&final_ev("go to xcalidraw"), None).unwrap();
        assert_eq!(xcali.args["url"], "https://excalidraw.com/");
        // Finalized bare well-known site ("LinkedIn.") fast-switches locally in <50ms!
        let bare_li = early_launch(&final_ev("LinkedIn."), None).unwrap();
        assert_eq!(bare_li.tool, "switch_tab");
        assert_eq!(bare_li.args["fallback_url"], "https://www.linkedin.com/");

        // Instant <20ms mini-actions (edit, zoom, tabs, scroll, volume, media)
        assert_eq!(early_launch(&final_ev("Undo"), None).unwrap().args["keys"], key("z"));
        assert_eq!(early_launch(&final_ev("Redo that"), None).unwrap().args["keys"], REDO);
        assert_eq!(early_launch(&final_ev("Copy that"), None).unwrap().args["keys"], key("c"));
        assert_eq!(early_launch(&final_ev("Paste here"), None).unwrap().args["keys"], key("v"));
        assert_eq!(early_launch(&final_ev("Zoom in"), None).unwrap().args["keys"], key("="));
        assert_eq!(early_launch(&final_ev("Next tab"), None).unwrap().args["keys"], "ctrl+tab");
        assert_eq!(early_launch(&final_ev("Page down"), None).unwrap().args["keys"], "pagedown");
        assert_eq!(early_launch(&final_ev("Volume up"), None).unwrap().args["keys"], "volume_up");

        // Playback mini-actions work across Spotify/YouTube/general media players
        let mut yt_snap = UiSnapshot::default();
        yt_snap.window.title = "Spotify".into();
        yt_snap.window.process_name = "Spotify.exe".into();
        assert_eq!(playback("Pause", &yt_snap).unwrap().1["keys"], "media_play_pause");
        assert_eq!(playback("Play", &yt_snap).unwrap().1["keys"], "media_play_pause");
        assert_eq!(playback("Mute", &yt_snap).unwrap().1["keys"], "volume_mute");
        assert_eq!(playback("Skip forward", &yt_snap).unwrap().1["keys"], "right");
    }

    #[test]
    fn arabic_commands_use_the_same_local_actions() {
        let event = |text: &str| rashy_core::SteerEvent::voice_final(text, text.split_whitespace().count());
        for (text, tool, trailing) in [
            ("افتح الحاسبة.", "open_app", false),
            ("افتح التحميلات.", "open_path", false),
            ("انزل لتحت.", "scroll", false),
            ("أغلق التبويب", "hotkey", false),
            ("ارجع إلى YouTube", "switch_tab", false),
            ("افتح YouTube ثم ابحث عن درس برمجة.", "open_url", true),
            ("افتح المفكرة، وبعدين اكتب مرحبا", "open_app", true),
        ] {
            let launch = early_launch(&event(text), None).unwrap_or_else(|| panic!("{text}"));
            assert_eq!((launch.tool, launch.has_trailing_clause), (tool, trailing), "{text}");
        }
        for text in ["ارسم بيت وشجرة", "افتح فيديو عن القطط", "لا تفتح الحاسبة"] {
            assert!(early_launch(&event(text), None).is_none(), "{text}");
        }
    }

    #[test]
    fn russian_commands_use_the_same_local_actions() {
        let event = |text: &str| rashy_core::SteerEvent::voice_final(text, text.split_whitespace().count());
        for (text, tool, trailing) in [
            ("Открой калькулятор.", "open_app", false),
            ("Открой загрузки.", "open_path", false),
            ("Прокрути вниз.", "scroll", false),
            ("Закрой вкладку", "hotkey", false),
            ("Вернись в YouTube", "switch_tab", false),
            ("Открой YouTube и найди урок по гитаре.", "open_url", true),
            ("Открой блокнот, потом напиши привет", "open_app", true),
        ] {
            let launch = early_launch(&event(text), None).unwrap_or_else(|| panic!("{text}"));
            assert_eq!((launch.tool, launch.has_trailing_clause), (tool, trailing), "{text}");
        }
        for text in ["Нарисуй дом и дерево", "Открой видео про котов", "Не открывай калькулятор"] {
            assert!(early_launch(&event(text), None).is_none(), "{text}");
        }
    }

    #[test]
    fn launches_immediately_through_cohere_pause_punctuation_and_clicks_visible_button() {
        let partial = |text: &str| {
            rashy_core::SteerEvent::voice_partial(text, text, text.split_whitespace().count())
        };
        let final_ev = |text: &str| {
            rashy_core::SteerEvent::voice_final(text, text.split_whitespace().count())
        };

        // Exact Cohere 2 live partial transcripts from real logs
        let docs = early_launch(&partial("Can you? Okay, can you? Open docs and"), None).unwrap();
        assert_eq!(docs.tool, "open_url");
        assert_eq!(docs.args["url"], "https://docs.new");
        assert!(docs.has_trailing_clause);

        let yt = early_launch(&partial("Okay, uh, can you open a YouTube?"), None).unwrap();
        assert_eq!(yt.tool, "open_url");
        assert_eq!(yt.args["url"], "https://www.youtube.com/");

        let ttt = early_launch(
            &partial("Uh, can you open? uh, tic-tac-toe on browser and"),
            None,
        )
        .unwrap();
        assert_eq!(ttt.tool, "open_url");
        assert_eq!(ttt.args["url"], "https://www.google.com/search?q=tic+tac+toe");
        assert!(ttt.has_trailing_clause);

        let mut snap = UiSnapshot::default();
        snap.nodes.push(rashy_uia::UiNode {
            id: "e56".into(),
            role: "btn".into(),
            name: "Show full message".into(),
            rect: rashy_uia::Rect {
                left: 100,
                top: 200,
                right: 220,
                bottom: 230,
            },
            is_enabled: true,
            ..Default::default()
        });
        let btn = click_visible_button("Uh, can you show full message?", &snap).unwrap();
        assert_eq!(btn.tool, "click");
        assert_eq!(btn.args["id"], "e56");
        assert_eq!(early_launch(&final_ev("play tic-tac-toe for me"), None).unwrap().args["url"],
            "https://www.google.com/search?q=tic+tac+toe");
    }
}

#[test]
fn corrections_only_strip_no_before_an_exact_wheel_request() {
    assert!(instant_scroll("no scroll up").is_some());
    assert!(instant_scroll("no, scroll down").is_some());
    assert!(instant_scroll("no, go to top").is_none());
    assert!(instant_scroll("no, do not scroll down").is_none());
    assert_eq!(instant_scroll("scroll down this list").unwrap().1["require_panel"], true);
}

#[test]
fn locate_real_spoken_metrics_without_clicking_them() {
    use rashy_uia::{UiNode, Rect};
    let q = "Uh, can you show me where I can see the number of contributions in the last year?";
    assert_eq!(location_query(q).as_deref(), Some("contributions in the last year"));
    let mut snap = UiSnapshot::default();
    snap.nodes.push(UiNode {role:"doc".into(),value:Some("https://github.com/example/project".into()),..Default::default()});
    snap.nodes.push(UiNode {role:"btn".into(),name:"Unstar example/project".into(),id:"e63".into(),
        rect:Rect{left:0,top:0,right:100,bottom:25}, ..Default::default()});
    let hit = point_out("Uh, can you point where I can see the number of stars on this repo?", &snap).unwrap();
    assert_eq!((hit.tool,hit.args["id"].as_str()),("annotate_screen",Some("e63")));
}

#[test]
fn navigation_retirement_does_not_discard_trailing_work() {
    let snap = UiSnapshot { nodes:vec![rashy_uia::UiNode {
        role:"doc".into(), value:Some("https://www.youtube.com/".into()), ..Default::default()
    }],..Default::default() };
    assert!(navigation_reached("Uh, can you open YouTube?", &snap));
    assert!(!navigation_reached("Open YouTube and play a video", &snap));
    assert!(!navigation_reached("Open YouTube Studio", &snap));
}

#[test]
fn local_window_placement_and_app_verbs_route_without_a_model_turn() {
    let check = |goal: &str, action: &str, title: &str| {
        let (tool, args) = launch_with_catalog_state(goal, true, None)
            .unwrap_or_else(|| panic!("expected local route for {goal:?}"));
        assert_eq!(tool, "window_control", "{goal}");
        assert_eq!(args["action"], action, "{goal}: {args}");
        assert_eq!(args["title"], title, "{goal}: {args}");
    };
    for (goal, action, title) in [
        ("minimize youtube", "minimize", "youtube"),
        ("Minimize the YouTube screen", "minimize", "youtube"),
        ("minimize it", "minimize", ""),
        ("minimize the window", "minimize", ""),
        ("maximize safari", "maximize", "safari"),
        ("maximize the window", "maximize", ""),
        ("move youtube to the left half", "left-half", "youtube"),
        ("put chrome on the bottom left", "bottom-left", "chrome"),
        ("move the browser to the top right", "top-right", "browser"),
        ("snap the browser to the right", "right-half", "browser"),
        ("put the window in the center", "center", ""),
        ("centre the window", "center", ""),
        ("center it", "center", ""),
        ("center safari", "center", "safari"),
        ("full screen youtube", "fullscreen", "youtube"),
        ("make youtube full screen", "fullscreen", "youtube"),
        ("go full screen", "fullscreen", ""),
        ("exit full screen", "exit-fullscreen", ""),
        ("exit fullscreen safari", "exit-fullscreen", "safari"),
        ("close the window", "close", ""),
        ("close youtube window", "close", "youtube"),
        ("restore the window", "restore", ""),
        ("quit telegram", "quit", "telegram"),
        ("quit the app", "quit", ""),
        ("hide telegram", "hide", "telegram"),
        ("hide the app", "hide", ""),
        ("move youtube to the next display", "next-display", "youtube"),
        ("move the window to the previous monitor", "previous-display", ""),
    ] {
        check(goal, action, title);
    }
    let (tool, args) = launch_with_catalog_state("switch to telegram", true, None).unwrap();
    assert_eq!(tool, "switch_tab");
    assert_eq!(args["target"], "telegram");
    assert_eq!(args["fallback_app"], "Telegram");
    for (goal, app) in [("switch to spotify", "Spotify"), ("switch back to safari", "Safari")] {
        let (tool, args) = launch_with_catalog_state(goal, true, None).unwrap_or_else(|| panic!("{goal}"));
        assert_eq!(tool, "switch_tab", "{goal}");
        assert_eq!(
            args["fallback_app"].as_str().unwrap().to_ascii_lowercase(),
            app.to_ascii_lowercase(),
            "{goal}: {args}"
        );
    }
}

#[test]
fn local_media_key_phrasings_route_without_a_model_turn() {
    for (goal, keys) in [
        ("pause the video", "media_play_pause"),
        ("play", "media_play_pause"),
        ("pause", "media_play_pause"),
        ("play the video", "media_play_pause"),
        ("resume", "media_play_pause"),
        ("mute", "mute"),
        ("mute the volume", "mute"),
        ("next track", "media_next"),
        ("previous track", "media_prev"),
        ("volume up", "volume_up"),
        ("volume down", "volume_down"),
    ] {
        let (tool, args) = launch_with_catalog_state(goal, true, None)
            .unwrap_or_else(|| panic!("expected local media route for {goal:?}"));
        assert_eq!(tool, "hotkey", "{goal}");
        assert_eq!(args["keys"], keys, "{goal}: {args}");
    }
}

#[test]
fn ambiguous_or_non_window_phrases_do_not_route_locally() {
    for goal in [
        "move the file to the left",
        "turn the volume of the call down",
        "quit the call",
        "close the door",
        "hide the notch",
        "pause the call",
        "play chess",
        "minimize the noise",
        "move the video to the left half",
        "put the file on the bottom left",
        "delete the window",
        "quit it",
        "center the image",
        "full screen the interview",
    ] {
        let routed = launch_with_catalog_state(goal, true, None);
        assert!(routed.is_none(), "{goal:?} must fall through to the model, got {routed:?}");
    }
    // Partial (non-final) speech must never trigger window/app/media verbs early.
    for goal in ["minimize you", "quit tele", "move youtube to the left", "mute"] {
        assert!(
            launch_with_catalog_state(goal, false, None).is_none(),
            "{goal:?} must wait for final speech"
        );
    }
}

#[cfg(test)]
mod whole_sentence_tests {
    use super::*;

    fn call_on(goal: &str, platform: Platform) -> (&'static str, Value) {
        let cmd = command(goal);
        whole_sentence_call(&cmd, platform)
            .unwrap_or_else(|| panic!("expected whole-sentence route for {goal:?} on {platform:?}"))
    }

    fn hotkey_on(goal: &str, platform: Platform) -> String {
        let (tool, args) = call_on(goal, platform);
        assert_eq!(tool, "hotkey", "{goal}: {args}");
        args["keys"].as_str().unwrap().to_string()
    }

    fn hotkey(goal: &str) -> String {
        hotkey_on(goal, platform_now())
    }

    fn current_call(goal: &str) -> (&'static str, Value) {
        call_on(goal, platform_now())
    }

    fn assert_hotkeys(goals: &[&str], mac: &str, windows: &str) {
        for goal in goals {
            assert_eq!(hotkey_on(goal, Platform::Mac), mac, "{goal}");
            assert_eq!(hotkey_on(goal, Platform::Windows), windows, "{goal}");
        }
    }

    fn repeated(modifier: &str, key: &str, times: usize) -> String {
        format!("{modifier}{}", format!("+{key}").repeat(times))
    }

    #[test]
    fn catalogue_phrases_are_unique_and_match_only_themselves() {
        let mut seen = std::collections::HashMap::new();
        for entry in WHOLE_COMMANDS {
            assert!(!entry.phrases.is_empty());
            for phrase in entry.phrases {
                let before = seen.insert(*phrase, entry.action);
                assert!(
                    before.is_none(),
                    "duplicate phrase {phrase:?}: {before:?} and {:?}",
                    entry.action
                );
                assert_eq!(
                    whole_sentence_action(&command(phrase)),
                    Some(entry.action),
                    "{phrase}"
                );
            }
        }
    }

    #[test]
    fn tab_commands_use_platform_chords_and_numbered_shortcuts() {
        assert_hotkeys(
            &[
                "next tab",
                "the next tab",
                "go to next tab",
                "go to the next tab",
                "switch to next tab",
                "switch to the next tab",
            ],
            "ctrl+tab",
            "ctrl+tab",
        );
        assert_hotkeys(
            &[
                "previous tab",
                "prev tab",
                "the previous tab",
                "the prev tab",
                "go to previous tab",
                "go to the previous tab",
                "go to prev tab",
                "switch to previous tab",
                "switch to the previous tab",
                "switch to prev tab",
                "switch to the prev tab",
            ],
            "ctrl+shift+tab",
            "ctrl+shift+tab",
        );
        assert_hotkeys(
            &["new tab", "open new tab", "open a new tab"],
            "cmd+t",
            "ctrl+t",
        );
        assert_hotkeys(
            &[
                "close tab",
                "close this tab",
                "close the tab",
                "close current tab",
                "close the current tab",
                "close this current tab",
            ],
            "cmd+w",
            "ctrl+w",
        );
        assert_hotkeys(
            &[
                "reopen tab",
                "reopen the tab",
                "reopen that tab",
                "reopen my tab",
                "reopen closed tab",
                "reopen the closed tab",
                "reopen last tab",
                "reopen the last tab",
                "reopen last closed tab",
                "reopen the last closed tab",
                "restore closed tab",
                "restore the closed tab",
                "restore last closed tab",
                "bring back closed tab",
                "bring back the closed tab",
                "bring back the last closed tab",
            ],
            "cmd+shift+t",
            "ctrl+shift+t",
        );
        assert_hotkeys(
            &[
                "first tab",
                "go to first tab",
                "switch to first tab",
                "go to the first tab",
                "switch to the first tab",
                "the first tab",
            ],
            "cmd+1",
            "ctrl+1",
        );
        for (goal, number) in [
            ("switch to tab 2", 2),
            ("go to tab 3", 3),
            ("tab 4", 4),
            ("tab number 5", 5),
            ("tab six", 6),
            ("go to tab seven", 7),
            ("the second tab", 2),
            ("the eighth tab", 8),
            ("go to the third tab", 3),
            ("switch to tab 9", 9),
            ("tab nine", 9),
        ] {
            assert_eq!(
                hotkey_on(goal, Platform::Mac),
                format!("cmd+{number}"),
                "{goal}"
            );
            assert_eq!(
                hotkey_on(goal, Platform::Windows),
                format!("ctrl+{number}"),
                "{goal}"
            );
        }
        assert_hotkeys(
            &[
                "last tab",
                "the last tab",
                "go to last tab",
                "go to the last tab",
                "switch to the last tab",
            ],
            "cmd+9",
            "ctrl+9",
        );
        for goal in [
            "switch to tab 0",
            "switch to tab 10",
            "tab zero",
            "tab ten",
            "the ninth tab",
            "switch to tab two and close it",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
        }
    }

    #[test]
    fn page_commands_cover_back_forward_reload_home_and_stop_loading() {
        assert_hotkeys(
            &[
                "back",
                "go back",
                "go back a page",
                "go back one page",
                "back a page",
                "back one page",
                "navigate back",
                "go back to the previous page",
                "go back to previous page",
                "back to the previous page",
                "back to previous page",
                "go back to the last page",
                "go back to last page",
                "back to the last page",
                "back to last page",
            ],
            "cmd+[",
            "alt+left",
        );
        assert_hotkeys(
            &[
                "forward",
                "go forward",
                "go forward a page",
                "go forward one page",
                "forward a page",
                "forward one page",
                "navigate forward",
            ],
            "cmd+]",
            "alt+right",
        );
        assert_hotkeys(
            &[
                "reload",
                "refresh",
                "reload page",
                "refresh page",
                "reload this page",
                "refresh this page",
                "reload the page",
                "refresh the page",
                "reload this tab",
                "refresh this tab",
                "reload the tab",
                "refresh the tab",
                "reload this site",
                "refresh this site",
                "reload the site",
                "refresh the site",
                "reload this website",
                "refresh this website",
                "reload the website",
                "refresh the website",
                "reload it",
                "refresh it",
            ],
            "cmd+r",
            "ctrl+r",
        );
        assert_hotkeys(
            &[
                "home",
                "home page",
                "homepage",
                "go home",
                "go to home page",
                "go to the home page",
                "go to my home page",
                "open home page",
                "open the home page",
                "open my home page",
                "go to browser home page",
                "go to the browser home page",
                "go to my browser home page",
                "go to my browser's home page",
                "open browser home page",
                "open the browser home page",
                "open my browser home page",
                "open my browser's home page",
                "browser home page",
            ],
            "cmd+shift+h",
            "alt+home",
        );
        assert_hotkeys(
            &[
                "stop loading",
                "stop loading the page",
                "stop the page load",
                "stop page load",
                "stop the load",
                "stop it loading",
            ],
            "escape",
            "escape",
        );
    }

    #[test]
    fn zoom_commands_reset_to_100_percent_and_repeat_up_to_five_times() {
        assert_hotkeys(
            &["zoom in", "zoom in a bit", "zoom in a little"],
            "cmd+=",
            "ctrl+=",
        );
        assert_hotkeys(
            &["zoom out", "zoom out a bit", "zoom out a little"],
            "cmd+-",
            "ctrl+-",
        );
        assert_hotkeys(
            &[
                "reset zoom",
                "zoom reset",
                "actual size",
                "zoom to 100%",
                "zoom to 100 percent",
                "zoom to 100",
                "set zoom to 100%",
                "set zoom to 100 percent",
                "zoom 100%",
                "zoom 100 percent",
                "reset zoom to 100%",
                "reset zoom to 100 percent",
            ],
            "cmd+0",
            "ctrl+0",
        );
        assert_hotkeys(
            &["zoom in once", "zoom in 1 times"],
            "cmd+=",
            "ctrl+=",
        );
        assert_hotkeys(
            &["zoom in twice", "zoom in 2 times", "zoom in two times"],
            "cmd+=+=",
            "ctrl+=+=",
        );
        assert_hotkeys(
            &["zoom in 3 times", "zoom in three times"],
            "cmd+=+=+=",
            "ctrl+=+=+=",
        );
        assert_hotkeys(
            &["zoom in 4 times", "zoom in four times"],
            &repeated("cmd", "=", 4),
            &repeated("ctrl", "=", 4),
        );
        assert_hotkeys(
            &["zoom in five times", "zoom in 5 times"],
            &repeated("cmd", "=", 5),
            &repeated("ctrl", "=", 5),
        );
        assert_hotkeys(
            &["zoom out twice", "zoom out 2 times"],
            "cmd+-+-",
            "ctrl+-+-",
        );
        assert_hotkeys(
            &["zoom out 3 times", "zoom out three times"],
            "cmd+-+-+-",
            "ctrl+-+-+-",
        );
        assert_hotkeys(
            &["zoom out five times"],
            &repeated("cmd", "-", 5),
            &repeated("ctrl", "-", 5),
        );
        for goal in [
            "zoom in 0 times",
            "zoom in 6 times",
            "zoom in 10 times",
            "zoom in ten times",
            "zoom in on the details of that photo",
            "zoom in twice as fast",
            "zoom to 50%",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn scroll_commands_keep_instant_scroll_and_add_whole_sentence_forms() {
        assert_hotkeys(&["page down", "go down a page"], "pagedown", "pagedown");
        assert_hotkeys(&["page up", "go up a page"], "pageup", "pageup");
        assert_hotkeys(
            &[
                "go to top",
                "go to the top",
                "go to the very top",
                "scroll to top",
                "scroll to the top",
                "scroll to the very top",
                "scroll to the top of the page",
                "jump to top",
                "jump to the top",
                "back to top",
                "scroll all the way up",
            ],
            "home",
            "home",
        );
        assert_hotkeys(
            &[
                "go to bottom",
                "go to the bottom",
                "go to the very bottom",
                "scroll to bottom",
                "scroll to the bottom",
                "scroll to the very bottom",
                "scroll to the bottom of the page",
                "jump to bottom",
                "jump to the bottom",
                "back to bottom",
                "scroll all the way down",
                "scroll to the end",
                "go to the end",
            ],
            "end",
            "end",
        );
        for (goal, direction, amount) in [
            ("scroll down 3", "down", 3),
            ("scroll down 3 times", "down", 3),
            ("scroll down three lines", "down", 3),
            ("scroll up 2", "up", 2),
            ("scroll up two", "up", 2),
            ("scroll down 10", "down", 10),
            ("scroll down 3 notches", "down", 3),
            ("scroll up 1 click", "up", 1),
            ("scroll down twice", "down", 2),
        ] {
            let (tool, args) = current_call(goal);
            assert_eq!(tool, "scroll", "{goal}");
            assert_eq!(args["direction"], direction, "{goal}: {args}");
            assert_eq!(args["amount"], amount, "{goal}: {args}");
            assert!(is_scroll_command(goal), "{goal}");
        }
        let (tool, args) = launch_with_catalog_state("scroll down", true, None).unwrap();
        assert_eq!(tool, "scroll");
        assert_eq!(args["direction"], "down");
        assert_eq!(args["amount"], 7);
        let (_, args) = launch_with_catalog_state("no scroll up", true, None).unwrap();
        assert_eq!(args["direction"], "up");
        let (_, args) = launch_with_catalog_state("scroll down this list", true, None).unwrap();
        assert_eq!(args["require_panel"], true);
        let partial = launch_with_catalog_state("scroll down", false, None).unwrap();
        assert_eq!(partial.0, "scroll");
        for goal in [
            "scroll down 0",
            "scroll down 11",
            "scroll down 99",
            "scroll down 2 and read it",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn text_commands_are_whole_sentences_only() {
        assert_hotkeys(
            &[
                "copy",
                "copy this",
                "copy that",
                "copy it",
                "copy the selection",
                "copy the selected text",
            ],
            "cmd+c",
            "ctrl+c",
        );
        assert_hotkeys(
            &[
                "cut",
                "cut this",
                "cut that",
                "cut it",
                "cut the selection",
                "cut the selected text",
            ],
            "cmd+x",
            "ctrl+x",
        );
        assert_hotkeys(
            &[
                "paste",
                "paste it",
                "paste that",
                "paste here",
                "paste it here",
                "paste that here",
            ],
            "cmd+v",
            "ctrl+v",
        );
        assert_hotkeys(
            &["select all", "select everything", "select all of it", "select all text"],
            "cmd+a",
            "ctrl+a",
        );
        assert_hotkeys(
            &["undo", "undo that", "undo it", "undo this", "undo last", "undo the last change"],
            "cmd+z",
            "ctrl+z",
        );
        assert_hotkeys(
            &["redo", "redo that", "redo it", "redo this", "redo the last change"],
            "cmd+shift+z",
            "ctrl+y",
        );
        assert_hotkeys(
            &[
                "save",
                "save this",
                "save it",
                "save file",
                "save document",
                "save the file",
                "save the document",
            ],
            "cmd+s",
            "ctrl+s",
        );
        for goal in [
            "copy that into the email",
            "cut the red wire after the blue one",
            "paste it into the document title",
            "undo the last email I sent",
            "save the document as a PDF",
            "select all the files in the folder and delete them",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn press_key_commands_map_to_named_keys() {
        for (goal, key_name) in [
            ("press enter", "enter"),
            ("hit enter", "enter"),
            ("press return", "enter"),
            ("press enter key", "enter"),
            ("hit the enter key", "enter"),
            ("press escape", "escape"),
            ("hit escape", "escape"),
            ("press esc", "escape"),
            ("press the escape key", "escape"),
            ("press space", "space"),
            ("hit space", "space"),
            ("press spacebar", "space"),
            ("press the space bar", "space"),
            ("press the space key", "space"),
            ("press tab", "tab"),
            ("hit tab", "tab"),
            ("press the tab key", "tab"),
            ("press backspace", "backspace"),
            ("press back space", "backspace"),
            ("press delete", "delete"),
            ("press del", "delete"),
            ("press the delete key", "delete"),
            ("press up", "up"),
            ("press the up arrow", "up"),
            ("press arrow up", "up"),
            ("press up arrow key", "up"),
            ("press down", "down"),
            ("press down arrow", "down"),
            ("press left", "left"),
            ("press arrow left", "left"),
            ("press right", "right"),
            ("press right arrow", "right"),
        ] {
            let (tool, args) = current_call(goal);
            assert_eq!(tool, "hotkey", "{goal}");
            assert_eq!(args["keys"], key_name, "{goal}: {args}");
        }
        for goal in [
            "press enter to send the message",
            "press the send button",
            "press spacebar and then click submit",
            "hit the red button",
            "press f5",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn folder_reveal_commands_open_the_right_directory() {
        let cases: &[(&str, &[&str])] = &[
            (
                "Downloads",
                &[
                    "show my downloads",
                    "show downloads",
                    "show the downloads",
                    "show my downloads folder",
                    "show the downloads folder",
                    "open downloads",
                    "open my downloads",
                    "open downloads folder",
                    "open the downloads folder",
                    "open my downloads folder",
                    "go to downloads",
                    "go to the downloads folder",
                    "take me to downloads",
                    "show my latest download",
                    "show latest download",
                    "show my last download",
                    "show the latest download",
                    "show my most recent download",
                    "show most recent download",
                    "show my recent download",
                    "open my latest download",
                    "open latest download",
                ],
            ),
            (
                "Desktop",
                &[
                    "show desktop",
                    "show my desktop",
                    "show the desktop",
                    "show desktop folder",
                    "open desktop",
                    "open my desktop",
                    "open desktop folder",
                    "open the desktop folder",
                    "go to desktop",
                    "go to my desktop",
                ],
            ),
            (
                "Documents",
                &[
                    "show documents",
                    "show my documents",
                    "show the documents",
                    "show my documents folder",
                    "open documents",
                    "open my documents",
                    "open documents folder",
                    "open the documents folder",
                    "go to documents",
                ],
            ),
            (
                "Pictures",
                &["show my pictures", "open pictures folder", "go to my pictures"],
            ),
            ("Videos", &["show my videos", "open videos folder", "go to my videos"]),
            ("Music", &["show my music", "open music folder", "go to my music"]),
        ];
        for (folder, goals) in cases {
            for goal in *goals {
                assert_eq!(
                    whole_sentence_action(&command(goal)),
                    Some(WholeAction::OpenFolder(*folder)),
                    "{goal}"
                );
                let (tool, args) = launch_with_catalog_state(goal, true, None)
                    .unwrap_or_else(|| panic!("expected folder route for {goal:?}"));
                assert_eq!(tool, "open_path", "{goal}");
                assert_eq!(args["path"], *folder, "{goal}: {args}");
            }
        }
        for goal in [
            "show my downloads and open the newest one",
            "show my downloaded files",
            "show my desktop background settings",
            "open downloads folder and extract the zip",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn sound_commands_reuse_existing_volume_and_mute_hotkeys() {
        for goal in [
            "volume up",
            "turn up the volume",
            "turn volume up",
            "turn the volume up",
            "louder",
            "a little louder",
            "a bit louder",
            "make it louder",
            "turn it up",
            "turn the sound up",
            "turn up the sound",
        ] {
            let (tool, args) = current_call(goal);
            assert_eq!(tool, "hotkey", "{goal}");
            assert_eq!(args["keys"], "volume_up", "{goal}: {args}");
        }
        for goal in [
            "volume down",
            "turn down the volume",
            "turn volume down",
            "turn the volume down",
            "quieter",
            "a little quieter",
            "a bit quieter",
            "make it quieter",
            "turn it down",
            "turn the sound down",
            "turn down the sound",
        ] {
            let (tool, args) = current_call(goal);
            assert_eq!(tool, "hotkey", "{goal}");
            assert_eq!(args["keys"], "volume_down", "{goal}: {args}");
        }
        for goal in [
            "mute",
            "mute the volume",
            "mute volume",
            "mute audio",
            "mute the audio",
            "mute sound",
            "mute the sound",
            "silence",
        ] {
            let (tool, args) = current_call(goal);
            assert_eq!(tool, "hotkey", "{goal}");
            assert_eq!(args["keys"], "mute", "{goal}: {args}");
        }
        for goal in [
            "set volume to 40%",
            "set the volume to 40 percent",
            "volume 40%",
            "mute the notification sound",
            "unmute",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            assert!(
                launch_with_catalog_state(goal, true, None).is_none(),
                "{goal} must fall through to the model"
            );
        }
    }

    #[test]
    fn platform_chords_are_pure_for_mac_and_windows() {
        assert_eq!(back_chord(Platform::Mac), "cmd+[");
        assert_eq!(back_chord(Platform::Windows), "alt+left");
        assert_eq!(forward_chord(Platform::Mac), "cmd+]");
        assert_eq!(forward_chord(Platform::Windows), "alt+right");
        assert_eq!(redo_chord(Platform::Mac), "cmd+shift+z");
        assert_eq!(redo_chord(Platform::Windows), "ctrl+y");
        assert_eq!(home_page_chord(Platform::Mac), "cmd+shift+h");
        assert_eq!(home_page_chord(Platform::Windows), "alt+home");
        assert_eq!(cmd_or_ctrl(Platform::Mac, "t"), "cmd+t");
        assert_eq!(cmd_or_ctrl(Platform::Windows, "t"), "ctrl+t");
        assert_eq!(repeat_chord(Platform::Mac, "=", 1), "cmd+=");
        assert_eq!(repeat_chord(Platform::Windows, "=", 1), "ctrl+=");
        assert_eq!(repeat_chord(Platform::Mac, "=", 2), "cmd+=+=");
        assert_eq!(repeat_chord(Platform::Windows, "=", 2), "ctrl+=+=");
        assert_eq!(repeat_chord(Platform::Mac, "-", 5), repeated("cmd", "-", 5));
        assert_eq!(repeat_chord(Platform::Windows, "-", 5), repeated("ctrl", "-", 5));
        assert_eq!(repeat_chord(Platform::Mac, "0", 3), "cmd+0+0+0");
        assert_eq!(key("c"), cmd_or_ctrl(platform_now(), "c"));
        assert_eq!(BACK, back_chord(platform_now()));
        assert_eq!(FORWARD, forward_chord(platform_now()));
        assert_eq!(REDO, redo_chord(platform_now()));
        for platform in [Platform::Mac, Platform::Windows] {
            for key_name in ["=", "-", "0"] {
                for times in 1..=5u8 {
                    let chord = repeat_chord(platform, key_name, times);
                    let parts: Vec<&str> = chord.split('+').collect();
                    assert_eq!(parts.len(), times as usize + 1, "{chord}");
                    assert_eq!(
                        parts[0],
                        if platform == Platform::Mac { "cmd" } else { "ctrl" }
                    );
                    assert!(parts[1..].iter().all(|part| *part == key_name), "{chord}");
                }
            }
        }
    }

    #[test]
    fn polite_and_filler_words_are_stripped_before_matching() {
        assert_eq!(hotkey("Can you zoom in please?"), key("="));
        assert_eq!(hotkey("Okay, next tab."), "ctrl+tab");
        assert_eq!(hotkey("Could you scroll to the top, please?"), "home");
        assert_eq!(hotkey("Uh, copy that."), key("c"));
        let (tool, args) =
            launch_with_catalog_state("Hey, show my downloads please.", true, None).unwrap();
        assert_eq!(tool, "open_path");
        assert_eq!(args["path"], "Downloads");
    }

    #[test]
    fn greeting_and_wake_words_are_stripped_only_before_a_command() {
        // Bare greetings stay greetings (nothing matches locally, so the model answers them).
        assert_eq!(command("hello"), "hello");
        assert_eq!(command("hi"), "hi");
        assert_eq!(command("hello, rashy"), "hello, rashy");
        for greeting in ["hello", "hi", "hello rashy", "hi rashy", "hey rashy", "rashy"] {
            assert!(
                launch_with_catalog_state(greeting, true, None).is_none(),
                "{greeting:?} must stay a greeting"
            );
        }
        assert_eq!(command("Hello, open WhatsApp"), "open whatsapp");
        assert_eq!(command("hello rashy open YouTube"), "open youtube");
        assert_eq!(command("hey rashy, open notes"), "open notes");
        assert_eq!(command("hi rashy, open whatsapp"), "open whatsapp");
        // "hi" only strips as a whole leading word, never inside another word.
        assert_eq!(command("hire the person"), "hire the person");
        assert_eq!(command("high five"), "high five");
        assert!(launch_with_catalog_state("hire the person", true, None).is_none());

        let wa = launch_with_catalog_state("Hello open WhatsApp", true, None)
            .expect("greeting-tolerant local route for open whatsapp");
        assert_eq!(wa.0, if cfg!(target_os = "macos") { "open_app" } else { "open_url" });
        if cfg!(target_os = "macos") {
            assert_eq!(wa.1["app"], "WhatsApp");
        } else {
            assert_eq!(wa.1["url"], "https://web.whatsapp.com/");
        }
        let wa_browser = launch_with_catalog_state("hello, open whatsapp in my browser", true, None).unwrap();
        assert_eq!(wa_browser.0, "open_url");
        assert_eq!(wa_browser.1["url"], "https://web.whatsapp.com/");

        let yt = launch_with_catalog_state("hello rashy open youtube", true, None).unwrap();
        assert_eq!(yt.0, "open_url");
        assert_eq!(yt.1["url"], "https://www.youtube.com/");
        if cfg!(target_os = "macos") {
            let notes = launch_with_catalog_state("hey rashy, open notes", true, None).unwrap();
            assert_eq!(notes.0, "open_app");
            assert_eq!(notes.1["app"], "Notes");
        }

        // A compound task is not solved as one local command; early_launch may still open
        // its clear prefix (like "open docs and type ...") and hands the rest to the model.
        let compound = "hello, open whatsapp and send hi to abjula";
        assert!(launch_with_catalog_state(compound, true, None).is_none());
        assert!(launch(compound).is_none());
        let early = early_launch(&rashy_core::SteerEvent::voice_final(compound, 8), None).unwrap();
        assert!(early.has_trailing_clause, "compound task must continue in the model");
    }

    #[test]
    fn translated_russian_and_arabic_commands_reach_the_catalogue() {
        for (goal, keys) in [
            ("Следующая вкладка", "ctrl+tab".to_string()),
            ("Закрой вкладку", key("w")),
            ("Увеличь масштаб", key("=")),
            ("Нажми энтер", "enter".to_string()),
            ("كبر", key("=")),
            ("اضغط انتر", "enter".to_string()),
            ("اغلق التبويب", key("w")),
        ] {
            let (tool, args) = launch_with_catalog_state(goal, true, None)
                .unwrap_or_else(|| panic!("expected local route for {goal:?}"));
            assert_eq!(tool, "hotkey", "{goal}");
            assert_eq!(args["keys"].as_str(), Some(keys.as_str()), "{goal}: {args}");
        }
    }

    #[test]
    fn strict_catalogue_rejects_longer_or_ambiguous_sentences() {
        for goal in [
            "copy that into the email",
            "go back to the first version",
            "zoom in on the details of that photo",
            "new tab and search cats",
            "next tab and click the first result",
            "press enter to send the message",
            "show my downloads and open the newest one",
            "scroll to top and then tell me the title",
            "zoom in twice to see the text",
            "switch to tab 2 and close it",
            "set volume to 40%",
            "save the document as a PDF",
        ] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
            let routed = launch_with_catalog_state(goal, true, None);
            assert!(
                routed.is_none(),
                "{goal:?} must fall through to the model, got {routed:?}"
            );
        }
        // "new tab and search cats" is not one command; early_launch keeps its documented
        // multi-clause prefix behaviour (open a tab locally, hand the tail to the model).
        let head = early_launch(
            &rashy_core::SteerEvent::voice_final("new tab and search cats", 5),
            None,
        )
        .unwrap();
        assert_eq!(head.tool, "hotkey");
        assert_eq!(head.args["keys"], key("t"));
        assert!(head.has_trailing_clause);
        for goal in ["stop", "cancel", "hide the notch"] {
            assert!(whole_sentence_action(&command(goal)).is_none(), "{goal}");
        }
        assert!(launch_with_catalog_state("hide the notch", true, None).is_none());
    }

    #[test]
    fn strict_commands_wait_for_final_speech() {
        for goal in [
            "next tab",
            "previous tab",
            "new tab",
            "close tab",
            "reopen closed tab",
            "first tab",
            "switch to tab 3",
            "last tab",
            "back",
            "forward",
            "reload",
            "home",
            "stop loading",
            "zoom in",
            "zoom out",
            "reset zoom",
            "zoom to 100%",
            "zoom in twice",
            "copy",
            "paste",
            "cut",
            "undo",
            "redo",
            "select all",
            "save",
            "press enter",
            "press escape",
            "press space",
            "press tab",
            "press backspace",
            "press delete",
            "press up",
            "press down",
            "press left",
            "press right",
            "show my downloads",
            "show my latest download",
            "show my desktop",
            "show my documents",
            "volume up",
            "volume down",
            "mute",
            "scroll down 3",
            "scroll up 2",
        ] {
            assert!(
                launch_with_catalog_state(goal, false, None).is_none(),
                "partial {goal:?} must not trigger the catalogue"
            );
        }
    }
}
