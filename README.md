<div align="center">

<img src="assets/logo.png" width="72" alt="Rashy logo">

# Rashy

**An ultra-fast computer-use agent for macOS and Windows, built in Rust.**

Speak or type a task and Rashy drives your apps using accessibility trees and screenshots. Speech recognition runs locally, and you bring your own model or subscription. A compact notch overlay shows the live words, the reply and "Done" while it works.

[Install on macOS](#macos) · [Install on Windows](#windows) · [Models](MODELS.md) · [Build from source](#build-from-source) · [License](#license)

</div>

## Features

- **Hold-to-talk voice** — press the shortcut, speak, release to send. Speech recognition and VAD run locally (Cohere Transcribe 2 Nano by default; Moonshine, GigaAM and Qwen3-ASR are selectable in **Settings → Voice**).
- **Mid-task steering** — speak while Rashy works to change the goal, pause a task or cancel the run.
- **Zero-model local commands** — open apps and URLs, control tabs, zoom, scroll, copy, paste, save, volume and common key presses without a model turn.
- **`run_plan`** — multi-step plans (up to 12 steps) in one call, with each step checked locally against the accessibility tree or screen.
- **`watch_and_click`** — click the same control repeatedly at local speed, re-verifying it before every click.
- **`locate`** — resolve a described control to an element id from the live accessibility tree.
- **Fast routing** — routine and first turns use a fast model when safe and escalate to your chosen model; the model can emit an action and `done` in one response.
- **Screen-stream frame cache** — repeated screenshots reuse the newest streamed frame (ScreenCaptureKit on macOS) instead of a full capture round trip.
- **Notch overlay** — shows the live words, the streaming reply and a 3-second "Done" hold; hidden at rest.
- **Guided setup and presets** — first-run onboarding covers speech, permissions and provider; API connections include presets such as GMI Serving.

## Install

### macOS

Requires macOS 14 or later on Apple Silicon.

1. Download `Rashy-macOS-arm64.dmg` from [Releases](https://github.com/eniyos/rashy/releases) and drag Rashy to Applications.
2. The build is signed for local use only and **not notarized**, so macOS blocks the first launch: open **System Settings → Privacy & Security → Open Anyway**.
3. In **System Settings → Privacy & Security**, enable **Accessibility** and **Screen & System Audio Recording** (Screen Recording) for Rashy, then reopen the app. Approve the microphone prompt the first time you talk.
4. Or install with Homebrew: `brew install --cask eniyos/rashy/rashy`.

### Windows

Requires Windows x64.

1. Download `Rashy-Setup.exe` from [Releases](https://github.com/eniyos/rashy/releases), or [build from source](#build-from-source).
2. The installer is unsigned, so SmartScreen may show "Unknown publisher": choose **More info → Run anyway**.
3. It installs to `%LOCALAPPDATA%\Programs\Rashy` and opens the welcome screen.

## Quick start

1. Choose a provider and model in **Settings → Providers** (or during onboarding) and sign in or enter an API key.
2. Grant Accessibility and Screen Recording on macOS when prompted.
3. Hold **Alt+Shift+Space** to talk and release to send — or type in the companion app. Press **Esc** or Stop on the notch to end a task. Change the shortcut in **Settings → Controls**.
4. Voice commands such as "stop listening", "hide the notch" and "show the notch" work without a model turn.

## Providers

Bring your own subscription — Codex, Claude Code, Antigravity, OpenCode, Cursor, Grok, Kiro or Pi — or connect an API key for OpenAI-compatible endpoints, Anthropic or Gemini. OpenAI-compatible connections include presets for OpenAI, OpenRouter, **GMI Serving** (`https://api.gmi-serving.com/v1`, with live `/models` discovery), Ollama (Local) and LM Studio (Local). See [MODELS.md](MODELS.md) for model guidance.

## Privacy

Speech recognition runs locally. The transcript, relevant screen context and requested screenshots are sent to the provider you choose. API keys are stored in the app's `config.json` (`~/Library/Application Support/Rashy-Computer/config.json` on macOS, `%APPDATA%\Rashy-Computer\config.json` on Windows) — keep it private.

## Build from source

Prerequisites: Rust stable (the toolchain pinned in `rust-toolchain.toml` installs automatically), Xcode Command Line Tools on macOS, or the MSVC toolchain and Windows SDK on Windows.

```sh
cargo build --locked --release -p rashy-app --bin rashy
cargo test --locked --workspace
```

- macOS app bundle, zip and DMG: `./scripts/package-mac.sh` (outputs under `target/release/`).
- Windows installer: `.\scripts\package.ps1` (outputs `target\release\Rashy-Setup.exe`).

Measure streaming latency on your endpoint with `rashy bench turn --models <id>`, and local click speed on macOS with `rashy bench click`.

## License

MIT — see [LICENSE](LICENSE).
