# Rashy Model Guide

Rashy works with your existing AI subscriptions (**OpenCode, ChatGPT / Codex, Antigravity, Claude Code, Cursor, Grok, Kiro, Pi**) or direct API keys (**OpenAI, Anthropic, Gemini**). Because Rashy keeps provider CLIs warm in the background, real-world responsiveness is governed by **warm turn latency** rather than first-launch startup time.

---

## Warm vs. Cold Benchmark Shootout (v3.0.0)

Measured on Windows 11 using the exact same 4-control UI Automation planning prompt (`type_text` → `Submit Query` → `toggle Enable Turbo` → `Increment Counter` → `done`, all at **`low`** reasoning effort).

- **Warm Turn (0 ms CLI startup)**: Pure model TTFT + JSON plan decode on an already-warm provider session — this is what you feel during normal desktop use once Rashy is open.
- **Cold End-to-End (CLI boot + execution)**: Full `rashy test-suite --mode sandbox` run including cold CLI process startup, UIA discovery, planning, and live Win32 execution.

| Rank | Provider | Model (`low` effort) | Warm Turn (0 ms cold start) | Cold End-to-End (incl. CLI boot) | Valid 5-Step Batch | Best For |
|---:|---|---|---:|---:|:---:|---|
| **1** | **OpenCode** | `opencode/deepseek-v4.1-flash-free` | **2,108 ms** | **6,516 ms** | 100% (5/5) | **Fastest overall & completely free** |
| **2** | **Codex** | `gpt-6.1-terra` | **2,475 ms** | **7,293 ms** | 100% (5/5) | **Fastest paid daily driver** |
| **3** | **Codex** | `gpt-6-luna` | **3,063 ms** | **8,206 ms** | 100% (5/5) | **Best lightweight Codex quota saver** |
| **4** | **Antigravity** | `gemini-helium` | **3,469 ms** | **9,099 ms** | 100% (5/5) | **Fast Antigravity default** |
| **5** | **Codex** | `gpt-6.2-sol` | **3,650 ms** | **7,858 ms** | 100% (5/5) | **Strict rule follower (balanced)** |
| **6** | **Codex** | `gpt-6.3-astra` | **3,930 ms** | **7,337 ms** | 100% (5/5) | **Complex multi-step & tricky UIs** |
| **7** | **Antigravity** | `gemini-4-neon` | **4,451 ms** | **8,359 ms** | 100% (5/5) | **Strong visual & creative tasks (Antigravity)** |

---

## Quick Recommendations

- **Best Free Setup**: **OpenCode → `opencode/deepseek-v4.1-flash-free` (`Low`)** — fastest warm turn in our shootout (**2.11 s**) at $0 cost.
- **Fastest Paid Daily Driver**: **Codex → `gpt-6.1-terra` (`Low`)** — **2.48 s** warm turns with crisp 1-shot accuracy across browsers, forms, and desktop apps.
- **Best Low-Quota Subscription Default**: **Codex → `gpt-6-luna` (`Low`)** or **Antigravity → `gemini-helium` (`Low`)** — Rashy's prompt, compact UIA tree, and guardrails are tuned specifically so cheap low-effort models stay accurate.
- **Hard Visual / Multi-Step Tasks**: Step up to **`gpt-6.3-astra` (`Low`/`Medium`)**, **`gemini-4-neon` (`Low`/`Medium`)**, or **`claude-sonnet-5-6` (`Low`)** — or keep a fast daily driver selected and let Rashy's automatic **stuck-turn escalation** temporarily escalate only when a turn repeats without progress.

### Reasoning Effort Tips

- Use **`Low`** for almost all desktop control (clicking, browsing, forms, scrolling, downloads, messaging). Higher effort adds seconds of thinking with little benefit on UI actions.
- Reserve **`Medium`** for complex multi-app workflows, spreadsheets, or tricky 3D/canvas layouts.

### Reproduce on Your Machine

```powershell
# Pure warm turn latency across all 7 models (0 ms cold start)
cargo test -p rashy-providers --test latency warm_model_shootout -- --ignored --nocapture

# End-to-end Win32 sandbox verification for any specific provider & model
.\target\release\rashy.exe test-suite --mode sandbox --provider codex --model gpt-6.1-terra --effort low
```
