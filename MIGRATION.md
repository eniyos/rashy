# Migration notes

Internal engineering notes. Not shipped in any artifact.

## Version 0.3.1

The v0.3.0 Windows MSI reused the upstream installer identity and shipped on
2026-12-19. 0.3.1 replaces it with Rashy's own installer identity and is the
release that carries this rebrand cleanup. The protocol wire version is still
v1; see "Protocol and on-disk compatibility" below.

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
bundle identifier (currently `ai.rashy.app.PLACEHOLDER`) and the fixture
bundle identifier. `scripts/generate_identity.py` generates the Python, Swift
and Rust bindings from it, and `app/scripts/bundle.sh` fills the Info.plist
templates at build time. Change the placeholder in `identity.json`, run the
generator, and rebuild; do not edit generated files by hand.

Changing the bundle identifier later resets macOS TCC grants, Keychain items
(`KeychainStore.service` uses the generated `Identity.bundleID`) and
UserDefaults domains, and changes the Homebrew zap path (filled from
`identity.json` by `scripts/ci/fill_cask.py`).

All domain and URL slots are marked `TODO(RASHY_DOMAIN)` so one grep finds
them. They currently point at the GitHub repository and GitHub Pages site;
the final bundle identifier and domain are decided later.

## User agent

Provider requests send `rashy/<package version>`, derived from
`rashy.__version__`; it is no longer a hardcoded string.

## Windows MSI identity

The 0.3.0 MSI (published 2026-12-19) reused the upstream project's
UpgradeCode and two component GUIDs, so installing it over an upstream build
could upgrade or remove that build. 0.3.1 uses new GUIDs:

- UpgradeCode: `{6956D037-B7F3-4DED-812D-F0E8BB77687C}`
- PathEntry component: `{E69E0E15-0805-467C-AAAB-F24B408BB14D}`
- StartMenuEntry component: `{3CA6B250-94A6-4DD6-9BB8-83D3A83D3C46}`

MajorUpgrade remains for future Rashy releases sharing the new UpgradeCode.
Rashy 0.3.1 installs side by side with any upstream build and does not use
the upstream UpgradeCode. Product name, install folder
(`Program Files\Rashy`), PATH entry, Start menu entry and registry keys were
already Rashy-specific; the MSI now also ships `LICENSE.txt` and `NOTICE.txt`.

## Protocol and on-disk compatibility

- The protocol schema is `rashy-protocol.v1.json`; wire v1 is unchanged, so
  no protocol compatibility break.
- The brain hello still reports `rashy/<version>` (now `rashy/0.3.1`); the
  client name still carries `Rashy.app/0.3`.
- No on-disk format or path changed in this pass; the paths were already
  Rashy-only in 0.3.0.
- The only intentional identity changes are the bundle identifier placeholder
  centralization (movement to `identity.json`; value is now the placeholder
  until the final bundle identifier is chosen) and the Windows MSI identity.

## Binary assets

No raster or binary asset in the tree visibly contains the old product name;
`app/Resources/AppIcon.icns`, `assets/` images, `docs/og.png` and
`docs/favicon.svg` were inspected/listed in the rebrand audit. Any future icon
or OG image change is a design task; none was edited here.
