# Clean reinstall and live end-to-end check on macOS

Everything below runs on macOS (Apple silicon) only.

## Rebuild, check, clean reinstall, launch

```sh
scripts/reinstall_macos.sh
```

One command:

1. builds `dist/Rashy.dmg` from the current `HEAD` with `scripts/build_dmg.sh`;
2. runs `scripts/check_dmg.sh` on the DMG (mounts read-only, checks signature,
   license files, bundled brain manifest version/commit, no build paths, then
   runs `Rashy --self-test` with a clean `PATH` and throwaway `HOME`);
3. stops Rashy and its bundled brain if they are running;
4. removes only Rashy's own installed app, preferences, logs and state:
   `/Applications/Rashy.app`,
   `~/Library/Preferences/ai.rashy.app*.plist`,
   `~/Library/Preferences/rashy.tests.*.plist`,
   `~/Library/Application Support/Rashy` (keeps `signing-keychain.pass` when
   present), `~/Library/Logs/Rashy`, and `~/.rashy`;
5. installs `Rashy.app` from the mounted DMG with `ditto` to
   `/Applications/Rashy.app`;
6. verifies `codesign --verify --strict --deep`, `Contents/Info.plist` version
   and bundle id, and that the bundled brain manifest version matches the app
   version and its commit matches `HEAD`;
7. opens `/Applications/Rashy.app`. If the Mac is already onboarded, waits for
   the bundled brain to listen on `127.0.0.1:8765` and prints app/brain pids,
   version/commit and the permission readiness summary. After a clean prefs
   wipe the app opens first-run onboarding and starts its brain after setup
   completes; the script says so and exits 0.

Options:

- `--dmg PATH` use an existing DMG (no build).
- `--no-build` use the existing `dist/Rashy.dmg`.
- `--keep-data` keep preferences, onboarding, history, logs, models and
  `~/.rashy`; replace only the app.
- `--reset-permissions` also run `tccutil reset All ai.rashy.app` (never run
  otherwise).
- `--skip-check` skip `scripts/check_dmg.sh`; `--no-launch` do not open the app.
- `--dry-run` print the plan and change nothing (works with `--dmg`/`--no-build`).

Preserved and never read: Keychain item(s) for service `ai.rashy.app` and the
local signing keychain `~/Library/Keychains/rashy-signing.keychain-db`. The
script never calls `security`, never prints a secret, and never touches
`~/rashy` clones or unrelated files.

Note: the DMG is ad-hoc signed unless `RASHY_SIGN_ID` is set, and macOS ties
Accessibility/Screen Recording/Microphone grants (and Keychain item access) to
the app's signature. Expect to allow Keychain access again and to re-grant
permissions after a clean reinstall; `--keep-data` keeps onboarding but not the
signature.

## Safe local target for the live end-to-end check

`SafeChat` never uses the network. It has a deterministic 900×700 content
window, recipients **Amma**, **Appa**, **Test Contact**, a message field, a
Send button, and a transcript log at
`~/Library/Application Support/SafeChat/transcript.jsonl` (override with
`SAFECHAT_TRANSCRIPT` or `--transcript PATH`). Closing the window quits it.

```sh
scripts/build_safechat.sh --open   # builds, installs ~/Applications/SafeChat.app, opens it
scripts/build_safechat.sh --uninstall  # removes ~/Applications/SafeChat.app when done
```

Rashy's `open "SafeChat"` looks for apps in `/Applications`, `~/Applications`
and the system folders, so the fixture is installed as
`~/Applications/SafeChat.app` (`--no-install` keeps it in `build/e2e` only;
`SAFECHAT_APP_DIR` overrides the folder).

Expected permission prompts on this Mac (appear once, for Rashy):

- Onboarding / first launch: **Accessibility**, **Screen Recording** (accept
  Quit & Reopen if macOS asks), and **Microphone** if you grant voice.
- If the preserved custom-endpoint Keychain item is used by a rebuilt ad-hoc
  app: a Keychain access dialog for Rashy; choose **Always Allow** (or paste
  the key again with Replace in onboarding).
- No Automation/Apple Events prompt is needed for SafeChat: Rashy opens it
  with `open`, reads/clicks it through Accessibility and closes its window.

### Run the live flow

1. Copy the current history for a before/after comparison (clean reinstall
   deletes it):
   `cp "$HOME/Library/Application Support/Rashy/history.json" ~/.capy/work/history-before.json`
2. Build/install SafeChat (`scripts/build_safechat.sh --open`); close it if
   it opened, or leave it open: Rashy will open or bring it forward.
3. In Rashy choose **Drive** mode (consent it if asked) and send:
   `Open SafeChat, pick Amma, type Hello Amma, this is Rashy's safe test, and send it, then close SafeChat.`
4. Verify the recorded flow:

```sh
scripts/verify_flow.py SafeChat
scripts/verify_flow.py SafeChat --message "Hello Amma" --json-out ~/.capy/work/after.json
scripts/verify_flow.py SafeChat --baseline ~/.capy/work/history-before.json
```

`verify_flow.py` defaults to
`~/Library/Application Support/Rashy/history.json` and SafeChat's transcript.
It selects the newest Drive-mode task that opened `SafeChat`, asserts it
completed `done` with successful steps `open "SafeChat"` → click/press/focus
(pick recipient) → `type "..."` → send → close/quit, requires a matching
transcript entry for recipient `Amma` within the task's time window, and prints
per-step `think`/`send`/`see`/`act` timings (ms), medians and `PASS`/`FAIL`.
Passing `--baseline` accepts either a summary written by `--json-out` or a raw
`history.json`, and prints before/after medians with deltas. Exit code is 0
only on PASS.

Options: `--recipient NAME` (default `Amma`), `--message TEXT`,
`--transcript PATH`, `--history PATH` (or a positional path in either order),
`--target NAME`.
