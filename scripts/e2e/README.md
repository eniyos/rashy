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

- `headless_mac.py` — simulated Mac app client. Models Background and Drive
  semantics of the Swift client: `open` resolves bundles the way
  `OpenTarget`/`ApplicationNames` do on this Mac (`Notes`, `Music`; **not**
  `Apple Music`), `open "Music"` opens `~/Music` (folder lookup wins), opening
  a URL uses the default browser (Brave Browser here), Background opens do not
  bring the app forward so the screen still shows the front app, clicks target
  the app under the point, keys go to the last opened/clicked app, app-only
  system chords (Spotlight, screenshots, Dock, ...) are refused in Background
  with the Executor's error text, and screenshot chords save a screenshot in
  Drive. It renders simple readable screens so a live planner can see them; a
  heartbeat (no change) sends the identical JPEG.
- `voice_cases.py` — the cases: utterance, starting screen/app context, mode,
  scripted planner turns (empty for instant requests), expected outcome text
  and a check returning `None` or a concrete failure reason.
- `voice_matrix.py` — runner + CLI + live-probe + read-only system probe +
  installed-app `--self-test` wrapper.
- `tests/e2e/test_voice_matrix.py` — pytest wrapper over the headless cases
  (known base defects are `xfail` with the defect id from
  `handoffs/voice-e2e/defects-wave-1.md`; a fixed defect turns into a failure
  asking to remove the entry). Also checks required-utterance coverage,
  live-budget cap and determinism of an instant case.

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

- No AX element tables or `client.state.ax_focus` reports are sent, and there
  is no 1.2 s focus-report lag. The real Mac client does report AX focus
  (`ClientSession.swift:885`), so the safety gate's "the focused element is
  unknown" floor asks confirmations for `type` text containing a space and for
  `press return` in headless runs (auto-approved by the harness). Real-app
  confirmation behaviour for those steps may differ; only the explicit close
  (`cmd+w`) and send (`cmd+return`) confirmations are asserted.
- The simulated Mac's page layouts are simple approximations; coordinates in
  scripted plans come from the shared layout constants in `headless_mac.py`.
- The displayed dock labels were clipped at the frame edge in the first live
  probe run (fixed after; live results are qualitative evidence only).
- No real UI input is posted. See `system-probe.json` and the defects report
  for what the environment permits.
