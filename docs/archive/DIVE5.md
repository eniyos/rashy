# Rashy 5 roadmap

Native Linux desktop support and public OSWorld-50 (`cua-speedrun`) benchmarking, separated from the Windows/macOS Dive 4 latency & harness workstream ([DIVE4.md](DIVE4.md)).

## 1. Native Linux Support (`crates/*`)

Extend the single shared Rust workspace (`windows.rs` + `macos.rs` → `+ linux.rs`) to Linux desktops (Ubuntu / X11 & Wayland):

- **`rashy-uia/src/engine/linux.rs`**: Native AT-SPI2 accessibility tree extraction, live control verification (`verify_target`), browser tab discovery, and focus/window event watching (`watcher/linux.rs`).
- **`rashy-cursor/src/{input,screenshot,clipboard,apps,panel}/linux.rs`**: Low-latency X11/Wayland pointer/keyboard injection, PipeWire/XShm fast scaled BGRA capture, clipboard support, and optional click-through overlay.
- **`rashy-app`**: Headless CLI + MCP server (`rashy mcp`, `rashy run`, `rashy uia-dump`) first, followed by desktop notch & tray integration.

## 2. Public OSWorld-50 (`cua-speedrun`) Benchmarking

With native Linux AT-SPI2 + X11 support in the shared Rust workspace, Rashy can run directly inside standardized [cua-speedrun](https://cuaspeedrun.com/) **OSWorld-50** Ubuntu containers:

- Implement a lightweight `cua-speedrun` agent adapter invoking `rashy` (off-the-clock CLI/session warmup in `init.py`, strictly on-the-clock wall-time measurement per task).
- Evaluate our Pareto leaders from [MODELS.md](../../MODELS.md) (`opencode/deepseek-v4.1-flash-free`, `gpt-6.1-terra low`, `gpt-6-luna low`, `gemini-helium low`) and publish reproducible OSWorld-50 accuracy + median/mean wall-clock results alongside WindowsAgentArena benchmarks.
