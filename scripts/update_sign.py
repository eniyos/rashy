#!/usr/bin/env python3
"""Make Rashy's offline Ed25519 update key and sign a release manifest.

    python3 scripts/update_sign.py keygen --private PATH [--id 2026-12]
    python3 scripts/update_sign.py sign --key PATH --tag v0.3.1 --dir RELEASE_DIR \\
        [--published 2026-12-20T10:00:00Z] [--notes-url URL] \\
        [--team-id ABCDE12345] [--publisher "Publisher Name"] \\
        [--asset PLATFORM=PATH ...] [--out-dir DIR]

`keygen` writes the private key (base64 of the 32 raw bytes, mode 600) to a
path outside the repository and prints only the key id and public key. Never
commit, paste or upload the private key; keep two offline backups.

`sign` hashes the release artifacts, writes `rashy-update.json` and
`rashy-update.json.sig` (base64 of the raw 64-byte Ed25519 signature over the
manifest bytes), and checks both through `rashy.update` before finishing.
The schema is the one `src/rashy/update.py` parses (runbook:
docs/update-signing.md).
"""

from __future__ import annotations

import argparse
import base64
import binascii
import hashlib
import json
import os
import re
import stat
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT / "src") not in sys.path:
    sys.path.insert(0, str(ROOT / "src"))

from rashy.update import (  # noqa: E402
    ASSET_NAME,
    MANIFEST_NAME,
    SIGNATURE_NAME,
    parse_manifest,
    verify_signature,
)

DEFAULT_NAMES = {
    "macos-arm64": "Rashy-macOS.dmg",
    "windows-x64": "Rashy-windows-x64.msi",
    "linux-x86_64": "Rashy-linux-x86_64.AppImage",
}
# The extra field each platform's asset object must carry (null until known).
EXTRA_FIELD = {"macos-arm64": "team_id", "windows-x64": "publisher"}
KEY_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,31}")
TAG = re.compile(r"v(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})")
PUBLISHED = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
DATE_ONLY = re.compile(r"\d{4}-\d{2}-\d{2}")
TEAM_ID = re.compile(r"[A-Z0-9]{10}")
NOTES_BASE = "https://github.com/eniyos/rashy/releases/tag/"


class SignError(Exception):
    """A refusal or failure, in plain words for the maintainer."""


def _keypair():
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    return serialization, Ed25519PrivateKey


def keygen(private_path: Path, key_id: str | None = None) -> dict:
    """Create a new keypair at `private_path`; return id, public key and path."""
    key_id = key_id or time.strftime("%Y-%m", time.gmtime())
    if not KEY_ID.fullmatch(key_id):
        raise SignError(f"key id {key_id!r} must be 1-32 characters of A-Z a-z 0-9 . _ -")
    path = private_path.expanduser().resolve()
    root = ROOT.resolve()
    if path == root or root in path.parents:
        raise SignError(f"refusing to write the private key inside the repository: {path}")
    if path.exists():
        raise SignError(f"{path} already exists; refusing to overwrite a private key")
    serialization, Ed25519PrivateKey = _keypair()
    key = Ed25519PrivateKey.generate()
    raw = key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption())
    public = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "w") as fh:
            fh.write(base64.b64encode(raw).decode() + "\n")
    except BaseException:
        path.unlink(missing_ok=True)
        raise
    os.chmod(path, 0o600)
    return {"id": key_id, "ed25519": base64.b64encode(public).decode(), "private_path": str(path)}


def load_private_key(path: Path) -> bytes:
    path = path.expanduser()
    try:
        text = path.read_text()
    except OSError as exc:
        raise SignError(f"cannot read the private key {path}: {exc.strerror or exc}") from None
    if os.name == "posix":
        mode = stat.S_IMODE(path.stat().st_mode)
        if mode & 0o077:
            raise SignError(f"the private key {path} is readable by other users (mode {mode:04o}); run chmod 600 on it")
    try:
        raw = base64.b64decode("".join(text.split()), validate=True)
    except (binascii.Error, ValueError):
        raise SignError(f"the private key {path} is not base64 of an Ed25519 private key") from None
    if len(raw) != 32:
        raise SignError(f"the private key {path} is not a 32-byte Ed25519 private key")
    return raw


def _sha256_size(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            digest.update(block)
            size += len(block)
    return digest.hexdigest(), size


def _collect(platform: str, path: Path) -> dict:
    if not path.is_file():
        raise SignError(f"artifact for {platform} is not a file: {path}")
    name = path.name
    if not ASSET_NAME.fullmatch(name) or ".." in name:
        raise SignError(f"artifact name {name!r} for {platform} is not a release asset name")
    digest, size = _sha256_size(path)
    if size <= 0:
        raise SignError(f"artifact for {platform} is empty: {path}")
    asset = {"name": name, "sha256": digest, "size": size}
    return asset


def build_manifest(
    tag: str,
    assets: dict[str, Path],
    published: str,
    notes_url: str,
    team_id: str | None = None,
    publisher: str | None = None,
) -> tuple[bytes, dict]:
    if not TAG.fullmatch(tag):
        raise SignError(f"tag {tag!r} is not vMAJOR.MINOR.PATCH")
    if not assets:
        raise SignError("no release artifacts were given")
    for plat in assets:
        if plat not in DEFAULT_NAMES:
            raise SignError(f"unknown platform {plat!r}; expected one of {', '.join(DEFAULT_NAMES)}")
    if DATE_ONLY.fullmatch(published):
        published += "T00:00:00Z"
    if not PUBLISHED.fullmatch(published):
        raise SignError(f"published {published!r} is not an ISO UTC date like 2026-12-20T10:00:00Z")
    if not isinstance(notes_url, str) or not notes_url.startswith("https://") or len(notes_url) > 200:
        raise SignError("notes URL must be an https:// address")
    if team_id is not None and not TEAM_ID.fullmatch(team_id):
        raise SignError("team id must be 10 uppercase letters or digits (Apple Developer Team ID)")
    if publisher is not None and not (isinstance(publisher, str) and 0 < len(publisher) <= 200):
        raise SignError("publisher must be 1-200 characters")

    manifest_assets = {}
    for plat in DEFAULT_NAMES:
        if plat not in assets:
            continue
        asset = _collect(plat, assets[plat])
        extra = EXTRA_FIELD.get(plat)
        if extra == "team_id":
            asset["team_id"] = team_id
        elif extra == "publisher":
            asset["publisher"] = publisher
        manifest_assets[plat] = asset
    manifest = {
        "schema": 1,
        "version": tag[1:],
        "tag": tag,
        "published": published,
        "notes_url": notes_url,
        "assets": manifest_assets,
    }
    raw = (json.dumps(manifest, indent=2) + "\n").encode("utf-8")
    parse_manifest(raw)  # the updater's own validation, before anything is signed
    return raw, manifest


def _resolve_assets(dir_path: Path | None, explicit: list[str]) -> dict[str, Path]:
    found: dict[str, Path] = {}
    if dir_path is not None:
        if not dir_path.is_dir():
            raise SignError(f"release directory not found: {dir_path}")
        for plat, name in DEFAULT_NAMES.items():
            candidate = dir_path / name
            if candidate.is_file():
                found[plat] = candidate
    for item in explicit:
        plat, sep, rest = item.partition("=")
        if not sep or not plat or not rest:
            raise SignError(f"--asset must be PLATFORM=PATH, got {item!r}")
        if plat not in DEFAULT_NAMES:
            raise SignError(f"unknown platform {plat!r}; expected one of {', '.join(DEFAULT_NAMES)}")
        found[plat] = Path(rest).expanduser()
    return found


def sign_release(
    key_path: Path,
    tag: str,
    dir_path: Path | None,
    explicit_assets: list[str],
    published: str | None = None,
    notes_url: str | None = None,
    team_id: str | None = None,
    publisher: str | None = None,
    out_dir: Path | None = None,
) -> tuple[Path, Path]:
    raw_key = load_private_key(key_path)
    serialization, Ed25519PrivateKey = _keypair()
    key = Ed25519PrivateKey.from_private_bytes(raw_key)
    public = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    assets = _resolve_assets(dir_path, explicit_assets)
    if not assets:
        raise SignError("no release artifacts found (looked for " + ", ".join(DEFAULT_NAMES.values()) + ")")
    if published is None:
        published = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    if notes_url is None:
        notes_url = NOTES_BASE + tag
    manifest_raw, _ = build_manifest(tag, assets, published, notes_url, team_id, publisher)
    signature_raw = key.sign(manifest_raw)
    sig_text = base64.b64encode(signature_raw).decode() + "\n"
    verify_signature(manifest_raw, sig_text.encode(), [public])
    target = out_dir or dir_path or Path(".")
    target.mkdir(parents=True, exist_ok=True)
    manifest_path = target / MANIFEST_NAME
    sig_path = target / SIGNATURE_NAME
    manifest_path.write_bytes(manifest_raw)
    sig_path.write_text(sig_text)
    return manifest_path, sig_path


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="Make Rashy's offline update key, or sign a release manifest.")
    sub = p.add_subparsers(dest="cmd", required=True)

    kg = sub.add_parser("keygen", help="create a new Ed25519 keypair offline (private key stays outside the repo)")
    kg.add_argument("--private", required=True, type=Path, help="path for the private key (outside the repository)")
    kg.add_argument("--id", help="key id written into update_keys.json (default: current YYYY-MM, UTC)")

    sg = sub.add_parser("sign", help="write rashy-update.json and rashy-update.json.sig for a release")
    sg.add_argument("--key", required=True, type=Path, help="private key made by keygen")
    sg.add_argument("--tag", required=True, help="release tag, vX.Y.Z")
    sg.add_argument("--dir", type=Path, help="folder with the downloaded release artifacts")
    sg.add_argument("--asset", action="append", default=[], metavar="PLATFORM=PATH", help="an artifact by path")
    sg.add_argument("--published", help="ISO UTC date: YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ (default: now)")
    sg.add_argument("--notes-url", help=f"release notes URL (default: {NOTES_BASE}vX.Y.Z)")
    sg.add_argument("--team-id", help="macOS Developer ID Team ID (10 characters); omit until notarized")
    sg.add_argument("--publisher", help="Windows Authenticode publisher subject; omit until signed")
    sg.add_argument("--out-dir", type=Path, help="folder for the manifest and signature (default: --dir or .)")
    return p


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        if args.cmd == "keygen":
            made = keygen(args.private, args.id)
            print(f"key id: {made['id']}")
            print(f"public key: {made['ed25519']}")
            print(f'update_keys.json entry: {{"id": "{made["id"]}", "ed25519": "{made["ed25519"]}"}}')
            print(f"private key: {made['private_path']} (mode 600, outside the repository)")
            return 0
        manifest_path, sig_path = sign_release(
            key_path=args.key,
            tag=args.tag,
            dir_path=args.dir,
            explicit_assets=args.asset,
            published=args.published,
            notes_url=args.notes_url,
            team_id=args.team_id,
            publisher=args.publisher,
            out_dir=args.out_dir,
        )
        print(f"wrote {manifest_path}")
        print(f"wrote {sig_path}")
        return 0
    except SignError as exc:
        print(f"update_sign: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
