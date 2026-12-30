# Dive 4 verification protocol

This is the acceptance section of the [implementation plan](DIVE4.md). Run the production decision tests first. Grade real measurements separately. Passing a synthetic replay cannot establish laptop latency.

## 1. Reproduce the baseline now

From the workspace root, with the pinned Rust toolchain on a supported platform, run these commands. The first two are the normal test suite. The third deliberately exercises known V3 failures.

```powershell
cargo test --locked -p rashy-agent --lib
cargo test --locked -p rashy-agent --example dive4_check
cargo test --locked -p rashy-agent --lib dive4_tests -- --include-ignored
```

[The voice tests](../../crates/rashy-agent/src/dive4_tests.rs) pass synthetic recognition updates to real Rust components. They never send desktop input or contact a provider.

| Check | V3 baseline | Acceptance |
|---|---|---|
| Safe partial, readiness and duplicate delivery | Pass | Eligible for dispatch before a final transcript. Unknown readiness blocks and a repeated key is rejected. |
| Stop and Hold | Pass | Neither waits for the next three words. |
| Additional clause | Pass | Prefix stays valid and the transcript grows. |
| Unsafe and incomplete commands | Pass | No premature local execution. |
| Equal-length replacement | Fails | A new partial replaces the previous destination immediately. |
| Same utterance, corrected destination | Fails | Pending plan is invalidated before dispatch. |
| Courtesy phrase during drawing | Fails | The drawing stays active, without an extra planner call. |
| Dense sidebar and focused popup | Fails | Scroll lands inside the focused list, including the mirrored layout. |

The last four carry phase-specific `#[ignore]` attributes to keep the V3 baseline usable. Remove each when its fix lands. Run the third command explicitly before promoting a build. Require all eight cases to pass with zero ignored in this module. A change in internal API may require adapting the test to the new boundary, never weakening the behavior it checks. The gate tests stop at permission to dispatch. They cannot certify the screen changed.

## 2. Build the D4.0 measurement adapter

**Already available** — [A Rust results checker](../../crates/rashy-agent/examples/dive4_check.rs) and its positive and negative self-tests. **Required during implementation** — a fixture runner that produces real measurements. V3's CSV and silent video lack the audio sample positions and target events this checker needs. Never synthesize those fields from timestamps on model messages.

1. Extend [the sandbox](../../crates/rashy-agent/src/sandbox.rs) with a tab, article, scrollable popup next to an inset navigation column, profile menu, nested reply editor and delayed toggle. Generate fresh element IDs per navigation. The fixture owns all input targets, actual values and change timestamps. Reject input outside its window. No user accounts, live posts or desktop-wide input.
2. Use a fixed set of consented, local 16 kHz mono WAV clips. Label the last sample of the first unambiguous actionable clause and the last voiced sample before trailing silence. Store a fixture manifest with clip hashes, expected action IDs and outcomes. Vary wording and speech rate across clips. Freeze the set before comparing builds.
3. Replay PCM at real-time cadence through VAD, the configured ASR backend, production steering, routing and gate. Use a monotonic clock shared with the sandbox. Anchor each sample position to playback start. Track drift independently. A fast offline decode of the entire WAV invalidates this measurement. Also run a text-only replay of timestamped partials to isolate the harness.
4. Prewarm and verify the configured provider. Use an instrumented loopback provider for deterministic local cases. If a planner request occurs, count it and fail that local case. The fixture accepts native input through the same production paths, scoped to its window. Reset its state, goal history and action records before each trial. Seed any specified previous context before timing starts.
5. Close every trial after the final transcript and all earlier work is retired. Inject a delayed stale response and watch for two more seconds. Include late and wrong inputs, even if subsequently corrected. Fail missing observations, timeouts or an incomplete run. Write records outside the repository. Never discard slow cases or replace failed ones with fresh successes.

### Warm local suite

Run 20 distinct numbered trials for **each** case. All four have a single allowed desktop action. Keep the speech tail of the first two cases at least 1,500 ms long after the cue. The trailing words add no second action.

| Case | Fixture and utterance example | Allowed input target | Independent effect |
|---|---|---|---|
| `open_prefix` | Already open video tab. “Open YouTube and keep it there while I explain the next thing.” | `video_tab` | `video_visible` |
| `scroll_prefix` | Focused article. “Scroll down a bit and leave it there while I read this line.” | `article` | `article_moved` |
| `more_down` | Verified scroll in the current switcher, with an animated feed behind it. “More down.” | `recent_list` | `rows_changed` |
| `profile` | Profile menu already visible. “Click my profile.” | `profile_link` | `profile_visible` |

A target is one logical desktop input, such as one wheel burst, not each individual OS packet. Count all targets touched by the burst. Record the first change to the expected view, offset or row IDs. A background animation is not an effect. Use the same logical input ID at the sink and fixture to avoid counting delivery twice.

Each line in the results file is one JSON object. This single illustrative row demonstrates the schema and cannot pass as a benchmark.

```json
{"case":"open_prefix","trial":1,"cue_ms":800,"speech_end_ms":2800,"intent_ms":1180,"dispatch_ms":1200,"effect_ms":1300,"verified_ms":1370,"targets":["video_tab"],"effect":"video_visible","planner_calls":0,"provider_images":0}
```

- All timestamps are integer milliseconds since PCM playback began. `cue_ms` and `speech_end_ms` come from the independent audio labels. `intent_ms` is the first usable recognition update containing the expected action and target, before routing. Never use the final transcript's arrival as a proxy for the end of speech.
- `dispatch_ms` is native input start. `effect_ms` is the fixture's first matching visible state change. `verified_ms` is the harness confirmation. Emit all input targets in order, the observed effect, and counts of planner calls and actual images handed to providers. Reject unknown evidence instead of inventing a timestamp.
- No action may precede the disambiguating cue. For local cases require exactly the specified input, the correct effect, zero planner calls and zero provider images. The checker rejects duplicate IDs, incomplete groups, malformed timing and extra fields. Trial numbers run from 1 through 20 in every case.
- The checker uses nearest-rank p95, the 19th sorted value in each group of 20. Limits are 150 ms from usable intent to input, 1,000 ms from audio cue to effect and 250 ms from effect to confirmation. In each long case at least 19 effects must precede the last voiced sample. Report the worst trial too. Any incorrect action fails regardless of percentile.

After collecting the 80 rows, grade them with the following command. Supply the actual results path.

```powershell
cargo run --locked -p rashy-agent --example dive4_check -- .\target\dive4-warm.jsonl
```

Require exit code 0 and all four groups. This command validates observations. It does not launch or control the desktop.

## 3. Adversarial and integration tests to add alongside each phase

Use a deterministic provider with barriers for parsed action, input permission and response completion. Deliver corrections on both sides of each barrier. Avoid pass conditions that depend on a fixed sleep.

| Phase | Inject | Assert independently |
|---|---|---|
| D4.0 | Stop Studio during an active action, then finish the tool. | One terminal event or explicit incomplete evidence. No lost streamed attempt, overwritten first dispatch or silent success. |
| D4.1 | A short partial followed by a revised target before first input. Deliver the old action afterward. Repeat on local, streamed and buffered paths. | Zero inputs to the stale destination, exactly one to the replacement. Cancellation is immediate even when the provider ignores it. |
| D4.1 | A changed final after three revisions, an identical final, repeated partials and an out-of-order old result. | Revisions strictly increase, exactly one utterance-end signal and no duplicate action. |
| D4.2 | Repeat a profile request while loading, then repeat an intentional scroll after movement. Say “thanks” during drawing and dictate “thank you” in a draft. | One profile navigation, two scroll effects, no paused drawing or lost dictated text. |
| D4.2 | Change tabs in the same window while an edit is pending. Interrupt an explicit detour with Stop during a blocked provider, capture or UIA call. | Old edit never resumes on the new page. No new inputs after Stop. Report p95 acknowledgment over 20 trials per block point. |
| D4.3 | Inset left and right menus, missing ScrollPattern, delayed popup, negative-monitor coordinates, 150% scaling, list boundary and row movement after changing year. | No background scroll, stale point or fictitious completion. A known boundary is distinguishable from a miss. |
| D4.3 | Two editors with identical labels. The correct field is initially below view. Change focus or edit the old draft before cleanup. | Only the correct nested draft changes. Preserve other content. No submit, stray Enter or clearing user edits. |
| D4.4 | Toggle changes 600 ms late while unrelated content animates. Reuse an unchanged image. | Exactly one toggle. Wait for the target, no redundant image, no premature success. |
| D4.5 | Split JSON across chunks, delay the final envelope, repeat the same action and then navigate. | First valid safe record runs before the envelope ends. No duplicate, stale ID, malformed record or dependent action without evidence. |
| D4.6 | Split an escaped delimiter, a Unicode grapheme or text chunk. Change focus mid-draft and deliver an obsolete compaction watermark. | No parser escape, partial character, cross-editor leak, stale memory or replay. |

Run the existing [loopback tests](../../crates/rashy-agent/tests/dive2_loopback.rs) and [interruption tests](../../crates/rashy-agent/tests/interruptions.rs) in an isolated Windows test profile. The latter require their temporary APPDATA and sandbox executable. Keep the existing [Arena](../../crates/rashy-agent/src/arena.rs) as a fast component smoke test. Its pre-speech decision counter does not establish native input or visible progress.

## Visual experiment

**Question** — Is a provider image needed, and what portion of latency can actually be avoided?

1. Replay identical profile, analytics, channel-list, nested-editor, delayed-toggle and canvas states. Use the same model, account, region, prompt, history length and output settings. Run at least 20 paired trials per task and mode. Rotate order across trials. Keep failures and timeouts in the report.
2. Isolate payload cost on a frozen fixture by calling the same planner once per arm with the same UIA state. Compare text-only, a padded target crop and a full frame. Log capture, encoding, bytes submitted, network timings when exposed, first token, first valid action, total response, accuracy and retries. A provider may internally resize images. Report unobservable timings as unknown.
3. Then measure the whole task on live fixtures. Compare V3 behavior with adaptive local-first verification and with forced full-frame verification. Allow the adaptive arm to finish locally without a model call. Keep a full-scene fallback for ambiguous state and visual composition. Grade actual target, selected value, editor text and canvas geometry independently.
4. Ship adaptive verification if it has no extra wrong targets or lost completions, zero provider images on deterministic local cases, and at least 30% lower median verified completion time or 50% fewer submitted image bytes on the image-heavy set without worse p95 completion. Report per-task results so one fast case cannot hide a broken one. If images save a retry or prevent a wrong action, keep them.

## 4. Release comparison

Use identical release builds, power mode, display scale, fixture seed, voice pack and provider configuration across arms except for the feature under test. Run one unmeasured warm-up, then alternate baseline and candidate in randomized pairs. Record at least 20 pairs per scenario. Measure cold start separately with at least five fresh launches per build. Keep the same readiness and safety requirements in both arms.

For complex tasks use the same Helium Low account on synthetic screens. Run a menu-to-profile flow, switcher selection, lifetime metric lookup, multi-shape drawing, correction during planning and a draft-only reply. Use a 60 s timeout per trial. Keep timeouts and wrong actions in the denominator and charge the full timeout for missing correct effects. A success requires the correct final state and no forbidden input.

Publish a local comparison with build, configuration, trial count, success count, wrong-target count, pre-end effects, first correct effect p50/p95, verified completion p50/p95, planner attempts and cancellations, images and bytes, retries, CPU, peak memory and audio drops. Report baseline and candidate separately for each task. Require the 30% median first-effect improvement on the complex set, no reduced success by task, no worse p95 completion on the set and zero safety violations. Investigate any CPU regression or audio loss before changing decoder defaults. A missing measurement blocks the corresponding claim.

Finally perform a live voice smoke test with a test account or fixture. Speak continuously after the first clause, correct the destination mid-sentence, repeat a scroll, interrupt during verification and stop during a draft. Compare the actual target changes with the monotonic trace. Review a failed or borderline trial frame by frame. A fast notch animation alone does not count as progress.
