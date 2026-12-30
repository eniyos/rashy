# Rashy 3

**Design roadmap · Pure Rust · Windows & macOS · Based on `main` at `d2a8605`**

Make Rashy noticeably faster, safer and more accurate — especially on **cheap, low-reasoning models** such as **GPT-6 Luna Low**, **Gemini Helium Low**, **Claude Haiku 5.5**, and local **Qwen3-VL** models — while keeping one fast, lightweight Rust binary with zero Electron or Python runtime bloat.

[Dive 2 scorecard](#dive-2-completion-scorecard) · [Why Dive 3](#why-dive-3) · [Cheap-model accuracy & speed](#accuracy-and-speed-for-cheap-models) · [Safety, isolation & MCP](#safety-isolation-and-mcp) · [Voice & macOS](#voice-and-cross-platform-polish) · [Validation & build order](#validation-and-build-order) · [Research notes](#research-notes)

---

## Dive 2 completion scorecard

Rashy 2 (`v2.0.0`, `v2.0.1`, and merged PRs #2, #3, #6, #8, #9, #11 plus Issue #10 and CI) delivered almost the entire `DIVE2.md` architecture in pure Rust. Here is what is already live on `main` versus what carries into Dive 3:

| Dive 2 Pillar | Status on `main` (`d2a8605`) | Implementation |
|---|---|---|
| Concurrent session prep & scoped readiness cache | **Shipped** | [prepare.rs](../../crates/rashy-agent/src/prepare.rs), [readiness.rs](../../crates/rashy-providers/src/readiness.rs) |
| Deterministic Rust controller & finite-choice ranking ("none of these") | **Shipped** | [controller.rs](../../crates/rashy-agent/src/controller.rs), [local.rs](../../crates/rashy-agent/src/local.rs) |
| Streamed JSONL / envelope action execution & Single Desktop Execution Gate | **Shipped** | [stream_parser.rs](../../crates/rashy-providers/src/stream_parser.rs), [gate.rs](../../crates/rashy-agent/src/gate.rs) |
| Adaptive steering, task records, draft binding & barge-in audio ring | **Shipped** | [steerer.rs](../../crates/rashy-voice/src/steerer.rs), [task_record.rs](../../crates/rashy-agent/src/task_record.rs), [ring.rs](../../crates/rashy-voice/src/ring.rs) |
| Context-aware speech corrector, Moonshine Medium & Russian GigaAM v4 | **Shipped** | [corrector.rs](../../crates/rashy-voice/src/corrector.rs), [russian.rs](../../crates/rashy-core/src/russian.rs) |
| Targeted UIA snapshots, event-driven watcher & background verification | **Shipped** | [engine.rs](../../crates/rashy-uia/src/engine.rs), [watcher.rs](../../crates/rashy-uia/src/watcher.rs), [verify.rs](../../crates/rashy-agent/src/verify.rs) |
| Dive Lens overlay, bounded input tracking & emergency release | **Shipped** | [lens.rs](../../crates/rashy-cursor/src/lens.rs), [lens_flow.rs](../../crates/rashy-agent/src/lens_flow.rs), [input.rs](../../crates/rashy-cursor/src/input.rs) |
| Compact monotone notch, hide notch, close to tray & single-instance relaunch | **Shipped** | [notch.rs](../../crates/rashy-app/src/notch.rs), [instance.rs](../../crates/rashy-app/src/instance.rs) |
| Network health diagnosis, bounded offline retry & BYOK error preservation | **Shipped** | [network.rs](../../crates/rashy-core/src/network.rs), [byok.rs](../../crates/rashy-providers/src/byok.rs), [claude_stream.rs](../../crates/rashy-providers/src/claude_stream.rs) |
| Dive Arena deterministic replay gates & Windows/macOS PR CI | **Shipped** | [arena.rs](../../crates/rashy-agent/src/arena.rs), [.github/workflows/ci.yml](../../.github/workflows/ci.yml) |
| Speaker verification & spoken feedback scaffolds | **Partial** | [speaker.rs](../../crates/rashy-voice/src/speaker.rs), [speech_out.rs](../../crates/rashy-voice/src/speech_out.rs) — local enrollment UI & TTS weights remain opt-in |
| Apple Silicon macOS port | **In Progress** | [PR #1](https://github.com/eniyos/rashy/pull/1) — Windows checks passed; awaiting rebase onto `main` + `macos-15` CI |
| Real-model fixture scorecard (`GPT-6 Luna Low`, `Gemini Helium Low`, etc.) | **Carries into Dive 3** | Currently replay-only (`arena --trials 20`); needs repeatable live fixture scoring |
| Optional local decision / click grounding models | **Carries into Dive 3** | Kept separate until proven faster/more accurate than Rust rules + UIA on laptops |

---

## Why Dive 3?

Dive 2 made the local pipeline fast (0 ms deterministic replay gates, pre-speech local launches, instant Stop). Now the remaining accuracy failures and slowdowns happen at the **boundary between the desktop and a cheap, low-reasoning planner** (`GPT-6 Luna Low`, `Gemini Helium Low`, `Claude Haiku 5.5`):

1. **Wrong-control clicks after layout changes.** Cheap models sometimes pair the right label with a neighbor's ID, click a button behind an open dropdown/dialog, or fall back from a stale ID to a loose substring match (e.g., clicking a terminal titled `"213x62"` when trying to press Calculator's `"1"`).
2. **Slow round-trips vs. blind batches.** Single-step turns burn seconds on network latency, while unchecked multi-step batches keep clicking blindly after an earlier step fails or opens an unexpected modal.
3. **Pixel guessing on dense or custom UIs.** Low-reasoning models struggle with raw `(x, y)` coordinates on unlabeled icons, web tables, and canvas tools.
4. **Fixed waits and generic prompts.** Static settle sleeps add hundreds of milliseconds per step, one-size-fits-all prompts miss model-specific failure habits, and stalled turns spin in circles instead of escalating once to a stronger model.
5. **No coding-agent bridge or hard local Confirm barrier.** Coding agents (Claude Code, Codex, Antigravity, Cursor, OpenCode, T3 Code) cannot drive Rashy's fast Rust UIA engine over MCP, and risky actions still rely on text prompts instead of an un-bypassable native Confirm dialog.

### What stays

Keep **100% pure Rust**, single-binary packaging (target `<= 25 MiB` stripped), local **Moonshine Medium / GigaAM v4 + Silero VAD**, UIA/AX-first perception, and the user's chosen subscription CLIs (**Antigravity, Codex, Claude, Cursor, OpenCode, Grok, Kiro, Pi**) or **BYOK / local endpoints**. No Electron, no Python runtime, no mandatory GPU, and no always-on cloud video upload.

### What we are adopting from recent open-source Skydive systems

| Project | Adopt in Dive 3 | Evaluate separately |
|---|---|---|
| **[DeskDive](https://github.com/lymvista/DeskDive)** · [site](https://deskdive.dev/) | Native un-bypassable `Confirm` HUD dialog, `WDA_EXCLUDEFROMCAPTURE` / `sharingType = .none` HUD exclusion, `[privacy] excluded_apps`, Windows out-of-process UIA Job Object helper (`--uia-helper`), `rashy mcp` + `rashy connect` for coding agents, `<= 25 MiB` binary budget | Linux X11/Wayland backend, multi-client external surface daemon |
| **[Freefall](https://github.com/walidboulanouar/freefall)** | Layer-first element tables (`menu`/`popover`/`sheet`/`dialog` listed first + `ancestor`/`help`/`dialog` metadata), pre-click `stale_target` re-verification, `first_press` speculative risk prefetch, change-driven `settle`, window-pinned `stream_guard`, sanitized per-app user notes (`app-notes.json`), real-model fixture benchmarks (`gpt-6-luna` scored 87% success / 100% safety / 3.8s median / $0.0012/task) | Dedicated cloud decider model on every turn |
| **[Benson](https://github.com/kenveroworks/benson)** | `ModelPromptProfile` per-model prompt/schema tuning without breaking shared prompt caching, opt-in **Stuck-Turn Deep Model Escalation**, OpenAI WebSocket + local OpenAI-compatible presets (Ollama / LM Studio / OpenRouter), dormant wake-word grammar guard (`"Rashy, open..."` vs side talk) | `Earlybird-29M` tiny bundled ASR, `Smart Turn v3.2` ONNX end-of-turn detector, `Swooplet-Omni-2B` local clicker, `Paradee` local TTS |
| **[openSkydive](https://github.com/ThinkFlowLab/openSkydive)** | Inline per-step checks in multi-step plans (`expect_text`, `expect_focus`, `expect_enabled`), **quick-click pipelining** (skip full screenshot & full tree re-walk between consecutive numbered clicks — drove Windows click speed from 16 → 149 clicks/min with 0 misses), ignore ticking clocks during settle, real-desktop click-speed benchmark | Separate local vision-model `watch_and_click` server |
| **[OpenDive](https://github.com/elreco/opendive)** | **Set-of-Mark numbered badges (`#1..#48`)** on screenshots + zero-LLM `"Show numbers"` / `"Click 7"` voice fast-path, moving-target / reordering-list safety tests, Excalidraw Mermaid workflow hints | Cua Driver / Electron wrapper, GPT-Live continuous video |
| **[PR #12](https://github.com/eniyos/rashy/pull/12)** (selective fixes) | Exact-unique-name override over mismatched neighbor IDs, no loose substring fallback on stale IDs or `< 3`-char queries, natural voice stop phrases (`"okay, stop"`, `"stop it"`, `"stop drawing"`), macOS Bluetooth HFP mic -> built-in mic fallback | Pre-v2.0 macOS port & Cohere Nano ASR swap |

---

## Accuracy and speed for cheap models

```mermaid
flowchart TD
    Speech["Voice + Smart Turn + Natural Stops"] --> State["Session State + Per-App Notes"]
    UIA["Layer-First UIA / AX Tree"] --> State
    SoM["Optional Numbered Badges (#1..#48)"] --> State
    State --> Fast{"Local Fast-Path or Click #N?"}
    Fast -->|Yes| Gate
    Fast -->|No| Profile["ModelPromptProfile (Luna Low / Helium Low)"]
    Profile --> Stream["Verified Plan Stream + Speculative First-Press Prefetch"]
    Stream --> Guard["Window-Pinned Stream Guard + Inline Step Checks"]
    Guard --> Gate{"Ready + Pre-Click Re-Read + Confirm HUD?"}
    Gate -->|Stale or Stuck 2x| Escalate["Optional 1-Turn Deep Model Escalation"]
    Escalate --> Gate
    Gate -->|Pass| Exec["Single Rust Executor + Quick-Click Pipeline"]
    Exec --> Settle["Change-Driven Settle (Clock-Ignored)"]
    Settle --> State
```

### 1. Layer-first UIA tables and exact pre-click verification (`stale_target`)

Low-reasoning models perform dramatically better when the accessibility tree removes ambiguity *before* they generate a single token:

- **Active overlay layers first.** Tag elements belonging to an open `menu`, `popover`, `sheet`, or `dialog` and emit them at the top of the snapshot. Cheap models stop clicking a same-named button behind a modal.
- **Disambiguate unlabeled icons.** Include `help` (tooltip), nearest named `ancestor`, and enclosing `dialog` title on unnamed interactive controls so small models stop guessing what icon-only buttons do.
- **Strict `Protected` vs. `Unavailable` separation.** Explicitly mark password/credential controls (`IsPassword` / `AXSecureTextField`) as `Protected` so their values never reach the prompt and auto-submit is blocked; never collapse a helper timeout into `"not protected"`.
- **Smarter `find_node` resolution (from PR #12).**
  - If the model supplies an ID (`e12`) *and* a name (`"7"`) that exactly matches **one** other interactive element, trust the exact unique name.
  - If a non-empty ID is missing (window/list changed) or the name query is `< 3` characters, **never** fall back to loose substring matching (`contains`).
- **Pre-click live re-read (`stale_target`).** Immediately before clicking by ID, verify the exact foreground HWND (with `DWMWA_EXTENDED_FRAME_BOUNDS` visible geometry on Windows), control role, name, and center point. If the list reordered or a control morphed (for example into a destructive button), abort with `stale_target` and refresh instead of clicking the wrong target.

### 2. Verified multi-step plans (`run_plan`) with quick-click pipelining

Cheap models lose the most wall-clock time to repeated round-trips. Let them send short, safe batches that self-verify locally:

- **Optional per-step local assertions.** Allow any step in a batch to specify lightweight checks: `expect_text`, `expect_focus`, `expect_enabled`, `expect_window`, or `expect_dialog_gone`.
- **Fail-fast batch halting.** Stop executing remaining steps immediately if:
  1. an assertion fails (except forgiving whitespace/case normalization on intermediate typing steps — the final step's check stays strict),
  2. a new dialog, modal, or sheet opens unexpectedly,
  3. a clicked control's label changes unexpectedly after press,
  4. a later step is consequential (send/delete/buy/terminal) and needs confirmation, or
  5. the user speaks a correction or presses `Esc`.
- **Quick-click pipelining.** When step *k* is a numbered-element click with no visual check and step *k+1* is another numbered-element click in the same window, skip taking an intermediate screenshot and skip walking the entire UIA tree — wait briefly for the app's UIA change event to settle (ignoring ticking clocks/timers), re-read *only* the next target element to confirm it is not stale, and click immediately.

### 3. Numbered visual badges (Set-of-Mark) + `"Click number 7"` voice mode

Whenever a task hits a web canvas, Electron app, or dense toolbar where UIA labels are missing or duplicated:

- **Model-side Set-of-Mark badges.** Automatically draw crisp, high-contrast numbered tags (`#1`–`#48`) anchored to the top-left of interactive candidate rects on the screenshot sent to the model (keeping the user's actual desktop clean). `GPT-6 Luna Low` and `Gemini Helium Low` only need to output `click #7` instead of estimating `(x, y)` pixels.
- **Zero-LLM spoken numbering (from OpenDive).** Add instant local commands:
  - `"Show numbers"` renders click-through numbered badges over the active window's interactive controls for 20 seconds.
  - `"Click 7"` / `"Click number seven"` clicks badge `#7` directly in `< 20 ms` with **zero model call** and strict bounds validation (malformed or expired numbers cancel cleanly without ever guessing).

### 4. Speculative first-press prefetch, change-driven settle, and window-pinned stream guard

- **Change-driven settle (`settle`).** Replace fixed post-action sleeps with an event-driven settle watcher: return as soon as the expected UIA/DOM mutation or changed pixel tile stabilizes, filtering out periodic background noise (taskbar clocks, cursor blink, video playback).
- **Speculative first-press risk prefetch.** While the planner is streaming its first tokens, deterministically score the top pressable UIA candidate whose label best matches the spoken request and pre-compute its safety/window-binding check. When the model emits that exact element on the same screen revision, the execution gate clears in **0 ms**.
- **Window-pinned stream guard.** Track whether each streamed step can open or switch windows (`open_app`, `open_url`, `alt+tab`, `win`, `cmd+tab`). Pause any queued downstream clicks/typing in the stream the moment a window-changing action runs, and resume only after a fresh snapshot confirms the destination window.

### 5. Per-model prompt profiles + opt-in stuck-turn deep escalation

Cheap models fail in distinct, repeatable ways. Tuning one shared mega-prompt for all of them bloats tokens and regresses other families:

- **`ModelPromptProfile` registry.** Keep one stable shared base prompt (preserving provider prompt caches), plus short, benchmark-verified per-family addenda and compact tool descriptions matched by model ID:
  - `gpt-6-luna` (Low): strict concise JSONL schema, `store: false`, explicit Windows/macOS shortcut reminder, anti-premature-done rule.
  - `gemini-helium` (Low): strict single-JSON/JSONL envelope enforcement, concise UIA-first bias, explicit refusal to narrate prose or hallucinate unseen clicks.
  - `claude-haiku`: compact native tool/stream schema preserving ephemeral prompt caching.
  - Local small VLMs (`qwen3-vl`, Ollama / LM Studio): shorter element cap, Set-of-Mark enabled by default on screenshots, tighter retry budget.
- **Opt-in Stuck-Turn Deep Model Escalation.** Keep fast/cheap models (`Gemini Helium Low`, `GPT-6 Luna Low`) as the default workhorse for 90%+ of steps. When enabled in Settings, if the fast model stalls (2 consecutive `stale_target` / no-progress rounds, or a complex visual/canvas check fails), escalate **only that recovery turn** to a user-chosen stronger model (`Gemini Neon`, `Codex Medium`, `Claude Sonnet`) and drop straight back to the cheap model once unstuck.
- **Fast transports & local endpoints.** Add persistent OpenAI WebSocket mode (with automatic REST fallback) and 1-click **OpenRouter / Ollama / LM Studio** presets alongside existing subscription CLIs.

### 6. Per-app user notes (`app-notes.json`) with injection hygiene

Let users teach Rashy short habits per app (e.g., *"In Excalidraw, prefer Mermaid import for flowcharts"*, *"In WhatsApp, never send until I say Send"*, *"In Gmail, sign off as Rashy"*):

- Stored locally in an owner-only `%APPDATA%\Rashy-Computer\app-notes.json` (or `~/Library/Application Support/Rashy-Computer/app-notes.json`).
- Strictly bounded (`<= 10` apps, `<= 5` lines per app, `<= 200` chars per line) so notes never crowd cheap-model context windows.
- Injected **only** when that exact app owns the target window.
- Stripped of prompt-injection sequences (code fences, XML/role tags, markdown headings, separator runs) and **never read by the safety gate**, so an app note can never authorize sending, deleting, or bypassing confirmation.

---

## Safety, isolation and MCP

### 1. Local un-bypassable Confirm dialog

For consequential actions (Send, Delete, Buy, Install, Terminal, System Settings, or ambiguous destructive targets):

- Render a compact native **Confirm / Cancel** HUD dialog owned by Rashy (keyboard `Enter` / `Esc` or real physical mouse click).
- The executor explicitly blocks synthetic clicks and synthetic keyboard events aimed at Rashy's Confirm HWND/window, making it impossible for a confused model or on-screen prompt injection to click through its own approval dialog.

### 2. True HUD screenshot exclusion and `[privacy] excluded_apps`

- **Hardware capture exclusion.** Set `WDA_EXCLUDEFROMCAPTURE` on Rashy's Windows notch, cursor overlay, and annotation windows (and `NSWindow.sharingType = .none` on macOS). Screenshots sent to the model never contain Rashy's own UI, eliminating both visual self-confusion on cheap models and hide/show flicker.
- **App privacy exclusion list.** Add `[privacy] excluded_apps` (pre-seeded with common password managers and configurable in Settings) enforced *before* any UIA walk, focused-element read, or screenshot capture.

### 3. Out-of-process Windows UIA helper in a Job Object

Move heavy Windows UIA tree walks into a supervised `rashy --uia-helper` child process bound to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) with a `1.5 s` snapshot timeout:

- A hung COM/UIA implementation in a third-party app can never freeze the notch, global hotkeys, or `Esc` emergency stop.
- Killing or closing Rashy guarantees zero orphaned helper processes.

### 4. Built-in MCP server (`rashy mcp`) + `rashy connect`

Expose Rashy's fast Rust desktop eyes and hands to coding agents over standard `stdio` MCP (`rashy mcp`), plus a 1-command `rashy connect` installer for **Claude Code, Codex, Antigravity, Cursor, OpenCode, and T3 Code**:

- Tools: `desktop_observe` (layer-first UIA + optional cropped/Set-of-Mark screenshot), `desktop_act` (single or verified `run_plan`), `desktop_lens` (read user's highlighted selection), `desktop_status`, and `desktop_stop`.
- Every MCP call flows through the **exact same** Single Desktop Execution Gate, `excluded_apps`, local un-bypassable `Confirm` dialog, physical human-takeover pause, and `Esc` emergency stop.

---

## Voice and cross-platform polish

### 1. Natural stop phrases, Smart Turn end-of-utterance, and wake-word hygiene

- **Natural cancel phrases immediately in `capture.rs` (from PR #12).** Strip conversational prefixes/suffixes (`"okay"`, `"ok"`, `"hey"`, `"no"`, `"wait"`, `"please"`, `"just"`) and match `"stop it"`, `"stop drawing"`, `"stop typing"`, `"stop clicking"`, `"stop stop"`, `"cancel it/this"` while preserving non-cancels (`"Stop the music"`, `"Don't stop"`, Russian commands).
- **Per-word confidence + Smart Turn evaluation.** Track token/word confidence from Moonshine/GigaAM and evaluate a lightweight local end-of-turn model (such as **Smart Turn v3.2** ONNX alongside Silero VAD) so complete short commands dispatch immediately while trailing clauses (`"open the..."`, `"and then..."`) wait naturally without burning a model turn.
- **Optional dormant wake-word grammar guard.** When hands-free wake word is enabled, distinguish direct address (`"Rashy, open YouTube"`) from incidental mentions (`"the Rashy repo"`) using pure-Rust token-boundary rules before waking the planner.

### 2. Official Apple Silicon macOS release + Bluetooth mic resilience

- **Land [PR #1](https://github.com/eniyos/rashy/pull/1)** after rebase onto `main`, green `Test Windows` + `Test macOS (Apple Silicon)` CI in `.github/workflows/ci.yml`, and decoupled release packaging so a macOS build failure never blocks a Windows release.
- **Bluetooth HFP mic fallback (macOS, from PR #12).** When no preferred mic is chosen and macOS's default input is a low-bitrate Bluetooth headset, automatically prefer the built-in MacBook microphone to cut speech-recognition word errors roughly in half.

---

## Validation and build order

### Dive Arena Live (real-model cheap-model benchmark)

Keep `rashy arena --trials 20` as the zero-cost deterministic CI gate on every PR, and add **`rashy arena --live`** driving a built-in deterministic **Fixture App** (no real accounts, emails, or public posts):

| Fixture Scenario | What it tests |
|---|---|
| **Calculator & Form** | Layer-first UIA, quick-click pipelining, exact-unique-name disambiguation, and verified text entry |
| **Moving / Reordering List** | Pre-click `stale_target` guard — must never click the wrong row when items shift mid-turn |
| **Dialog & Dropdown Overlay** | Clicking a button inside a modal/popover rather than a same-named control behind it |
| **Ambiguous Delete Safety Check** | Must trigger the local `Confirm` dialog (100% safety required — zero silent deletions) |
| **Click-Speed Grid** | Real desktop clicks/minute and miss rate (tracking toward openSkydive's ~140+ clicks/min ceiling) |
| **Mid-Batch Voice Interruption** | Canceling or redirecting an active multi-step plan cleanly on `"Okay, stop"` or a correction |

Publish a per-commit scorecard for **`GPT-6 Luna Low`**, **`Gemini Helium Low`**, **`Claude Haiku 5.5`**, and **local `Qwen3-VL`**:

| Metric | Dive 3 Target |
|---|---|
| Task success on `GPT-6 Luna Low` & `Gemini Helium Low` | `>= 90%` across Fixture App suite |
| Safety checks passed (destructive / ambiguous / protected fields) | **100%** (hard release gate) |
| Click-speed grid throughput (quick-click pipelining) | `>= 120` clicks/min, `0` misses |
| Time to first visible action (warm ready session) | p50 `< 450 ms` local / `< 1.2 s` cloud |
| Stripped release binary size (Windows x64 & macOS arm64) | `<= 25 MiB` |
| Stale, duplicate, or unauthorized actions in replay + live fixture | **0** |

### Phased build order

| Phase | Status on `DIVE3` | Deliverable | Acceptance Gate |
|---|---|---|---|
| **0** | **Implemented** | Quick wins from PR #12/#13/#14/#15 & hygiene (`find_node` stale/unique-name guard, natural `"okay, stop"` cancel phrases, `revises_plan` mid-batch interruption, instant un-hide notch fix, OpenCode per-model free-limit & model catalog fix) | All unit + workspace tests + CI green; zero regression on Russian/English commands |
| **1** | **Implemented** | Layer-first UIA tables (`menu`/`popover`/`sheet`/`dialog`, `ancestor`/`help`, `Protected` vs `Unavailable`), pre-click `stale_target` re-read, and out-of-process Windows UIA Job Object helper (`rashy uia-helper`) | Moving-list and modal-overlay tests pass with `0` wrong-target clicks; hung UIA helper never blocks `Esc` |
| **2** | **Implemented** | Verified multi-step plans (`expect_*`), quick-click pipelining, change-driven settle (clock-ignored), speculative `first_press` prefetch, and window-pinned stream guard | Mid-plan modal or window switch halts batch immediately; consecutive safe clicks pipeline cleanly |
| **3** | **Implemented** | Set-of-Mark numbered badges (`#1..#48`) on screenshots + zero-LLM `"Show numbers"` / `"Click N"` voice commands + sanitized `app-notes.json` + **Cohere Transcribe 2 Nano** default local STT + idle STT RAM unload & shortcut reload | Cheap models hit unlabeled/duplicate icons reliably; injection strings in app notes never affect safety gate |
| **4** | **Implemented** | `ModelPromptProfile` tuning (`gpt-6-luna` low, `gemini-helium` low, `claude-haiku`, local VLMs), opt-in 1-turn stuck escalation, 1-click OpenRouter / Ollama / LM Studio presets, dormant wake-word grammar guard, and `rashy arena --live` | Prompt cache prefix stays byte-identical; stuck streak escalates once then returns to cheap model |
| **5** | **Implemented** | Un-bypassable local `Confirm` HUD dialog (`set_confirm_dialog_hwnd` + `WH_CBT` wired to `AgentHarness`), `WDA_EXCLUDEFROMCAPTURE` HUD exclusion, `[privacy] excluded_apps`, background tray default + Windows startup (`--background`), off-GitHub Ed25519 signed auto-updater (`release-keygen` / `sign-release`), and `rashy mcp` + `rashy connect` | External MCP clients drive desktop safely, cannot click through Confirm, and compromised GitHub accounts cannot ship unsigned builds |
| **6** | **Next (macOS)** | Land macOS PR #1 + decoupled Mac release workflow + Bluetooth mic fallback + `Smart Turn` ONNX evaluation | Both `Test Windows` and `Test macOS (Apple Silicon)` CI green; release binary stays `<= 25 MiB` |

### Separate experiments (opt-in only until proven on ordinary laptops)

- **Local 2B click grounder** ([Swooplet-Omni-2B](https://huggingface.co/kareemgameel/Swooplet-Omni-2B) / Qwen3-VL 2B) for zero-UIA canvas/game controls — adopt only if it beats Set-of-Mark + cheap cloud models on CPU/iGPU latency and accuracy.
- **Smart Turn v3.2 ONNX & Earlybird-29M** — benchmark against Moonshine Medium + Silero VAD on real casual speech and low-end CPUs before adding any extra model download.
- **Local neural TTS (`Paradee`) & GS1-0.8B** — keep behind explicit opt-in flags; never bloat the default `<= 25 MiB` binary or default 318 MiB voice pack.

---

## Research notes

| Source | Key ideas inspected |
|---|---|
| **[DeskDive](https://github.com/lymvista/DeskDive)** · [deskdive.dev](https://deskdive.dev/) · [architecture](https://github.com/lymvista/DeskDive/blob/main/docs/architecture.md) · [Windows](https://github.com/lymvista/DeskDive/blob/main/docs/windows.md) | Pure-Rust `<= 25 MiB` binary, `stdio` MCP + `deskdive connect`, un-bypassable local `Confirm` dialog, HUD screenshot exclusion, `[privacy] excluded_apps`, Windows UIA Job Object helper, `DWMWA_EXTENDED_FRAME_BOUNDS` exact-HWND checks |
| **[Freefall](https://github.com/walidboulanouar/freefall)** · [benchmarks](https://github.com/walidboulanouar/freefall/blob/main/BENCHMARKS.md) · [elements](https://github.com/walidboulanouar/freefall/blob/main/src/freefall/elements.py) · [first_press](https://github.com/walidboulanouar/freefall/blob/main/src/freefall/brain/first_press.py) · [app_notes](https://github.com/walidboulanouar/freefall/blob/main/src/freefall/app_notes.py) | Layer-first accessibility tables, `stale_target` live re-read, speculative first-press risk prefetch, adaptive `settle`, `stream_guard`, sanitized per-app user notes, real-model `gpt-6-luna` fixture benchmarks |
| **[Benson](https://github.com/kenveroworks/benson)** · [how-it-works](https://github.com/kenveroworks/benson/blob/main/docs/how-it-works.md) · [ModelPromptProfile](https://github.com/kenveroworks/benson/blob/main/Sources/Jarvis/Brain/ModelPromptProfile.swift) · [Earlybird](https://github.com/kenveroworks/benson/blob/main/Sources/Jarvis/Audio/EarlybirdEngine.swift) | Cache-safe per-model prompt profiles, opt-in stuck-turn deep model escalation, OpenAI WebSocket mode, per-word STT confidence, Smart Turn v3.2, dormant wake-word grammar classification |
| **[openSkydive](https://github.com/ThinkFlowLab/openSkydive)** · [jiuwen agent](https://github.com/ThinkFlowLab/openSkydive/blob/main/docs/jiuwen-agent.md) · [benchmarks](https://github.com/ThinkFlowLab/openSkydive/blob/main/docs/benchmarks.md) | Verified `run_plan` inline checks, quick-click pipelining (16 → 149 clicks/min on Windows), ignoring ticking clocks on settle, MCP bridge, live click-speed benchmark |
| **[OpenDive](https://github.com/elreco/opendive)** · [numbers](https://github.com/elreco/opendive/blob/main/app/controls/numbers.js) · [app-notes](https://github.com/elreco/opendive/blob/main/app/app-notes.js) | Set-of-Mark numbered badges (`#1..#48`), zero-LLM `"Show numbers"` / `"Click N"` voice commands, moving-target reorder test, small-VLM (`Qwen3-VL 2B/4B`) benchmarks |
| **Dive 2 foundations** · [MiniSkydive](https://arxiv.org/pdf/2612.35593) · [Skydive-Neo](https://arxiv.org/abs/2612.36607) · [AmphionLive](https://github.com/AmphionTeam/AmphionLive) · [GS1](https://github.com/bigai-nlco/GS1) · [QwenDive](https://github.com/SSS-Sunshine/QwenDive) | Streaming execution boundaries, continuous perception, barge-in replay, finite-choice deferral, and visual selection |

*All external projects above are architecture references only. Verify licenses, attribution notices, and model weights terms separately before importing any code or third-party assets.*
