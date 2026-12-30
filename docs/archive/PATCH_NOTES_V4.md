## Dive 4 Voice Steering & Intent Safety

- **Instant mid-sentence target revisions & generation fencing**: Equal-length destination edits (such as `"Go to X..."` → `"Go to Excalidraw"`) emit revisions immediately and fence local, streamed, and buffered actions with a monotonic `intent_generation` before native input so stale destinations never fire.
- **Explicit utterance-end signaling & clean split-clause merging**: Final transcripts always allocate a monotonic revision and emit `UtteranceEnd`, waking pending states immediately without duplicate dispatches or fixed sleeps. Split voice fragments (e.g. `"Draw me a..."` followed by `"Two-story house"`) merge cleanly instead of reviving stale paused tasks.
- **Provisional ambiguous partials & task safety**: Potentially ambiguous partials wait for a clarifying qualifier or utterance end before acting locally, standalone courtesy phrases (`"Thank you"`) no longer pause active work, and destructive goals never auto-resume across unrelated tabs or pages.

## Reliable Scrolling, Verification & Visual Efficiency

- **Panel-bound scrolling across every execution path**: Scroll targeting prefers focused popups over permanent navigation rails, targets scrollable margins around dense charts, verifies real panel row movement across local, streamed, and planned calls, performs a single evidence-backed retarget on a miss, and handles local repeated scrolls (`"More down"`) immediately.
- **Honest verification & faster canvas execution**: Separated `Executed` from `Verified` states, added cancellable delayed-toggle settlement with multi-token UIA state parsing (preventing double-click re-toggles), bound nested reply editors by parent identity before typing, and removed redundant inter-stroke pauses on static canvases.
- **Dirty-region crops, image deduplication & deeper observability**: Wired 48-tile dirty-region screenshot crops with a persistent delivered `ViewBaseline`, prevented duplicate unchanged screenshots from being re-sent to providers, added elapsed-time `[OBS ...]` tags, expanded safe streamed action chains, and shipped end-to-end `AttemptSpan` / `ImageTelemetry` / paired streamed result logging plus the 80-trial Dive 4 fixture checker (`dive4_fixture_bench`, `dive4_check`).
- **Opt-in D4.6 experiments**: Added provider-level flags (`compact_ril_dialect`, `streaming_draft_text`, `visual_history_compaction`, `shadow_routing_mode`), all defaulted off for controlled comparison.

## macOS, Multilingual Voice & App Controls

- **macOS echo cancellation**: Added CoreAudio voice-processing input (`QuietMic`) on macOS so Rashy's spoken responses do not re-trigger the microphone, with automatic recovery on output-device changes.
- **macOS Answers on screen**: Streamed answers appear directly in a compact on-screen panel on macOS, configurable via **Settings → Controls → Answers on screen**.
- **Arabic & Indonesian support + Qwen3-ASR 0.6B**: Added native Arabic and Indonesian voice commands, stop phrases, and confirmation answers, optional **Qwen3-ASR 0.6B** local speech model support, and direct voice/tool control of Rashy itself (`stop listening`, `hide/show the notch`, `open Rashy`, and the `app_control` tool).

## Provider & Reliability Fixes

- **OpenCode session reuse**: Fixed OpenCode creating a new session on every command — cached readiness now preserves the active session, standby pre-warm waits until the rollover window using the exact turn prompt, and CLI fallback persists `--session <sessionID>` across turns.
- **Streaming BYOK idle timeouts**: Switched OpenAI, Anthropic, and Gemini streaming clients from whole-response timeouts to connect + per-chunk idle timeouts so long thinking turns do not time out mid-stream.
- **Focus & documentation polish**: Rejected transient browser helper windows during focus resolution and updated `README.md` provider setup instructions.
