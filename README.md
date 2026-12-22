<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/rashy-logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/rashy-logo-light.png">
    <img src="assets/rashy-logo-light.png" alt="Rashy" width="320">
  </picture>
</h1>
 
<p align="center"><b>Say it once. It runs the steps.</b></p>
 
<p align="center">
  A voice-and-screen agent for macOS. Any model, local or hosted. Open source.
</p>
 
<p align="center">
  <a href="https://github.com/eniyos/rashy/actions/workflows/ci.yml"><img src="https://github.com/eniyos/rashy/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/macOS-14%2B-black?logo=apple" alt="macOS 14 or later">
  <img src="https://img.shields.io/badge/Windows-preview-0078D4" alt="Windows preview">
  <img src="https://img.shields.io/badge/Linux-preview-555555" alt="Linux preview">
</p>
 
<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#models">Models</a> ·
  <a href="#safety">Safety</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#faq">FAQ</a>
</p>
 
---
 
Rashy sees your screen, hears your request, and clicks, types and navigates in your apps. Frames stream as the screen changes, commands run as the model writes them, and quick yes/no calls go to a fast decision model so the planner only plans.
 
You stay in charge. Every action passes a safety gate on your Mac. Sending, deleting, paying, entering a password, quitting an app or closing a window asks first. **Esc twice stops everything.**
 
## Highlights
 
- **Native macOS app.** Menu-bar app with push to talk (hold `⌃Space`), an on-screen companion that shows where it is about to act, and four modes: Dry run, Background, Drive and Guide.
- **Any model.** OpenAI, Anthropic, Gemini, OpenRouter, DeepSeek, Ollama, LM Studio, vLLM, any OpenAI-compatible server, or your ChatGPT plan. No vendor SDKs, just thin HTTP clients.
- **Fast.** Instant commands run in about 25 ms with no model call. Planner commands run line by line while the model is still writing.
- **Private options.** Local models, on-device speech models, and Private mode (one app only). No telemetry.
- **Live mode (preview).** One realtime model hears you, watches the screen and acts while you talk.
- **MCP server.** Let Claude Code, Codex or Cursor drive Rashy through the same safety gate.
 
## Install
 
The latest published release is Rashy 0.3.0 (19 Dec 2026); the source tree is at 0.3.1. Requires **macOS 14+ on Apple silicon**. Intel Macs are not supported ([details](#faq)).
 
**One-liner (recommended).** Verifies the SHA-256 against the release's `SHA256SUMS`, needs no sudo, and skips the first-open step below.
 
```bash
curl -fsSL https://eniyos.github.io/rashy/install.sh | sh
```
 
**DMG.**
 
<a href="https://github.com/eniyos/rashy/releases/latest/download/Rashy-macOS.dmg"><img src="https://img.shields.io/badge/Download-Rashy%20for%20macOS-black?style=for-the-badge&logo=apple" alt="Download Rashy for macOS (DMG)"></a>
 
The app is not signed with an Apple Developer ID yet, so macOS blocks the first launch. Drag Rashy to Applications and open it once, then go to **System Settings > Privacy & Security** and click **Open Anyway** (on macOS 14 you can right-click the app and choose **Open**). Once is enough.
 
**Homebrew.**

```bash
brew install --cask eniyos/rashy/rashy
```

The tap ([eniyos/homebrew-rashy](https://github.com/eniyos/homebrew-rashy)) installs `Rashy.app` with its brain inside. The tap is live; its cask currently lists v0.3.0, which is not notarized yet, so open it once with **Open Anyway** as above. When a notarized release is published the tap updates itself and the caveat is dropped.

**From source.** Needs the Command Line Tools (`xcode-select --install`, no Xcode) and Python 3.11+ or [uv](https://docs.astral.sh/uv/).
 
```bash
git clone https://github.com/eniyos/rashy && cd rashy
make app                      # Python brain in .venv and app/build/Rashy.app
open app/build/Rashy.app
```
 
**Windows and Linux (preview).** An unsigned Windows MSI and a Linux AppImage are on the [releases page](https://github.com/eniyos/rashy/releases/latest). Auto-update is off in this build: Rashy will not install an update it cannot verify.
 
## Quick start
 
The app starts its own brain. On first launch, onboarding has three steps (Agent, Privacy, Voice), then an optional practice run:
 
1. **See it work first.** Runs "scroll down" as a dry run. No model, no key, no permission, nothing captured.
2. **Pick an agent.** Use ChatGPT, Claude or Antigravity if one is already signed in, add an API key for OpenAI, Anthropic, Gemini, OpenRouter or DeepSeek (stored in your login Keychain), or choose **Demo** (scripted, no key, no network) or **Local** (Ollama). Then read **what is sent and to whom**, and accept.
3. **Grant three permissions** to Rashy itself: Screen Recording, Accessibility and Microphone. Onboarding opens each Settings page. After Screen Recording, choose **Quit & Reopen**.
4. **Choose how speech becomes text.** Cloud, or an on-device model (Parakeet, Canary or Whisper) in the Voice step. The microphone test and the talk shortcut are on the same step.
5. **Practice run (optional).** Watch it search a practice app, or run a dry run on your own screen: Rashy plans steps, shows where it would act, and clicks nothing.
 
Then hold `⌃Space` and speak, or click the menu-bar icon and type. (On a Mac with more than one keyboard layout the default is `⌃⇧Space`.)
 
> **Heads up:** permissions granted to Terminal, iTerm, Cursor or VS Code do nothing for `Rashy.app`. They must go to Rashy itself.
 
### Modes
 
| Mode | What it does | Your pointer |
|---|---|---|
| **Dry run** | Plans the input and shows the companion at the target. Posts nothing. | Untouched |
| **Background** *(app default)* | Acts in the target app through Accessibility, else sends input to that app only. Another app can stay in front. | Never moves |
| **Drive** | Uses the real mouse and keyboard, like a person. Needs "Allow Drive mode" in Settings > Safety. | Moves; touching it takes over |
| **Guide** | Answers "how do I...?", then flies the companion to the spot, and can circle, highlight or draw. Never clicks or types. | Never moves |
 
### Instant commands
 
These skip the model entirely and run through the same safety gate and mode:
 
| Say or type | Runs |
|---|---|
| `scroll up` / `scroll down [N]` | `scroll` at the pointer or screen centre |
| `next tab`, `previous tab` | `press control+tab`, `press control+shift+tab` |
| `zoom in`, `zoom out` | `press cmd+=`, `press cmd+-` |
| `press cmd+t`, `press return` | `press ...` |
| `click`, `double click`, `right click` | At the pointer when you release the talk key |
| `type hello`, `type "see you at 5, ok"` | `type "..."` |
| `open Safari`, `open example.com` | Opens an app, folder or web page |
| `again`, `a little more` | Repeats the last scroll within 15 seconds |
 
Anything else goes to the model.
 
## How it works
 
```mermaid
flowchart LR
    S["Screen stream<br/>change-gated, timestamped"] --> P
    V["Voice<br/>partial transcripts"] --> D
    D{"Decision model<br/>for me? done? risky?"} --> P
    P["Planner model<br/>one command per line"] -->|each line as it is written| G
    D --> G
    G["Safety gate<br/>rules, risk, confirmation"] --> E["Executor<br/>mouse and keyboard"]
    E --> M["Your Mac"]
    M -->|fresh frames| S
    U["You: Esc twice,<br/>mouse or keyboard"] -.->|stop or pause| E
```
 
- **Continuous screen.** Only changed frames are sent, downscaled and timestamped. Retina and multi-display aware.
- **Streaming voice.** Partial transcripts are checked while you speak, so the agent starts as soon as the request is complete.
- **Line-by-line execution.** The planner writes one command per line, and each runs the moment it is complete. The first click runs while the model is still writing the second.
- **Decision model.** Bounded questions (is this speech for me, is the step done, is this action risky, is the plan stale) go to a model built for them.
- **Overlapping risk checks.** Each command is assessed as soon as its line arrives.
 
### Latency
 
Releasing the talk keys to first acknowledged action. 20 runs each, Apple M1 Pro, offline, simulated app acknowledging in 20 ms.
 
| Request | Rashy alone | With measured model times |
|---|---:|---:|
| Instant command ("scroll down") | 23 ms p50, 27 ms p95 | 24 ms p50, 33 ms p95 |
| Type into a field | 46 ms p50, 56 ms p95 | 1,232 ms p50, 1,408 ms p95 |
| Click a pixel (waits for safety decision) | 45 ms p50, 49 ms p95 | 1,678 ms p50, 1,816 ms p95 |
 
Model time is its time to first token (1.2 s median for Gemini 3.1 Flash Lite via OpenRouter in our runs). Speech-to-text is not included. Full tables: [BENCHMARKS.md](BENCHMARKS.md).
 
## Models
 
Pick the planner with a single `vendor:model` string.
 
| Provider string | Uses |
|---|---|
| `openai:<model>` | OpenAI Responses API, streamed |
| `openai-realtime:<model>` | OpenAI Realtime over WebSocket |
| `anthropic:<model>` | Anthropic Messages API, streamed |
| `gemini:<model>` | Google Gemini, streamed |
| `gemini-live:<model>` | Gemini Live API (audio and frames in) |
| `gemini-computer-use:<model>` | Gemini Computer Use, actions converted to commands |
| `openrouter:<model id>` | Any OpenRouter model, e.g. `openrouter:anthropic/claude-haiku-5.5` |
| `deepseek:<model>` | DeepSeek Chat Completions, e.g. `deepseek:deepseek-flash` (`deepseek-v4-pro` cannot read images) |
| `ollama:`, `lmstudio:`, `vllm:`, `openai-compatible:` | Local or self-hosted servers |
| `chatgpt:` or `chatgpt:<model>` | Your ChatGPT plan, no API key. Runs the Codex CLI you signed in with (`codex login`), locked down: no shell, apps, web search or MCP servers, read-only, ephemeral. In the app: Settings > Models > Use my ChatGPT plan |
 
On first launch Rashy picks the best working model from the public [benchmark](BENCHMARKS.md), one that passed every safety check. A model you choose always wins.

For a brain you start yourself, an OpenAI-compatible server uses `openai-compatible:<model>`: set `[base_urls]` → `openai-compatible = "http://127.0.0.1:8000/v1"` in `~/.config/rashy/config.toml`, or `RASHY_OPENAI_COMPATIBLE_BASE_URL`. Set `OPENAI_COMPATIBLE_API_KEY` only when authentication is required, or name another environment variable under `[keys]` → `openai-compatible`. In the app, Settings > Models > **Custom endpoint** takes a base URL (include the API path, such as `/v1`), a model ID and an optional API key stored in the Keychain for that URL; **Apply endpoint** starts the app's brain with it, and **Test connection** checks the server and lists its models. A brain started outside the app uses its own settings.
 
**Decision models** (`--decider`)
 
| Value | Notes |
|---|---|
| `openai:gpt-6-luna` | OpenAI Decisions API |
| `structured:<provider string>` | JSON answers from any provider above |
| `jev` / `jev:openrouter:typesafe/jev-1.14` | TypeSafe, directly or via OpenRouter (same key as the planner) |
| `nemotron` | NVIDIA Nemotron 3.5 Decision 8B on your own vLLM or SGLang server. No key, text only (`RASHY_NEMOTRON_BASE_URL`, default `http://127.0.0.1:8000/v1`) |
| `local` | Offline heuristics. Used when no key is set, or when the company refuses the saved key |
 
**Speech-to-text** (`--stt`): `openai:gpt-4o-mini-transcribe` (default), `deepseek:asr`, `gemini:<model>`, or on-device with no key:
 
| Model | Download | Notes |
|---|---|---|
| `parakeet:v3` | 670 MB | Recommended. 25 European languages |
| `canary:180m-flash` | 580 MB | English, French, German or Spanish |
| `whisper:small` | 250 MB | 99 languages, weaker on single words |
| `whisper:turbo` | 1.1 GB | 99 languages, slow on Intel Macs |
 
Push to talk always has a way to hear you. When the configured speech-to-text has no key or is down, Rashy uses a speech model already downloaded on your computer, then on a Mac Apple's on-device speech; nothing is sent anywhere on the fallback path. `rashy serve` and the app use `deepseek:asr` by themselves when DeepSeek is the model and no OpenAI key is set.

In the app, download a model under Settings > Voice and pick **Cloud** or the model in **Speech recognition**; the Voice step of onboarding offers the same choice. From the CLI: `rashy speech-model install parakeet:v3`, then `rashy serve --stt parakeet:v3`. Remove one with `rashy speech-model remove <model>`.
 
Keys are read from environment variables (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, ...) at call time and never written to disk. Rename one with `--key-env anthropic=MY_CLAUDE_KEY`. See `.env.example`.

A saved key the company refuses (HTTP 401/403) is treated like no key. `rashy serve` checks the safety checker's and speech-to-text's keys once at start with one free models request (and a live call that is refused switches too): the offline checker and speech on this Mac take over, the log says why once, and the app shows it in **What happened** and under **Settings > Models > API keys** until the key is replaced or removed. Keys pasted in Settings > Models are checked before they are saved; onboarding already did this.
 
## Command line
 
```bash
python3 -m venv .venv && source .venv/bin/activate
pip install -e ".[dev]"            # add ,voice for the microphone: ".[dev,voice]"
```
 
For CLI use, grant Screen Recording, Accessibility and Input Monitoring to the terminal you run it from. Then check your setup:
 
```bash
rashy doctor                       # permissions, visible key names, selected model, what to fix
```
 
**Dry run** on your real screen (prints commands and the OS events they would cause, injects nothing):
 
```bash
export OPENROUTER_API_KEY=...      # and OPENAI_API_KEY for the decision model
rashy run --dry-run --text "search for Jev in the browser" \
  --provider openrouter:anthropic/claude-haiku-5.5 --decider openai:gpt-6-luna
```
 
**Go live.** Rashy asks you to confirm first. Press **Esc twice** within one second to stop everything.
 
```bash
rashy run --live --text "search for Jev in the browser" \
  --provider openrouter:anthropic/claude-haiku-5.5 --decider openai:gpt-6-luna
```
 
**Voice and utilities**
 
```bash
rashy run --voice --provider gemini:gemini-3.1-flash-lite                 # microphone
rashy run --voice-file hello.wav --provider gemini:gemini-3.1-flash-lite
rashy replay runs/                 # timing table of the last run
make demo                          # scripted dry run, no key needed
make doctor                        # what is missing, in plain words
```
 
<details>
<summary><b>More CLI details</b></summary>
 
- `rashy doctor --ping` sends a short text request to each supported provider that has a key (may incur charges). Test one model with `rashy doctor --ping --ping-spec gemini:YOUR_MODEL_ID`. A ping that returns no text within 20 tokens says nothing about access and shows as a failed check.
- With `run --voice`, Rashy keeps listening if speech-to-text fails or the decision model cannot tell whether you addressed it, and reports each kind of failure once.
- With `run --voice-file`, if the file ends without an accepted request the command exits with code `3` (a transcription or decision failed) or `1` (silence or background speech only).
- `rashy models --refresh` re-fetches the model list. `network (cache write failed)` means the `catalog` folder under your `data_dir` is not writable.
- Hide any app from capture with `--exclude-app <bundle id>`.
 
</details>
 
<details>
<summary><b>Command grammar</b></summary>
 
```
move X Y            click X Y [left|right|middle] [xN]     double X Y
drag X1 Y1 X2 Y2    scroll X Y DX DY                        type "text"
press KEY[+KEY]     hold KEY | release KEY                  wait MS
hold mouse [left|right|middle] | release mouse
inspect X Y W H     say "short spoken reply"                done "summary"
task add "..." | task activate ID | task done ID | note "..."
point "Click the \"Apply\" button"   (pointer lane, when configured)
press #N            type #N "text"      focus #N             (accessibility element N)
open "Safari"       open "Downloads"                        (app or folder)
open "https://example.com"   open "mailto:hello@example.com"  (web page or mail draft)
point X Y ["label"] | point #N ["label"]                     (Guide mode: show, never act)
circle X Y R        arrow X1 Y1 X2 Y2   highlight X Y W H    clear   (ink on the overlay)
```
 
Coordinates are screenshot pixels; the executor maps them to screen points. When the app limits itself to one target app, each turn also lists that app's accessibility elements as `#N`, and the model can act on an element by number instead of guessing pixels. The app re-checks the element right before acting and refuses if it changed.
 
`open` accepts localized app names. If several installed apps match at the same level, nothing opens: use the exact filename or bundle identifier. `mailto:` supports only `subject` and `body`, and Private mode refuses mail drafts.
 
</details>
 
## Live mode (preview)
 
Live mode keeps one realtime multimodal model connected. It hears you continuously, sees the screen as it changes (about one frame a second while you talk), and acts through tool calls while you are still speaking. It is separate from the `--live` CLI flag, which only turns off dry-run.
 
| Tool | What it does |
|---|---|
| `act` | Runs command lines |
| `find` | Resolves a described target via the accessibility tree first, then a grounding model |
| `check` | Asks the decision model whether something is done |
| `say` | Shows text in the speech bubble |
| `task` | Hands longer multi-step work to the regular planner |
 
- **Same safety.** Every action goes through the same gate, modes and Esc-twice stop. Raw coordinates are accepted only near something `find` returned.
- **Privacy.** Live streams your voice and screen to the Live model while on. In Private mode only the app you pick is captured and everything outside its windows is masked. Password field values are never read.
- **Providers.** `live_provider` in `rashy.toml`: `gemini-live:<model>` (default) or `openai-realtime:<model>`. `qwen:<model>` is experimental (CLI only). `fake:fixture` runs offline for tests.
- **Turn it on** with **Live** in the app's popover.
 
Live mode is a preview. Results with real models are still being measured, and the OpenAI Realtime backend has not been run against the live API yet.
 
<details>
<summary><b>Headless Live and benchmarks</b></summary>
 
```bash
app/build/rashy-client connect --target-app FixtureApp --mode background --live
```
 
The headless client sends no microphone audio, so Live sees the screen but does not hear you. It is for tests and benchmarks. `rashy bench live` compares Live mode with the planner loop on `FixtureApp` (success rate, median and p95 latencies, and a split of time to first action). Add `--clients headless,overlay` to include the companion overlay. Every run goes to `results.json`.
 
</details>
 
## Use it from other agents (MCP)
 
`rashy mcp` serves MCP over stdio. Put your provider keys in the environment the server starts in. If a client cannot find `rashy`, use the full path from `command -v rashy`.
 
```bash
claude mcp add rashy -- rashy mcp                     # Claude Code
```
 
```toml
# Codex: ~/.codex/config.toml
[mcp_servers.rashy]
command = "rashy"
args = ["mcp"]
```
 
```json
// Cursor: .cursor/mcp.json
{ "mcpServers": { "rashy": { "command": "rashy", "args": ["mcp"] } } }
```
 
| Tool | What it does |
|---|---|
| `rashy_observe` | Latest screen frame plus label, mode and tasks |
| `rashy_run_task` | Start a task (`text`, `mode`, optional `provider` and `decider`). Returns a task id |
| `rashy_task_status`, `rashy_tasks` | Follow one task or list them |
| `rashy_act` | Send command lines, validated and passed through the safety gate |
| `rashy_decide` | Ask the decision model typed questions about the current frame |
| `rashy_point` | Hand one mouse step to the optional pointer lane |
| `rashy_stop` | Stop the planner and cancel pending commands |
| `rashy_set_mode` | Switch between `dry-run`, `background`, `drive` and `guide` while idle |
 
With `rashy serve` running and the app connected, the MCP server drives the app through the same brain. With no app connected, it captures the screen itself and runs in dry-run only.
 
**HTTP transport.** Set `RASHY_MCP_TOKEN` to a random secret (`openssl rand -hex 32`), run `rashy mcp --http 127.0.0.1:8766`, and send `Authorization: Bearer <token>` to `http://127.0.0.1:8766/mcp`. It binds to localhost only. Anyone with the token can use the brain and see screen images, so share it only with trusted clients.
 
## Safety
 
Rashy acts for you, stays out of your way, and can always be stopped.
 
- **Asks before what you cannot undo.** Sending a message or email, deleting, purchases and payments, and entering credentials ask first, as do quitting an app and closing a window or tab. Settings > Safety can turn most confirmations off; quit and close always ask. Actions needing confirmation show a countdown pill with **Cancel** and **Now**, and no answer means no.
- **Esc twice stops everything.** Within one second; held keys are released. `--live` refuses to start if it cannot listen for this.
- **Your input wins.** In the CLI and in Drive and Dry run, moving the mouse or typing stops the agent. In Background mode you keep working elsewhere. With a gamepad or head pointer, set Settings > Safety > Pointer tolerance to **Assistive**.
- **Background by default in the app.** The CLI stays dry-run unless you pass `--live` and confirm. Drive mode is its own opt-in.
- **Passwords stay out.** Password and secure field values are never read or sent.
- **No telemetry.** Timing logs stay local under `runs/`.
 
Report vulnerabilities privately: see [SECURITY.md](SECURITY.md).
 
## Privacy
 
While Rashy runs, it streams your screen to the model you pick, like other screen agents. A first-run screen says so before any frame is sent, and the menu bar shows what goes where ("Screen → OpenAI" while working, "Shared with OpenAI when you ask" while idle).
 
| | Whole screen (default) | Private mode (one app) |
|---|---|---|
| **Screen frames** | Every window on the display you use | That app's windows only, the rest black |
| **Voice** | While you hold the talk key, or always while Live is on | Same |
| **Accessibility text** | The app being acted on; never password fields | That app only; never password fields |
 
| Who gets it | What | How often |
|---|---|---|
| Your model (OpenRouter, OpenAI, Anthropic, Google, DeepSeek) | Newest frame, task, accessibility text, your notes for the app in use | Once per planning turn |
| Live model (Google by default, or OpenAI) | Voice and screen | While Live is on, about 1 frame a second while you talk |
| DeepSeek, if it is your model, no OpenAI key is saved and no speech model on this Mac is selected | Push-to-talk audio | Per push to talk |
| OpenAI, if its key is saved | Push-to-talk audio, unless a speech model on this Mac is selected; the action and frame for the safety check | Per push to talk; per click or typed text |

On push to talk, if the configured speech-to-text cannot transcribe, Rashy uses a speech model downloaded on this Mac, then on a Mac Apple's on-device speech. Nothing is sent on that fallback path.
 
A local model keeps everything on your Mac. Switch between whole screen and Private mode in Settings > Privacy. Private mode never falls back to sharing your whole display. Windows and Linux previews name every hosted service and send nothing until you agree (`rashy-client --text`, or `--yes`); consent is kept in `~/.rashy/client-consent.json`.
 
<details>
<summary><b>Voice that stays on your Mac</b></summary>
 
`--stt whisper-local` (app: Settings > Voice > "Voice stays on this Mac") transcribes on a Whisper server on this machine. Rashy sends audio only to a literal loopback address (`127.0.0.1` or `::1`), never follows redirects, ignores proxy settings for the call, and sends no key. Live mode is refused while it is on. The text of your request still goes to your chosen model.
 
No model is bundled. Install the server once (tested with whisper.cpp v1.9.5, commit `d1be6fde11ac6e0407606b4e42fe72d34add8037`):
 
```bash
git clone --depth 1 --branch v1.9.5 https://github.com/ggml-org/whisper.cpp
cmake -S whisper.cpp -B whisper.cpp/build -DCMAKE_BUILD_TYPE=Release -DWHISPER_BUILD_SERVER=ON -DWHISPER_SDL2=OFF -DWHISPER_CURL=OFF
cmake --build whisper.cpp/build -j 8 --target whisper-server
curl -L --fail -o whisper.cpp/models/ggml-base.bin \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin
shasum -a 256 whisper.cpp/models/ggml-base.bin   # 60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe
whisper.cpp/build/bin/whisper-server --host 127.0.0.1 --port 8178 \
  --inference-path /v1/audio/transcriptions -l auto -m whisper.cpp/models/ggml-base.bin
rashy doctor --stt whisper-local --stt-language es   # does the local server answer?
```
 
Use a multilingual model (not `.en`) for other languages, and `-l auto`. For another port, set `RASHY_WHISPER_LOCAL_BASE_URL=http://127.0.0.1:PORT/v1`.
 
</details>
 
## Configuration
 
<details>
<summary><b>Speech language</b></summary>
 
If short push-to-talk clips are transcribed in the wrong language, set an ISO 639-1 code in `~/.config/rashy/config.toml`:
 
```toml
stt_language = "fr"
```
 
Restart the brain afterward (quit and reopen the app if it starts the brain for you). For a self-started brain you can set `RASHY_STT_LANGUAGE=fr` instead. On the CLI use `--stt-language es` (also `fr`, `de`, `pt-BR`, `ar`, `hi`, `zh`, `ja`, `ko`, `ru`, ...). The code goes to speech-to-text and tells the planner how to read you; commands stay English. Leave it unset for auto-detection. Live mode detects language itself.
 
On-device Canary honors this for `en`, `fr`, `de` and `es`. Parakeet and Whisper detect the language themselves.
 
</details>
 
<details>
<summary><b>Per-app notes</b></summary>
 
Instructions the model follows in one app only. They are sent only while that app is the target or in front, and they never turn confirmations off. Up to 10 apps, 5 notes each, stored in `~/.rashy/app-notes.json`. In the app: Settings > Privacy > Notes for one app. Set `app_notes = false` in the config to never send them.
 
```bash
rashy notes add Mail "Sign emails with 'Best, Sam'"
rashy notes                        # list
rashy notes remove Mail            # or: rashy notes clear
```
 
</details>
 
<details>
<summary><b>Running your own brain</b></summary>
 
When nothing answers at `ws://127.0.0.1:8765/v1/session`, the app starts the brain from this folder's `.venv` (or via `uv run`) and stops it on quit. Keys pasted in the app go to your login Keychain and are handed only to that brain's environment. Never over the network, never to files or logs. Log: `~/Library/Logs/Rashy/brain.log`.
 
To run it yourself (another port, remote machine, keys from your environment), start it first, or turn off "Start the brain automatically" in Settings. Keys saved in the app are not sent to a brain you started, so export them first:
 
```bash
rashy serve --provider openrouter:anthropic/claude-haiku-5.5 --decider openai:gpt-6-luna
```
 
</details>
 
<details>
<summary><b>Ollama-compatible gateway that needs a Bearer key</b></summary>
 
Set `OLLAMA_API_KEY` in the environment of the process that starts the brain, and the gateway URL in `~/.config/rashy/config.toml`:
 
```toml
[base_urls]
ollama = "http://127.0.0.1:12345/v1"
```
 
Use HTTPS for a gateway on another host. The key goes only to that address. `openai-compatible:<model>` keeps its own `OPENAI_COMPATIBLE_API_KEY`. To read from a different variable, name it under `[keys]`, e.g. `ollama = "OPENAI_COMPATIBLE_API_KEY"`. The app has no Ollama key field yet, so use a brain you start yourself.
 
</details>
 
<details>
<summary><b>Pointer lane (optional)</b></summary>
 
With `RASHY_POINTER=dexter` and `RASHY_DEXTER_URL=ws://host:port/ws` pointing at a running Dexter-1 server, the planner can write `point "Click the \"Apply\" button"` and a small pointer model finds the target. Its clicks, scrolls and drags go through the same safety gate and modes, and it only sees frames of the one app the client targets. A step takes about 0.95 s on an M1 Pro (MLX).
 
The instruction text and the app's frames go to that server. For a remote one, use `wss://` or an SSH tunnel and set `DEXTER_SERVER_KEY` (server) and `RASHY_DEXTER_KEY` (Rashy). `ws://` to another host is refused unless `RASHY_DEXTER_ALLOW_CLEARTEXT=1`. `rashy doctor` checks the connection.
 
</details>
 
## Platform notes
 
<details>
<summary><b>Installing with an AI coding agent</b></summary>
 
An agent can download and build Rashy, but only you can grant macOS permissions, and they must go to **Rashy**, not the agent's terminal or editor.
 
Agent steps:
 
```bash
curl -fsSL https://eniyos.github.io/rashy/install.sh | sh
# or, from source:
git clone https://github.com/eniyos/rashy && cd rashy && make app && open app/build/Rashy.app
```
 
Your steps, in the Rashy window: pick an agent and key (or **Demo** / **Local**), accept the disclosure, enable Rashy under System Settings > Privacy & Security > Screen & System Audio Recording, then Accessibility, then Microphone, then choose how speech becomes text (Cloud or an on-device model). (On macOS 27.3+ the Accessibility page is called System & App Protection Override.) Choose **Quit & Reopen** after Screen Recording.
 
Then the agent verifies:
 
```bash
cat ~/Library/Application\ Support/Rashy/readiness.json   # empty "problems" list when ready
make doctor                                               # source checkout; "Rashy.app's own permissions" is the section that counts
```
 
The app writes `readiness.json` on open and on every request: permissions, whether a key is saved, the talk shortcut. Never a key, never your text.
 
</details>
 
<details>
<summary><b>Windows and Linux previews</b></summary>
 
Both are previews and need more testing on real machines. Nothing is captured or sent before you agree to the services named.
 
**Linux x86_64.** The one-line installer puts the AppImage at `~/.local/bin/rashy`. Running it without arguments checks the connection and exits. For a downloaded AppImage, run `chmod +x Rashy-linux-x86_64.AppImage` and use `./Rashy-linux-x86_64.AppImage` in place of `rashy`.
 
**Offline demo with a simulated screen** (two terminals, no other Rashy brain running):
 
```bash
rashy brain --provider fake:demo --decider local     # terminal 1: wait for "brain listening"
rashy client --fake --mode dry-run --text hi         # terminal 2: expect ok=true and a dry-run message
```
 
Press Ctrl+C in the first terminal to stop. `--fake` sends a test image, never your screen.
 
**Python CLI:** `rashy run --provider fake:demo --decider local --text hi`.
 
</details>
 
<details>
<summary><b>Building and rebuilding the Mac app</b></summary>
 
```bash
make app                  # ad-hoc signed
make app-debug            # faster debug build
make app-stable           # self-signed identity, keeps permissions across rebuilds
```
 
Every ad-hoc build gets a new signature, and macOS ties Screen Recording, Accessibility, Input Monitoring and Microphone to it, so permissions silently stop working after a rebuild (Settings still shows them on, for the old build). If you rebuild often, use `make app-stable`: it creates a self-signed identity in its own keychain (`app/scripts/local-identity.sh`) and signs every later build with it. The identity stays on your Mac and is not a Developer ID. Switching an existing install needs one last round of granting.
 
| Permission | Why |
|---|---|
| Screen Recording | Frames for the model |
| Accessibility | Pressing buttons, focusing fields, inserting text, posting input, noticing when you touch the mouse or keyboard |
| Microphone | Push to talk, open only while the talk key is held |
| Input Monitoring | Only if macOS refuses the listen-only input tap without it |
 
If capture cannot start, the overlay says why. A headless client for scripts and CI shares the same stack:
 
```bash
app/build/rashy-client doctor
app/build/rashy-client connect --brain ws://127.0.0.1:8765 --mode background --target-app FixtureApp
```
 
Background mode is tested end to end against `FixtureApp`: Rashy typed into its search field, pressed Search, read back "Results for Jev" through Accessibility, and the frontmost app stayed put. Swift tests run offline: `cd app && ./scripts/test.sh` (use this instead of plain `swift test` with only the Command Line Tools).
 
</details>
 
## FAQ
 
**Do I need an API key?** Not to try it. The Demo model is scripted and offline, and a local Ollama model needs no key. For real work, one OpenRouter key covers most models, and OpenAI, Anthropic and Gemini keys work directly.
 
**Where do my keys go?** The app keeps them in your login Keychain and passes only the ones the brain needs to the brain it starts, as environment variables of that one process. A brain you start yourself, and the CLI, read your environment. Keys are never written to files or logs, and provider errors that echo a key are scrubbed.
 
**What leaves my Mac?** See [Privacy](#privacy). Pick a local model if nothing should.
 
**Will it take over my mouse?** Only in Drive mode, which you must allow in Settings. Esc twice stops everything in every mode.
 
**The app can't find its brain.** Run `make app` in the Rashy folder (it records where the brain lives), then click Retry. `make doctor` explains anything else missing.
 
**Do I need Xcode?** No. The Command Line Tools build and test everything.
 
**Intel Mac?** Not supported or tested. `Rashy-macOS.dmg` is Apple silicon only, and a source install stops at the `cryptography` package, which since v49 ships no Intel wheel and needs a Rust toolchain and OpenSSL 3 to build. Rashy does not pin an older version because those have known security advisories. To try anyway, at your own risk: install [Rust](https://rustup.rs) and Homebrew's `openssl@3`, run `export OPENSSL_DIR="$(brew --prefix openssl@3)"` and `make app` (see the [cryptography docs](https://cryptography.io/en/latest/installation/#building-cryptography-on-macos)). Other parts may still not work.
 
## Roadmap
 
- [ ] Signed and notarized downloads, so the first open needs no workaround
- [ ] MCP server: more tools and remote brains
- [ ] More providers and decision backends
- [ ] Published latency benchmarks across models
 
## Contributing
 
Pull requests are welcome. Tests run offline with no network and no real input. Read [CONTRIBUTING.md](CONTRIBUTING.md) for setup and the rules that keep this safe to run on people's machines.
 
Every change is reviewed by the maintainer. Outside pull requests are ported into our tree with their tests, with the PR named in the commit and its author added as co-author. Nothing lands unless `make ci` passes (offline tests, secret scan, dependency audit, workflow policy). Details: [How we review contributions](CONTRIBUTING.md#how-we-review-contributions).
 
```bash
make test                     # Python tests, then Swift tests (CI runs the same on macOS)
```
 
## License
 
MIT. See [LICENSE](LICENSE).
 
Rashy is open source under the MIT license. Upstream copyright and attribution notices are preserved in [LICENSE](LICENSE) and [NOTICE](NOTICE); Rashy is an independent product and is not affiliated with OpenAI.
 
The optional pointer lane talks to [Dexter-1 0.8B](https://huggingface.co/SteelmanLabs/Dexter-1-0.8B) by Steelman Labs, whose model and [server code](https://github.com/Steelman-Labs/dexter) are Apache 2.0. Neither is bundled.
 
