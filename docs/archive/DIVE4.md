# Rashy 4 roadmap

**Start the first correct, reversible action while the user is still speaking.** Keep listening for changes, preserve completed work, and require fresh evidence for the result. Start with Windows and the existing speech engine and provider. Native Linux support and public OSWorld-50 benchmarking are tracked separately in [DIVE5.md](DIVE5.md).

## 1. Voice and desktop latency implementation plan

**Status** — Phases D4.0–D4.6 plus Dive 4.1 live-recording fixes are merged and shipping in **v4.0.0** (17/17 passing in `dive4_tests`, 80/80 warm fixture trials in `dive4_check`, 20/20 `arena`). [Verification protocol and commands](dive4-validation.md) · [Regression tests](../../crates/rashy-agent/src/dive4_tests.rs) · [Fixture runner](../../crates/rashy-agent/examples/dive4_fixture_bench.rs) · [Timing checker](../../crates/rashy-agent/examples/dive4_check.rs)

### What success looks like

For “open YouTube and show me the account list,” warm the session on filler, select the known tab once the destination is stable, and find the account button as the rest arrives. If “no, Studio” arrives, invalidate outstanding steps before any new input. Keep completed navigation as an observed fact. Never send a message or commit another consequential action from a partial.

For “scroll this list,” use the open panel. The first useful effect is a changed row in that panel. A moving cursor, a different feed behind the panel, a queued command or an optimistic response does not count.

Proposed release targets for controlled warm runs on the reference laptop, evaluated per scenario:

- The correct visible effect precedes the end of voiced audio in at least 19 of 20 long eligible commands. The recording's final transcript timestamp cannot establish this.
- For local tasks, p95 from usable intent to native dispatch ≤150 ms, from the spoken action cue to visible effect ≤1,000 ms, and from observed effect to verification ≤250 ms. No planner or remote image on these fixture paths.
- No stale, wrong-target, duplicate or unauthorized inputs. Stop acknowledgment p95 ≤50 ms, with zero subsequent inputs from the invalidated generation.
- For complex tasks on warm Helium Low, cut median time to the first correct effect by at least 30% against paired V3 runs with no loss of task success. Track p95 and end-to-end completion separately. Remote service time has no guaranteed ceiling.

### Evidence and diagnosis

Based on a private 7 min 51 s Windows replay, its engineering review, all 102 tool attempts, the speech event log and the recovered final trace. Source baseline `fca26c6`. The recording was silent at 5 fps. These observations locate problems, but cannot measure word-level latency or establish a network or account-tier cause. Do not commit the recording, real identities, URLs, transcripts or raw traces.

| Replay position | Observed behavior | Engineering consequence |
|---|---|---|
| 00:12 and 01:45 | A revised destination arrived 2.50 s and 3.58 s before a streamed switch still went to the obsolete tab. | Check intent freshness again at dispatch, even for an already parsed action. |
| 00:28 | Four profile requests. The correct URL attempt came 27.31 s after the first final transcript. The menu link was visible for roughly 20 s. | Refine the active request and resolve a unique link inside the menu locally. |
| 02:08 | A courtesy phrase paused drawing for 3.61 s. The first action followed the house request by 11.39 s. One 33-action batch then took 5.13 s. | Preserve valid batches, skip courtesy turns, and measure planning separately. |
| 02:53 | Two scrolls outside the channel list. Correct scroll after 40.23 s including corrections. | Bind the panel and check its visible rows. |
| 04:26 | The correct lifetime value appeared before the answer. Selection and two more screenshots contributed to a 28.02 s interaction. | Read the selected range and value together, then finish locally when unambiguous. |
| 05:44 | Reply opened, but the main editor received the text. Correct draft 44.87 s after the original request. No cleanup of the first draft was recorded. | Bind the editor by parent and identity before the first write. |
| 06:57 | Simple scrolls were called on partials. “More down” took 4.69 s to reach a 40 ms scroll. | Reuse the latest verified scroll target within the same view. |

**Why it feels like Rashy waits for silence.** There were 95 partial steer log entries and 45 final utterances. Five local scrolls reached a tool call before final transcript delivery. Partial speech can therefore get through. The pipeline loses time at several distinct boundaries.

1. [The Cohere window decoder](../../crates/rashy-voice/src/ffi.rs) needs 8,000 samples for its first window at 16 kHz. It re-decodes on roughly 420, 700 and 1,000 ms audio intervals as speech grows. Decoding itself takes time. [Capture](../../crates/rashy-voice/src/capture.rs) trims whitespace. [The steerer](../../crates/rashy-voice/src/steerer.rs) can hold back the last word and wait for three more complete words. A complete target can sit unpublished. Replacing a word without increasing the count can go unnoticed.
2. Equal final text can be suppressed. For changed text, `on_final` resets the counter before capture reads `revision() + 1`. A final event can therefore have revision 1 after several partials. The protocol needs an explicit end event independent of whether any text changed.
3. [Agenda routing](../../crates/rashy-agent/src/agenda.rs) excludes same-utterance finals from one revision check and defaults many follow-ups to an interruption. The [harness](../../crates/rashy-agent/src/harness.rs) may pause and later restore old work. Its direct path depends on previous action state and an available snapshot. Streamed execution currently accepts only launch, tab and app discovery tools. Most other plans wait for the response. The partial completion path can wait another 900 ms.
4. The app counted 125 provider attempts. Only 58 distinct response steps had timings, with a median of 4.126 s. Eight streamed events and three regular attempts lacked paired tool results. Two explicit waits totaled 1.70 s. Removing fixed waits alone cannot explain or solve the delays.

### Where screenshots cost time

Ten explicit screenshot tools reported 571 ms total, median 64 ms. One 53 ms capture preceded a 4.77 s response. That response includes work beyond image handling. The trace also contains an automatic visual review. The 48-tile local change detector, explicit screenshots, automatic frames and images actually delivered to a provider are different operations. The current image counter includes base64 lengths at selected call sites and misses some automatic frames.

Nine screenshot steps had a timed response on the very next step. Their response median was 4.136 s. The remaining 49 timed steps had a 4.091 s median. This unpaired comparison cannot isolate image overhead. Tasks differ, automatic frames can occur in either group and the trace omits some responses. The strongest opportunity is to eliminate an unnecessary **whole round trip** when a local check can answer the question.

The 27 timed UI Automation (UIA) snapshots had a 446 ms median. A blind full-tree refresh can cost more than a small capture. Click and scroll durations include observation, so adding these totals double-counts time. Optimize for the cheapest evidence that resolves the outstanding question. Measure both provider image cost and unnecessary extra turns using the [paired visual experiment](dive4-validation.md#visual-experiment).

### What to borrow from FlashCUA

[CMU's FlashCUA measurements](https://cmu-l3.github.io/blog/2026/flashcua/) describe a particular model and B300 serving stack. A compact click example is not a token budget for arbitrary commands. The client can overlap independent work and shorten some output, but cannot control the remote decoder or its KV cache.

| Technique | Decision and implementation boundary | Keep it only if |
|---|---|---|
| Elapsed time prompting | **First.** Attach `action_id`, `dt_ms` since native dispatch at observation time, target, expected change and pending/confirmed state to UIA diffs and images. Use the monotonic clock. | Delayed menus and toggles produce no extra input. |
| Streaming and overlap | **First.** Use completed validated JSON records with the existing parser. Overlap speech, eligible read-only preparation and target observation. Dispatch only independent, bound actions. | Earlier correct effects survive revision, malformed output and Stop tests. |
| Dirty-region screenshots | **Next.** Extend the tile count to a spatial mask. Intersect with the intended region and retain coordinate transforms. | Paired tests reduce transferred bytes and wall time without losing the target. |
| Compact action language | **Experiment.** Offer an opt-in provider capability for a restricted dialect such as `«click!e12>scroll!down,4»`. Parse quoted delimiters, escapes and limits, then lower into existing typed actions. Keep JSON as default. | Measured time to first validated action improves without more parse failures, wrong targets or retries. |
| Streaming text | **Last.** Start with an opt-in local scratch editor, complete Unicode text chunks and a verified, unchanged insertion range. Validate every chunk. No raw token writes to chats, forms with autosave, terminals, secrets or live search. | Focus changes, user edits, cancellation and partial tokens never redirect or duplicate text. |
| Visual history compaction | **Conditional.** Retain the latest useful frame and structured facts. Shrink older client-owned images or omit them from the next watermarked handoff. | Long sessions show measurable gains with no lost constraints. One recorded rollover reported zero stall. |

### Implementation sequence

Land each phase separately with its tests. D4.0 precedes measurement. D4.1 and D4.2 precede wider execution. D4.3 and D4.4 establish target safety before D4.5. D4.6 experiments can ship independently or be dropped.

#### D4.0 · Instrument the actual critical path

**Files** — [trace.rs](../../crates/rashy-core/src/trace.rs), [steer.rs](../../crates/rashy-core/src/steer.rs), capture, harness, [executor.rs](../../crates/rashy-agent/src/executor.rs), [sandbox.rs](../../crates/rashy-agent/src/sandbox.rs) and the Studio collector.

- Use a monotonic session clock and audio sample offsets. Correlate session, utterance, transcript revision, task, plan, action and target generation. Keep separate spans for each utterance and attempt, including attempts stopped before they returned. Preserve the earliest timestamp per span. Export additive versioned records and retain the old trace reader.
- Record audio cue, last voiced sample, decoder start/end, partial emitted, usable intent, final received, planner request, first token, first complete action, gate decision, native input, first matching effect and completion. Distinguish a cached readiness hit from cold readiness. Mark cancellation, timeout and unknown outcome explicitly.
- Move dispatch timing to just before the native operation. A ToolCall can precede target resolution. On the normal path a dispatch metric is currently assigned after execution. Do not infer effect time from return time. Keep all branches under one trace guard, including stream, error and interruption exits.
- Count image source, dimensions, encoded bytes, actual request bytes if available, image hash within the run, encode time, provider time to first token and time to first usable action. Track full and targeted UIA, local visual checks, queue depth, dropped audio and observation waits separately. Record no raw audio, text, screenshots or account names by default. Flush or mark incomplete on Stop.
- Add a controlled test adapter with a fixture-owned state observer. The existing pinned-window harness bypasses parts of the direct and streaming paths. Route test input through the same decision and gate logic, with a hard fixture-only sink. Never unpin the real desktop to pass a test.

**Exit** — Reconcile every input with one decision and one terminal state. Capture an instrumented V3 baseline with behavior flags off. The [timing checker](../../crates/rashy-agent/examples/dive4_check.rs) must reject missing effects and incomplete trial sets.

#### D4.1 · Publish an actionable prefix and invalidate obsolete plans

**Files** — [ffi.rs](../../crates/rashy-voice/src/ffi.rs), [capture.rs](../../crates/rashy-voice/src/capture.rs), [steerer.rs](../../crates/rashy-voice/src/steerer.rs), [steer.rs](../../crates/rashy-core/src/steer.rs), [agenda.rs](../../crates/rashy-agent/src/agenda.rs) and [gate.rs](../../crates/rashy-agent/src/gate.rs).

1. Keep the full latest hypothesis, the stable word prefix and a replaceable tail. Compare tokens before the stride check. A changed target, qualifier, negation or shortened hypothesis emits a revision immediately, including replacements of equal length. Preserve exact text for dictation. A three-word stride remains the normal planner update cadence. It is neither the earliest possible action nor permission to act three words at a time.
2. Release safe closed clauses early on an unambiguous boundary, or after agreement across successive hypotheses. Preserve decoder boundary information before trimming. A short, unambiguous scroll can use a local shortcut. For ambiguous names such as “X” or “YouTube” followed by a possible modifier, prepare candidates while waiting for a disambiguating boundary. No action on filler or a bare verb. Never infer consent from a partial.
3. Allocate the final revision before resetting the steerer. Send one end-of-utterance event even for identical text, with no new action. Keep transcript revision separate from an **intent generation** that changes only when existing work becomes invalid. Simple extensions retain valid work. Old, duplicated or out-of-order events cannot revive it.
4. Publish the latest generation before awaiting provider cancellation. Fence local, streamed and buffered actions just before native input and again after every blocking lookup. A queued stale action must fail even if a token and correction arrive together. Wake the executor on Stop or Hold. Cancel pending effects and release held inputs. If native input has already occurred, inspect the resulting state before handling the correction.
5. Profile decoder backlog before changing cadence. Test a shorter early window and cadence only if cue-to-partial dominates. Keep bounded queues, coalesce stale decode requests without losing PCM, and revert on CPU saturation, false starts, dropped samples or degraded names. Do not shorten VAD silence globally.

**Exit** — Both D4.1 tests pass. Add unchanged-final, shortened hypothesis, late provider token, target-changing suffix and out-of-order revision tests. A prefix that already ran must never repeat when a new plan is created for the tail.

#### D4.2 · Keep the active task intact

**Files** — agenda, harness, [controller.rs](../../crates/rashy-agent/src/controller.rs) and [task_record.rs](../../crates/rashy-agent/src/task_record.rs).

- Route new speech as an acknowledgment, extension, refinement, replacement, explicit detour, hold or stop. Ignore standalone thanks during a drawing without appending it to the goal. Preserve it in “draft a reply saying thank you”. Repeating “my profile” reuses the open menu and unresolved action. Repeating “scroll down” after a completed scroll requests another scroll.
- Keep a per-task record of committed actions and remaining clauses. Scope deduplication to intent, target and occurrence, since a fresh plan number alone cannot suppress a replayed prefix. Replan only the changed tail. Allow one planner call in flight per task, coalesce compatible revisions and avoid restarting it for punctuation or filler. Obsolete work loses dispatch rights immediately.
- Save paused work only for explicit detours. A different site, tab, document, recipient or editor invalidates inherited edit permissions even if the browser window handle is unchanged. Require explicit resumption and a fresh binding for old edits. Never restore a delete instruction just because an unrelated navigation completed.
- Replace the fixed partial-completion wait with a pending state woken by new text, final, cancel or a bounded lost-stream timeout. Mark a lost stream as incomplete. Do not repeatedly call the planner to ask whether speech is over.

**Exit** — The D4.2 acknowledgment test passes. Four profile requests while the link is pending cause one navigation. Two completed scroll commands cause two effects. Update old nested-interruption fixtures to request explicit detours and retain discard, quota and Stop coverage.

#### D4.3 · Resolve the target locally before asking for a plan

**Files** — [local.rs](../../crates/rashy-agent/src/local.rs), controller, executor, [plan_guard.rs](../../crates/rashy-agent/src/plan_guard.rs), task record and UIA engine.

- Re-evaluate a new eligible clause on every steer, even after an earlier action produced a result. Support contextual “more down” only for a recently verified scroll in the same document and panel. Keep the reference until a panel closes, the target changes or the reference expires. Treat uncertain variants as ambiguous outside that context.
- Track the control that opened a panel, newly appeared row bounds, owning document, focus, role and generation. Prefer the active popup and its scrollable ancestor. Exclude pre-existing navigation columns. A unique, enabled, safe menu link may be invoked directly. For a missing popup, refresh the local subtree once or request a bounded crop near the opener. Never substitute the page center when “this list” is unresolved.
- Verify a scroll using the panel's visible row identities, offset or local movement. Ignore unrelated video and feed changes. If unchanged, distinguish a confirmed boundary from a miss. Allow at most one evidence-backed retarget on a reversible action. Refresh geometry after navigation, resizing and DPI changes.
- For reply drafts, locate the intended parent comment and the newly attached editor. Bring it into view and confirm the parent, mention, focus and previous value before typing. Verify the resulting text there. On an explicit correction restore the prior value only if the original binding and exact Rashy-written value still match. Preserve user edits and report any unverified leftover draft.

**Exit** — The D4.3 mirrored popup test and both-editor fixtures pass. No stale coordinates or wrong-parent writes. Never submit an unsent draft. Preserve provider readiness, cancellation, privacy and consequential-action checks on every local shortcut.

#### D4.4 · Verify the requested effect without holding up the next independent step

**Files** — harness, executor, [settle.rs](../../crates/rashy-agent/src/settle.rs), [verify.rs](../../crates/rashy-agent/src/verify.rs), [cv_watch.rs](../../crates/rashy-cursor/src/cv_watch.rs) and [prompt.rs](../../crates/rashy-agent/src/prompt.rs).

- Attach an expected effect and necessary evidence to each action before dispatch. Examples include a new document identity, a checked toggle, changed panel rows, the correct draft text or a selected date range and matching metric. Separate dispatched, pending, confirmed, blocked and unknown. Remove automatic promotion of executed actions to verified on a successful model summary.
- Subscribe before dispatch. Race cached state plus targeted UIA events against a small local visual check, cancel losing work and reject observations from an older generation. Start with a 120 ms targeted lookup budget, then inspect the relevant region once. A 90 ms unchanged frame means pending. Bound waits by action type and measured UI behavior. Never re-click a toggle or resubmit an uncertain action automatically.
- Keep one observation job per target. Reuse it for the next dependent step. Permit unrelated read-only preparation, independent bounded drawing segments and safe parsing while waiting. Revalidate all dependencies at barriers such as a new document, popup, changed focus or navigation. Stop and corrections always preempt the queue.
- The evidence order is local state, targeted subtree, local target-region comparison, one provider crop, then full scene only on unresolved ambiguity or changed context. If the best evidence is already present, answer directly. A verified analytics value should not require a second screenshot or a separate confirmation turn. For visual creation retain a final composition check and allow a new image after a real repair.
- Extend the existing 8×6 tile delta with a 48-bit mask. Clip and merge changed tiles around the intended target, pad for context, and record desktop origin, scale, timestamp and frame ID. Transform image coordinates back through that frame only. Use a full scene on widespread change, missing anchors or a new document. Avoid sending the same image twice in one unchanged context. Never reuse a crop across accounts.

**Exit** — The [visual experiment](dive4-validation.md#visual-experiment) passes. A delayed heart change yields one click. A moving video behind a static popup cannot confirm a scroll. A completed action without evidence remains unverified.

#### D4.5 · Reduce planner turns and stream verified actions

**Files** — harness, prompt, [stream_parser.rs](../../crates/rashy-providers/src/stream_parser.rs), [types.rs](../../crates/rashy-providers/src/types.rs), plan guard and gate.

- Ask for the first actionable JSON record before commentary on supported providers. Prefer a short list of stable element candidates, constraints, pending effects, target-specific changes and elapsed time. Do not ask a model to narrate or confirm a deterministic success. Preserve the configured model and effort.
- Extend early execution from the current launch/discovery list to well-bound reversible navigation and scroll. Classify actual target semantics, not just tool names. Hold unknown clicks, toggles, typing, account changes and external commitments until their safety requirements are met. Preserve the hard gate on send, post, purchase and delete.
- Parse complete records while later output arrives. Allow a bounded chain until the next dependency. Check generation, readiness, identity, scope, authorization and idempotence at the sink for each record. Deduplicate streamed actions when the full envelope arrives. On parse failure discard only unexecuted steps and recover from fresh state. For buffered providers, retain the local path and validated batches.
- Keep independent work overlapped, never concurrent desktop writers. Example: open the tab, prepare the candidate list as it renders, resolve the menu, then use new rows to select a target. A model need not spend separate turns requesting screenshots, waiting, clicking and reporting each transition.

**Exit** — The delayed-stream loopback suite dispatches the approved first record before end of response, never replays it and rejects queued stale work. Paired Helium runs meet the correctness and timing criteria.

#### D4.6 · Run optional optimizations one at a time

Add per-provider flags for compact syntax, editable draft streaming and downscaled handoffs. Default each off. Compare against D4.5 on identical tasks. Track first-token latency separately from first-action decode. An encoding win cannot eliminate queue time. A client cannot retroactively resize images held by a subscription CLI. Preserve only current goals, constraints, effect receipts and required visual references when building a replacement session. Reject any background handoff whose watermark predates a correction.

**Rollout** — Ship instrumentation first. Run new routing in shadow mode with no duplicate provider calls or inputs. Enable local navigation, panel targeting, adaptive verification and then wider streaming separately. Keep the new freshness and safety guards mandatory. If a stage regresses, disable that optimization, cancel pending work, refresh the current target and fall back to guarded JSON with the minimum evidence needed. Never replay an uncertain mutation.
