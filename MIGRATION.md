# Migration notes

Internal engineering notes. Not shipped in any artifact.

## Version 0.3.1

v0.3.0 shipped on 2026-12-19. 0.3.1 is the release that carries this rebrand
cleanup and the parity rebuild, and makes Rashy macOS-only: the Windows and
Linux clients are removed. The protocol wire version is still v1; see
"Protocol and on-disk compatibility" below.

## Parity rebuild (0.3.1)

The brain, Mac app and protocol follow the upstream 0.3.0 behaviour again. Rashy-only behaviour added on main after the 0.3.0 tag
is removed: the playbook/doctrine layer and deterministic rungs, saved
reports/failures/playbooks, the explicit-send policy, external dictation
(Wispr Flow), on-device speech as the primary speech-to-text mode, the Show in
Dock preference, the Drive post-event access request, lock/asleep capture
recovery, the stale-target luma patch and retry ladder, wake-word stripping,
the voice e2e QA harness and `docs/playbook.md`. The Rashy name and branding,
the sage UI design, the cursor designs and the release infrastructure stay.
The custom OpenAI-compatible endpoint is re-added on top of the built-in
`openai-compatible` vendor as an app-side preset (Settings > Models > Custom
endpoint); the brain code is unchanged.

## Environment variables

Rashy reads only `RASHY_*` variables. Legacy upstream-prefixed variables are
not read and there is no fallback. Rename any scripts or shells that still set
the old prefix.

## Config and data directories

Rashy uses only its own paths:

- `~/.rashy` for data, memory, notes and models
- `~/.config/rashy/config.toml` and `./rashy.toml`
- `~/Library/Application Support/Rashy` and `~/Library/Logs/Rashy`

There is no legacy import path. Copy data by hand if needed.

## Bundle identifier and domains

`identity.json` at the repository root is the single config location for the
bundle identifier (`ai.rashy.app`) and the fixture bundle identifier.
`scripts/generate_identity.py` generates the app's bindings from it, and
`app/scripts/bundle.sh` fills the Info.plist templates at build time. Change the bundle identifier in `identity.json`, run the generator, and
rebuild; do not edit generated files by hand.

Changing the bundle identifier later resets macOS TCC grants, Keychain items
(`KeychainStore.service` uses the generated `Identity.bundleID`) and
UserDefaults domains, and changes the Homebrew zap path (filled from
`identity.json` by `scripts/ci/fill_cask.py`).

The canonical website is `https://eniyos.github.io/rashy/` (GitHub Pages) and
the canonical repository is `https://github.com/eniyos/rashy`. All domain and
URL slots point at these.

## User agent

Provider requests send `rashy/0.1`, a literal string matching the upstream
0.3.0 value, renamed. The brain hello reports `rashy/0.2` (also the upstream
0.3.0 literal, renamed).

## Protocol and on-disk compatibility

- The protocol schema is `rashy-protocol.v1.json` with the upstream 0.3.0
  fields; wire v1 is unchanged, so no protocol version bump.
- The brain hello reports `rashy/0.2`; the client name carries
  `Rashy.app/0.3`.
- Paths were already Rashy-only in 0.3.0 and are unchanged. App sessions keep
  their task list in memory again and the CLI keeps `tasks.sqlite` (tasks,
  notes and history). Existing `tasks.sqlite` files may still hold the
  removed `reports`, `failures` and `playbooks` tables; the restored code
  ignores them, so no destructive migration is needed.
- The only intentional identity change is the bundle identifier
  centralization in `identity.json` (value `ai.rashy.app`).

## Binary assets

No raster or binary asset in the tree visibly contains the old product name;
`app/Resources/AppIcon.icns`, `assets/` images, `docs/og.png` and
`docs/favicon.svg` were inspected/listed in the rebrand audit. Any future icon
or OG image change is a design task; none was edited here.
