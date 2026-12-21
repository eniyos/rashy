"""scripts/update_sign.py: offline Ed25519 update key and release manifest signing.

Throwaway keys only: every key here is generated into a temporary folder
outside the repository (CI's pytest tmp_path lives under .scratch/ in the
checkout, which keygen refuses). The shipped public key in
src/rashy/update_keys.json is tested for shape, never used to sign.
"""

from __future__ import annotations

import base64
import hashlib
import importlib.util
import json
import os
import shutil
import stat
import sys
import tempfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("update_sign", ROOT / "scripts" / "update_sign.py")
update_sign = importlib.util.module_from_spec(spec)
spec.loader.exec_module(update_sign)

sys.path.insert(0, str(ROOT / "tests"))

from fake_github import FakeGitHub, keygen as fake_keygen, keys_json, write_release  # noqa: E402
from rashy import update  # noqa: E402
from rashy.update import UpdateError  # noqa: E402

DMG = b"macos installer bytes " * 200
MSI = b"windows installer bytes " * 150
APPIMAGE = b"linux appimage bytes " * 120


def make_release_dir(tmp_path: Path) -> Path:
    d = tmp_path / "release"
    d.mkdir()
    (d / "Rashy-macOS.dmg").write_bytes(DMG)
    (d / "Rashy-windows-x64.msi").write_bytes(MSI)
    (d / "Rashy-linux-x86_64.AppImage").write_bytes(APPIMAGE)
    return d


@pytest.fixture
def outside():
    """A temporary folder outside the repository (system temp dir)."""
    d = Path(tempfile.mkdtemp(prefix="rashy-update-sign-"))
    yield d
    shutil.rmtree(d, ignore_errors=True)


@pytest.fixture
def key(outside):
    path = outside / "keys" / "ed25519.key"
    made = update_sign.keygen(path, "test-1")
    return path, made


def verify_with_public(manifest: bytes, sig: bytes, public_b64: str) -> None:
    update.verify_signature(manifest, sig, [base64.b64decode(public_b64)])


# ------------------------------------------------------------------- keygen
def test_keygen_writes_mode_600_outside_repo_and_prints_only_public(outside, capsys):
    path = outside / "private" / "ed25519.key"
    assert update_sign.main(["keygen", "--private", str(path), "--id", "2026-12"]) == 0
    out = capsys.readouterr().out
    assert "key id: 2026-12" in out
    secret = path.read_text().strip()
    assert secret and secret not in out  # never printed
    assert len(base64.b64decode(secret, validate=True)) == 32
    if sys.platform != "win32":  # Windows reports 0o666 for any file
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
    line = next(x for x in out.splitlines() if x.startswith("public key: "))
    public_b64 = line.partition(": ")[2]
    assert len(base64.b64decode(public_b64, validate=True)) == 32
    assert public_b64 in out


def test_keygen_refuses_path_inside_repo(tmp_path):
    with pytest.raises(update_sign.SignError, match="inside the repository"):
        update_sign.keygen(ROOT / "should-never-exist.key")
    with pytest.raises(update_sign.SignError, match="inside the repository"):
        update_sign.keygen(ROOT / "scripts" / "nested.key")
    assert not (ROOT / "should-never-exist.key").exists()
    assert not (ROOT / "scripts" / "nested.key").exists()


def test_keygen_refuses_overwrite_and_bad_id(outside):
    path = outside / "k.key"
    update_sign.keygen(path, "one")
    before = path.read_text()
    with pytest.raises(update_sign.SignError, match="already exists"):
        update_sign.keygen(path, "two")
    assert path.read_text() == before
    with pytest.raises(update_sign.SignError, match="key id"):
        update_sign.keygen(outside / "other.key", "bad id")
    assert not (outside / "other.key").exists()


def test_default_key_id_is_current_month(outside):
    made = update_sign.keygen(outside / "k.key")
    assert len(made["id"].split("-")) == 2 and len(made["id"]) == 7


def test_load_private_key_rejects_world_readable_and_garbage(outside, monkeypatch):
    path = outside / "k.key"
    update_sign.keygen(path, "x")
    if os.name == "posix":  # the mode check only runs on POSIX
        with monkeypatch.context() as m:
            m.setattr(update_sign.stat, "S_IMODE", lambda _mode: 0o644)
            with pytest.raises(update_sign.SignError, match="chmod 600"):
                update_sign.load_private_key(path)
    garbage = outside / "bad.key"
    garbage.write_text("not base64!")
    os.chmod(garbage, 0o600)
    with pytest.raises(update_sign.SignError, match="not base64"):
        update_sign.load_private_key(garbage)
    short = outside / "short.key"
    short.write_text(base64.b64encode(b"short").decode())
    os.chmod(short, 0o600)
    with pytest.raises(update_sign.SignError, match="32-byte"):
        update_sign.load_private_key(short)


# ------------------------------------------------------------------ shipped
def test_shipped_update_key_is_a_valid_ed25519_public_key():
    data = json.loads((ROOT / "src" / "rashy" / "update_keys.json").read_text())
    assert data["schema"] == 1
    assert data["keys"] == [{"id": "2026-12", "ed25519": "yLUf/1vW4FnYelc+2X4P8hhytCXyGell3rrBwK42kOY="}]
    keys = update.load_keys()
    assert keys == [base64.b64decode(data["keys"][0]["ed25519"])]
    # A build with a key no longer reports no_key; it asks GitHub.
    assert len(keys) == 1


# ------------------------------------------------------------------- signing
def test_sign_writes_exact_schema_and_verifies(tmp_path, key):
    private, made = key
    d = make_release_dir(tmp_path)
    mpath, spath = update_sign.sign_release(
        key_path=private,
        tag="v0.3.1",
        dir_path=d,
        explicit_assets=[],
        published="2026-12-20T10:00:00Z",
        team_id="ABCDE12345",
        publisher="Rashy contributors",
    )
    assert mpath == d / "rashy-update.json"
    assert spath == d / "rashy-update.json.sig"
    raw = mpath.read_bytes()
    data = json.loads(raw)
    assert set(data) == {"schema", "version", "tag", "published", "notes_url", "assets"}
    assert data["schema"] == 1 and data["version"] == "0.3.1" and data["tag"] == "v0.3.1"
    assert data["published"] == "2026-12-20T10:00:00Z"
    assert data["notes_url"] == "https://github.com/eniyos/rashy/releases/tag/v0.3.1"
    assert data["assets"] == {
        "macos-arm64": {
            "name": "Rashy-macOS.dmg",
            "sha256": hashlib.sha256(DMG).hexdigest(),
            "size": len(DMG),
            "team_id": "ABCDE12345",
        },
        "windows-x64": {
            "name": "Rashy-windows-x64.msi",
            "sha256": hashlib.sha256(MSI).hexdigest(),
            "size": len(MSI),
            "publisher": "Rashy contributors",
        },
        "linux-x86_64": {
            "name": "Rashy-linux-x86_64.AppImage",
            "sha256": hashlib.sha256(APPIMAGE).hexdigest(),
            "size": len(APPIMAGE),
        },
    }
    parsed = update.parse_manifest(raw)
    assert parsed.version == "0.3.1" and set(parsed.assets) == set(update.PLATFORMS)
    sig = spath.read_bytes()
    assert base64.b64decode(b"".join(sig.split()), validate=True).__len__() == 64
    verify_with_public(raw, sig, made["ed25519"])


def test_sign_without_team_or_publisher_writes_nulls(tmp_path, key):
    private, made = key
    d = make_release_dir(tmp_path)
    mpath, spath = update_sign.sign_release(private, "v0.3.1", d, [], published="2026-12-20")
    data = json.loads(mpath.read_bytes())
    assert data["published"] == "2026-12-20T00:00:00Z"
    assert data["assets"]["macos-arm64"]["team_id"] is None
    assert data["assets"]["windows-x64"]["publisher"] is None
    verify_with_public(mpath.read_bytes(), spath.read_bytes(), made["ed25519"])


def test_sign_only_present_platforms_and_explicit_asset(tmp_path, key):
    private, made = key
    d = tmp_path / "one"
    d.mkdir()
    dmg = tmp_path / "Rashy-macOS.dmg"
    dmg.write_bytes(DMG)
    mpath, spath = update_sign.sign_release(
        private, "v0.3.1", None, [f"macos-arm64={dmg}"], published="2026-12-20T10:00:00Z", out_dir=d
    )
    data = json.loads(mpath.read_bytes())
    assert set(data["assets"]) == {"macos-arm64"}
    assert data["assets"]["macos-arm64"]["team_id"] is None
    assert mpath == d / "rashy-update.json"
    verify_with_public(mpath.read_bytes(), spath.read_bytes(), made["ed25519"])


def test_custom_notes_url(tmp_path, key):
    private, _ = key
    d = make_release_dir(tmp_path)
    mpath, _ = update_sign.sign_release(
        private,
        "v0.3.1",
        d,
        [],
        published="2026-12-20T10:00:00Z",
        notes_url="https://eniyos.github.io/rashy/release-notes/v0.3.1/",
    )
    assert json.loads(mpath.read_bytes())["notes_url"] == "https://eniyos.github.io/rashy/release-notes/v0.3.1/"


# ------------------------------------------------------------------ tampering
def test_tampered_manifest_is_rejected(tmp_path, key):
    private, made = key
    d = make_release_dir(tmp_path)
    mpath, spath = update_sign.sign_release(private, "v0.3.1", d, [], published="2026-12-20T10:00:00Z")
    raw = mpath.read_bytes()
    sig = spath.read_bytes()
    tampered = raw.replace(hashlib.sha256(DMG).hexdigest().encode(), b"0" * 64)
    assert tampered != raw
    with pytest.raises(UpdateError, match="not signed by Rashy"):
        verify_with_public(tampered, sig, made["ed25519"])


@pytest.mark.parametrize(
    "signature",
    [
        b"AAAA\n",
        base64.b64encode(bytes(64)) + b"\n",
        base64.b64encode(bytes([1] * 64)) + b"\n",
        b"not base64!!\n",
    ],
)
def test_bad_or_tampered_signature_is_rejected(tmp_path, key, signature):
    private, made = key
    d = make_release_dir(tmp_path)
    mpath, _ = update_sign.sign_release(private, "v0.3.1", d, [], published="2026-12-20T10:00:00Z")
    with pytest.raises(UpdateError):
        verify_with_public(mpath.read_bytes(), signature, made["ed25519"])


def test_signature_from_another_key_is_rejected(tmp_path, key):
    private, _ = key
    d = make_release_dir(tmp_path)
    mpath, spath = update_sign.sign_release(private, "v0.3.1", d, [], published="2026-12-20T10:00:00Z")
    _, other = fake_keygen()
    with pytest.raises(UpdateError, match="not signed by Rashy"):
        verify_with_public(mpath.read_bytes(), spath.read_bytes(), base64.b64encode(other).decode())


# -------------------------------------------------------------------- errors
def test_missing_directory_or_artifacts_is_an_error(tmp_path, key):
    private, _ = key
    with pytest.raises(update_sign.SignError, match="directory not found"):
        update_sign.sign_release(private, "v0.3.1", tmp_path / "nope", [])
    empty = tmp_path / "empty"
    empty.mkdir()
    with pytest.raises(update_sign.SignError, match="no release artifacts found"):
        update_sign.sign_release(private, "v0.3.1", empty, [])


def test_explicit_asset_must_exist_and_be_valid(tmp_path, key):
    private, _ = key
    d = tmp_path / "d"
    d.mkdir()
    with pytest.raises(update_sign.SignError, match="not a file"):
        update_sign.sign_release(private, "v0.3.1", None, [f"macos-arm64={tmp_path / 'missing.dmg'}"], out_dir=d)
    empty = tmp_path / "Rashy-macOS.dmg"
    empty.write_bytes(b"")
    with pytest.raises(update_sign.SignError, match="empty"):
        update_sign.sign_release(private, "v0.3.1", None, [f"macos-arm64={empty}"], out_dir=d)
    bad = tmp_path / "bad name.dmg"
    bad.write_bytes(b"x")
    with pytest.raises(update_sign.SignError, match="not a release asset name"):
        update_sign.sign_release(private, "v0.3.1", None, [f"macos-arm64={bad}"], out_dir=d)
    with pytest.raises(update_sign.SignError, match="PLATFORM=PATH"):
        update_sign.sign_release(private, "v0.3.1", None, ["macos-arm64"], out_dir=d)
    with pytest.raises(update_sign.SignError, match="unknown platform"):
        update_sign.sign_release(private, "v0.3.1", None, [f"plan9={bad}"], out_dir=d)


@pytest.mark.parametrize(
    "kw, match",
    [
        ({"tag": "0.3.1"}, "vMAJOR.MINOR.PATCH"),
        ({"tag": "v0.3"}, "vMAJOR.MINOR.PATCH"),
        ({"published": "20 Dec 2026"}, "ISO UTC date"),
        ({"team_id": "bad"}, "team id"),
        ({"team_id": "abcdefghij"}, "team id"),
        ({"notes_url": "http://example.com/x"}, "https://"),
        ({"notes_url": ""}, "https://"),
        ({"publisher": ""}, "publisher"),
    ],
)
def test_bad_metadata_is_refused(tmp_path, key, kw, match):
    private, _ = key
    d = make_release_dir(tmp_path)
    args = {"tag": "v0.3.1", "published": "2026-12-20T10:00:00Z"}
    args.update(kw)
    with pytest.raises(update_sign.SignError, match=match):
        update_sign.sign_release(private, dir_path=d, explicit_assets=[], **args)


def test_cli_sign_reports_errors_and_success(tmp_path, key, capsys):
    private, _ = key
    d = make_release_dir(tmp_path)
    assert update_sign.main(["sign", "--key", str(private), "--tag", "nope", "--dir", str(d)]) == 1
    assert "vMAJOR.MINOR.PATCH" in capsys.readouterr().err
    assert (
        update_sign.main(
            ["sign", "--key", str(private), "--tag", "v0.3.1", "--dir", str(d), "--published", "2026-12-20"]
        )
        == 0
    )
    out = capsys.readouterr().out
    assert str(d / "rashy-update.json") in out and str(d / "rashy-update.json.sig") in out
    assert private.read_text().strip() not in out


# -------------------------------------------------------------- end to end
def test_signed_manifest_round_trips_through_a_fake_github(tmp_path, key):
    """The updater accepts a release carrying the manifest and signature made by the script."""
    private, made = key
    d = make_release_dir(tmp_path)
    mpath, spath = update_sign.sign_release(
        private, "v0.3.1", d, [], published="2026-12-20T10:00:00Z", team_id="ABCDE12345"
    )
    manifest = mpath.read_bytes()
    signature = spath.read_bytes()
    verify_with_public(manifest, signature, made["ed25519"])
    feed_dir = tmp_path / "feed"
    feed_dir.mkdir()
    write_release(
        feed_dir,
        "0.3.1",
        {"macos-arm64": DMG},
        None,
        manifest=manifest,
        signature=signature,
    )
    keys = tmp_path / "keys.json"
    keys.write_text(keys_json(base64.b64decode(made["ed25519"])))
    with FakeGitHub(feed_dir) as gh:
        out = update.check("0.3.0", "macos-arm64", update.Feed.loopback(gh.base, keys_file=keys))
        assert out["status"] == "available" and out["version"] == "0.3.1"
        assert out["asset"]["sha256"] == hashlib.sha256(DMG).hexdigest()
        got = update.download("0.3.0", tmp_path / "dl", "macos-arm64", update.Feed.loopback(gh.base, keys_file=keys))
        assert got["status"] == "downloaded" and Path(got["path"]).read_bytes() == DMG


def test_shipped_key_ignores_a_release_without_a_signed_manifest(tmp_path):
    """What a build shipping this tree's key reports against the published v0.3.0."""
    feed_dir = tmp_path / "feed"
    rel = feed_dir / "v0.3.0"
    rel.mkdir(parents=True)
    (rel / "Rashy-macOS.dmg").write_bytes(DMG)
    (feed_dir / "releases.json").write_text(
        json.dumps(
            [
                {
                    "tag_name": "v0.3.0",
                    "draft": False,
                    "prerelease": False,
                    "assets": [{"name": "Rashy-macOS.dmg"}, {"name": "SHA256SUMS"}],
                }
            ]
        )
    )
    shipped = ROOT / "src" / "rashy" / "update_keys.json"
    with FakeGitHub(feed_dir) as gh:
        feed = update.Feed.loopback(gh.base, keys_file=shipped)
        for current in ("0.3.0", "0.2.0"):
            out = update.check(current, "macos-arm64", feed)
            assert out["status"] == "up_to_date"
        assert len(gh.requests) == 2  # only the releases list, no manifest fetch
