## macOS Apple Silicon Support

- Rashy now runs natively on **macOS 14+ (Apple Silicon)** alongside Windows, sharing the same Rust workspace (`crates/*`), providers, voice engine, Dynamic Notch, and Companion App.
- Includes native macOS Accessibility (`AXUIElement`), Screen Recording capture, menu bar tray (`Close to menu bar`), Retina backing-scale sync, and Homebrew installer timeouts (`HOMEBREW_NO_AUTO_UPDATE=1`).

## Faster, More Reliable Control

- **4× faster screenshots**: Single-pass GDI capture + direct-pixel Set-of-Mark stamping drops `360p` window screenshots from ~220–260 ms down to **49–71 ms**.
- **Cohere Transcribe 2 Nano (new local speech default)**: Faster and substantially more accurate across 14 languages, with one-click download for both new and upgrading users. Moonshine Medium and GigaAM v4 (Russian + English) remain available in **Settings → Voice**.
- **Near-instant Google Tic-Tac-Toe**: Pure-Rust board detector + minimax solver plays full games with **0 LLM calls** (~5.3 s gameplay vs ~50 s before, calibrated for Display P3 monitors).
- **MCP Server (`rashy mcp`)**: External agents (Claude Code, Codex, Antigravity, Cursor, OpenCode) can now drive Rashy over **stdio** (`rashy mcp`) or **Streamable HTTP** (`rashy mcp --http 127.0.0.1:8787`), with one-command setup via `rashy connect` and full safety/confirmation enforcement.
- **Model Guide**: Added [MODELS.md](https://github.com/eniyos/rashy/blob/main/MODELS.md) with measured warm-session (0 ms cold start) benchmarks across OpenCode (`deepseek-v4.1-flash-free`: 2.1 s), Codex (`gpt-6.1-terra`: 2.5 s), and Antigravity (`gemini-helium`: 3.5 s).

## Safety, Controls & Background Operation

- **Sleek dark monotone confirmation card**: Replaces the system popup with a compact dark card supporting click approval, **live spoken `"Yes"` / `"No"` / `"Bypass all"`**, and a **Bypass action permissions** toggle in **Settings → Controls**.
- **Always-on Stop kill switch**: The **Stop** button now stays visible in both the notch and app titlebar whenever Rashy is running **or** listening, cancelling work, releasing held inputs, and muting the mic immediately.
- **Launch at startup, background tray & idle offload**: Start Rashy silently into the tray + notch on login (`rashy gui --background`), offload idle speech models automatically after a configurable timeout, and wipe scratchpad/history anytime with **Clear memory**.
- **Security hardening**: Moved Gemini API keys out of URL query strings into `x-goog-api-key` headers so keys never leak into error messages, and added offline Ed25519 release-signature verification (`release-keygen` / `sign-release`).

## Bug Fixes

- **Multi-document downloads & browser flyouts**: Preserved document links and repeated `"Download"` buttons past heavy browser chrome caps, halted batches automatically when Edge/Chrome's Downloads flyout pops up over nearby icons, and added a visual verification pass before claiming items aren't on screen.
- **Shifting layouts & dropdown scrolling**: Warned against reusing stale `(x, y)` click coordinates after dropdown/filter changes, and auto-targeted open dropdowns and floating popups (such as YouTube's right-aligned **Accounts** menu) with Chromium compositor hover-settle so `"scroll down"` / `"scroll up"` scrolls the open popup instead of the locked background page.
- **Live speech & Electron clicks**: Fixed repeated mid-sentence restarts after `"scratch that"`, Cohere pause punctuation delaying early Docs/YouTube launches, and Electron/Chromium buttons (like `"Show full message"`) where `LegacyIAccessible` silently no-oped instead of firing a hardware click.
- **Network & OpenCode fixes**: Added HTTPS hostname fallback (`connectivitycheck.gstatic.com`, `github.com`) when raw DoH IPs (`1.1.1.1`/`8.8.8.8`) are blocked by VPNs/firewalls/IPv6-only networks, fixed false OpenCode `"limit reached"` errors, and added OpenCode DeepSeek V4.1 Flash presets + ACP effort-level parsing.
