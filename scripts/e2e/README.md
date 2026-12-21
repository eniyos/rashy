# Headless voice-command E2E matrix (`scripts/e2e/`)

A repeatable, offline QA harness for Rashy's voice pipeline. It feeds realistic
spoken utterances through the real pieces of the pipeline without a live
microphone or a real app:

```
utterance (input.text.append, spoken=True, pointer)
  -> Hub / Session (rashy.server)        real wire over a loopback Unix socket
  -> instant parser (rashy.instant)      instant requests never build a planner
  -> Brain / planner loop (rashy.brain)  real prompt, gate, dispatch, done checks
  -> scripted or live planner            deterministic stub, or the user's custom endpoint
  -> HeadlessMac (headless_mac.py)       simulated Mac client; applies commands to modelled apps
  -> assertions (voice_cases.py)         expected final outcome + clear failure reason
```

## Files

- `headless_mac.py` — simulated Mac app client. Models the merged Background
  and Drive semantics of the Swift client: `open` resolves bundles the way
  `ApplicationNames`/`OpenTarget` do on this Mac (`Apple Music` and `Music`
  open Music.app; an installed app wins over a same-named folder, while
  `Music folder` and `~/Music` stay folders), opening a URL uses the detected
  platform default browser (Brave Browser on this Mac, Safari on a clean CI
  runner), Background `open` stays non-activating
  (`frontmost: "false"`) so the screen still shows the front app and keys go
  to the last opened app, coordinate pointer actions on a Background-opened
  hidden app refuse `background_app_hidden`, raw pointer input in Background
  refuses `background_pointer` (nothing posted), app-only system chords
  (Spotlight, screenshots, Dock, ...) are refused in Background with the
  Executor's error text, and screenshot chords save a screenshot in Drive. It
  reports the focused AX element through `ax_focus()` (like the Mac client's
  `client.state`) so the safety gate knows what spaced typing or Return lands
  on. It renders simple readable screens so a live planner can see them; a
  heartbeat (no change) sends the identical JPEG.
- `voice_cases.py` — the cases: utterance, starting screen/app context, mode,
  scripted planner turns (empty for instant requests), expected outcome text
  and a check returning `None` or a concrete failure reason. Background
  playback, pointer and screenshot cases assert the chosen product behaviour:
  non-activating `open`, honest `background_app_hidden` / `background_pointer`
  refusals with Drive guidance, planner-refused screenshot chords, and the
  false-done guard ending `unverified`/stopped (never a false `done`); their
  Drive-mode counterparts still assert success. Locked-screen cases
  (locked=True: no frames, client.state.frames_unavailable=screen_locked)
  assert both lanes name the lock screen instead of blaming Screen Recording,
  make no model call and send no command.
- `voice_matrix.py` — runner + CLI + live-probe + read-only system probe +
  installed-app `--self-test` wrapper. The simulated client sends
  `client.state` with `ax_focus`, `frontmost_bundle`, `after_cmd` and (for
  locked cases) `frames_unavailable` on its 0.5 s state cadence (matching the
  Mac client), so focused-field typing and Return can be verified without
  confirmations.
- `tests/e2e/test_voice_matrix.py` — pytest wrapper over the headless cases
  and the simulated client's open/refusal/AX-focus rules. All Wave-1 defects
  (V1–V7) are fixed, so there are no `xfail` entries; a documented real-world
  limitation would be the only reason to add one. Also checks
  required-utterance coverage, live-budget cap and determinism of an instant
  case.
- `latency_bench.py` — offline voice latency benchmark: builds the real first
  planner turn (prompt, context, JPEG frame, hints) and replays instant and
  scripted-plan cases through the real hub/session with deterministic
  simulated model streaming (`--ttft-ms` / `--stream-ms`), or probes the
  running brain's configured model once per case with `--live` (TTFT,
  headers, stream, token and line counts; key and base URL are never
  printed). `--json` / `--md` write the tables; `--live-models` lists the
  endpoint's model ids.

## Running

```sh
# headless deterministic matrix (offline; ~25 s)
.venv/bin/python scripts/e2e/voice_matrix.py

# Wave 2 / QA gate: non-zero exit on any case not meeting its expected outcome
.venv/bin/python scripts/e2e/voice_matrix.py --strict \
  --json .scratch/voice-matrix.json --md .scratch/voice-matrix.md

# one or more cases
.venv/bin/python scripts/e2e/voice_matrix.py --case open-youtube-play-tamil --case take-a-screenshot-background

# pytest wrapper (headless; known base defects xfail)
.venv/bin/python -m pytest -q -p no:cacheprovider tests/e2e

# bounded live planner probes (default <= 10 model calls total)
.venv/bin/python scripts/e2e/voice_matrix.py --suite live --live-budget 10

# read-only capability probe and installed-app self-test
.venv/bin/python scripts/e2e/voice_matrix.py --system-probe
.venv/bin/python scripts/e2e/voice_matrix.py --app-selftest /tmp/rashy-selftest
```

Each headless case runs with a temporary `data_dir` and an isolated acting
lock path, and non-loopback sockets/DNS are blocked (a blocked attempt fails
the case), so a run never touches `~/.rashy` data, the user's running brain,
or the network.

## Live probes

`--suite live` reads the installed app's `customEndpoint` from
`~/Library/Preferences/ai.rashy.app.plist` and its key from the environment,
the running app brain's process environment, or `~/.zshrc` — in memory only.
The key and base URL are never printed or written to JSON/Markdown; results
show only the model id, key source name and the installed app's mode
(`drive` at the time of writing). Calls are capped by `--live-budget`
(default 10) and each live case has a `max_turns` cap; a case stopped by its
turn cap is reported as `CAPPED`, not a product failure.

## Known harness limits (not product behaviour)

- No AX element tables are modelled for page content, so Background-mode
  coordinate clicks on the front app refuse with `background_pointer` (the
  real client can press an accessible control under the point when AX finds
  one). Focused search/address fields and text areas are reported through
  `ax_focus` with the client's 0.5 s state cadence and 1.2 s trust lag, which
  clears the safety gate's "the focused element is unknown" floor for spaced
  typing and Return in Drive runs. Real-app confirmation behaviour for steps
  outside the modelled fields may differ; only the explicit close (`cmd+w`)
  and send (`cmd+return`) confirmations are asserted.
- The simulated Mac's page layouts are simple approximations; coordinates in
  scripted plans come from the shared layout constants in `headless_mac.py`.
- The displayed dock labels were clipped at the frame edge in the first live
  probe run (fixed after; live results are qualitative evidence only).
- No real UI input is posted. See `system-probe.json` and the defects report
  for what the environment permits.
