# Signing Rashy updates

Rashy verifies a release's `rashy-update.json` with an Ed25519 public key
compiled into the build (`src/rashy/update_keys.json`). The matching private
key stays offline on the maintainer's machine: it is not in the repository, CI
or GitHub. This page is the runbook for creating that key and signing a
release. The updater's rules live in `src/rashy/update.py`.

## The key

- Key id: `2026-12` (the entry in `src/rashy/update_keys.json`).
- Private key: `~/.rashy/update-signing/ed25519.key`, mode `600`, base64 of
  the 32 raw bytes. Never commit it, paste it in an issue or upload it anywhere.
- Public key: base64 of the 32 raw bytes in `src/rashy/update_keys.json`, as
  `{"schema": 1, "keys": [{"id": "2026-12", "ed25519": "..."}]}`.

Create a new pair (refuses to write inside the repository, refuses to
overwrite an existing file, prints only the key id and public key):

```bash
python3 scripts/update_sign.py keygen --private ~/.rashy/update-signing/ed25519.key --id 2026-12
```

Put the printed `ed25519` value in `src/rashy/update_keys.json` in a build
that ships before anything is signed with that key. Tests never use the real
key; they generate throwaway keys in temporary folders.

### Backup and loss

Back up the private key in two offline places (for example an encrypted backup
and an offline encrypted USB stick), separate from GitHub. Do not keep a copy
in any repository or worktree.

- **Lost key:** existing installs will not accept any manifest signed by a new
  key. Users have to download a new build manually; ship a release whose
  `update_keys.json` contains the new public key, sign updates with the new key
  from then on. Do not delete the old public key from a build while older
  releases signed by it may still be offered.
- **Rotating or replacing a key:** add the new public key next to the old one
  in `update_keys.json` (the updater accepts any listed key), ship that build,
  then switch signing to the new key. Remove the old public key from a later
  build only after no signed release for it remains in the feed.
- **Compromised key:** remove its public key from `update_keys.json` in a new
  build and publish that build outside the updater; builds that have already
  shipped keep trusting the old key until they are updated.

### Alternative: a CI secret (not implemented)

The signed manifest could be produced in GitHub Actions from an encrypted
secret. That is not used here: it puts the key on GitHub and makes a GitHub
account or secret compromise enough to sign updates. If it is ever adopted,
keep the same key-generation rules, restrict the secret to the `release`
environment, and never let a pull request job read it.

## Signing a release

1. Push a `vX.Y.Z` tag. The Release workflow builds the DMG, MSI and AppImage,
   writes `SHA256SUMS` and the SBOM, and creates a **draft** release. It never
   publishes and never signs the update manifest.
2. On a machine with the private key, download the draft's artifacts into a
   folder (for example `release-vX.Y.Z/`):

   ```bash
   gh release download vX.Y.Z --dir release-vX.Y.Z
   (cd release-vX.Y.Z && shasum -a 256 -c SHA256SUMS)
   ```

   Check that every installer says `OK` (the folder also has `SHA256SUMS`,
   the SBOM and, when present, `rashy.rb`).
3. Sign the manifest. `--dir` picks up whichever standard artifacts are in the
   folder (`Rashy-macOS.dmg`, `Rashy-windows-x64.msi`,
   `Rashy-linux-x86_64.AppImage`); use `--asset PLATFORM=PATH` for explicit
   paths. Only platforms present in the folder are written to the manifest.

   ```bash
   python3 scripts/update_sign.py sign \
     --key ~/.rashy/update-signing/ed25519.key \
     --tag vX.Y.Z \
     --dir release-vX.Y.Z \
     --published 2026-12-20T10:00:00Z \
     --team-id ABCDE12345 \
     --publisher "Publisher Name"
   ```

   - `--published`: ISO UTC date (`YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SSZ`);
     defaults to now.
   - `--notes-url`: defaults to
     `https://github.com/eniyos/rashy/releases/tag/vX.Y.Z`.
   - `--team-id`: the 10-character Apple Developer ID Team ID. Leave it out
     (the manifest then has `"team_id": null`) until the DMG is signed with a
     Developer ID certificate and notarized; ad-hoc builds do not have one.
   - `--publisher`: the Windows Authenticode publisher. Leave it out
     (`"publisher": null`) until the MSI is signed.

   The script writes `rashy-update.json` and `rashy-update.json.sig` into the
   artifact folder (or `--out-dir`), and validates the result through
   `rashy.update.parse_manifest` and `verify_signature` before finishing.
   `rashy-update.json` holds exactly: `schema` (1), `version`, `tag`,
   `published`, `notes_url`, `assets` (each present platform with `name`,
   `sha256`, `size`, plus `team_id` for `macos-arm64` and `publisher` for
   `windows-x64`). `rashy-update.json.sig` is base64 of the raw 64-byte
   Ed25519 signature over the exact bytes of `rashy-update.json`.
4. Upload both files to the draft release:

   ```bash
   gh release upload vX.Y.Z release-vX.Y.Z/rashy-update.json release-vX.Y.Z/rashy-update.json.sig
   ```

   The manifest is uploaded after the workflow's `release_files.py` check of
   `dist/` (which covers installers, the cask, the SBOM and `SHA256SUMS`), so
   it stays out of `dist/` and `SHA256SUMS`.
5. Read the draft, then publish it. Once published, the next run of
   `rashy update check` (or Check for Updates in the app) on an older build
   offers `vX.Y.Z`. A release without both manifest files is ignored by the
   updater; if it is the newest release, the check reports that Rashy is up to
   date (for example v0.3.0 today, which has no signed manifest).

## Verifying

- Unit and round-trip tests: `python3 -m pytest tests/test_update.py tests/test_update_sign.py`
  (they use a fake GitHub on loopback and throwaway keys).
- End to end on a Mac: `app/scripts/e2e_update.sh`.
- The committed key must parse as one Ed25519 public key:
  `python3 -c 'from rashy import update; print(len(update.load_keys()))'` prints `1`.
- Against a published release: `rashy update check --current 0.3.0 --json`
  should report `available` for a correctly signed newer release, and
  `up_to_date` for a release without a manifest.
