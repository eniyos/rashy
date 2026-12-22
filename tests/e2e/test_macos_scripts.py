"""macOS-only checks for the build/reinstall/E2E shell scripts (no real reinstall)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "scripts"
BUNDLE_ID = json.loads((ROOT / "identity.json").read_text(encoding="utf-8"))["bundle_id"]
pytestmark = pytest.mark.skipif(sys.platform != "darwin", reason="macOS-only scripts")


def test_scripts_are_executable_and_parse():
    for name in ("build_dmg.sh", "check_dmg.sh", "build_safechat.sh", "reinstall_macos.sh"):
        path = SCRIPTS / name
        assert path.is_file(), name
        assert os.access(path, os.X_OK), f"{name} is not executable"
        subprocess.run(["sh", "-n", str(path)], check=True)
    for name in ("verify_flow.py", "dmg_brain.py"):
        path = SCRIPTS / name
        assert path.is_file(), name
        compile(path.read_text(encoding="utf-8"), str(path), "exec")


def test_reinstall_help_lists_safety_flags():
    out = subprocess.run([str(SCRIPTS / "reinstall_macos.sh"), "--help"], capture_output=True, text=True, check=True)
    text = out.stdout
    for flag in ("--dmg", "--no-build", "--keep-data", "--reset-permissions", "--dry-run"):
        assert flag in text
    assert "Never" in text and "keychain secrets" in text


def test_reinstall_dry_run_changes_nothing(tmp_path):
    home = tmp_path / "home"
    prefs = home / "Library" / "Preferences"
    prefs.mkdir(parents=True)
    plist = prefs / f"{BUNDLE_ID}.plist"
    plist.write_text("untouched", encoding="utf-8")
    support = home / "Library" / "Application Support" / "Rashy"
    support.mkdir(parents=True)
    (support / "signing-keychain.pass").write_text("keep", encoding="utf-8")
    (support / "history.json").write_text("[]", encoding="utf-8")
    (home / ".rashy").mkdir()
    (home / ".rashy" / "memory.json").write_text("{}", encoding="utf-8")
    dmg = tmp_path / "Rashy.dmg"
    dmg.write_bytes(b"not a real dmg")
    env = {
        "HOME": str(home),
        "PATH": os.environ["PATH"],
        "USER": os.environ.get("USER", "test"),
        "LOGNAME": os.environ.get("LOGNAME", "test"),
    }
    for extra in ([], ["--reset-permissions"]):
        done = subprocess.run(
            [str(SCRIPTS / "reinstall_macos.sh"), "--dry-run", "--no-build", "--dmg", str(dmg), *extra],
            capture_output=True,
            text=True,
            env=env,
        )
        assert done.returncode == 0, done.stderr
        assert "Dry run" in done.stdout and "would remove" in done.stdout
        if extra:
            assert f"tccutil reset All {BUNDLE_ID}" in done.stdout
        else:
            assert "tccutil" not in done.stdout
        assert "Keychain items" in done.stdout
    assert plist.exists() and plist.read_text(encoding="utf-8") == "untouched"
    assert (support / "signing-keychain.pass").exists()
    assert (support / "history.json").exists()
    assert (home / ".rashy" / "memory.json").exists()
    assert dmg.exists()


def test_reinstall_missing_dmg_fails_cleanly(tmp_path):
    env = {"HOME": str(tmp_path), "PATH": os.environ["PATH"]}
    done = subprocess.run(
        [str(SCRIPTS / "reinstall_macos.sh"), "--dry-run", "--no-build", "--dmg", str(tmp_path / "nope.dmg")],
        capture_output=True,
        text=True,
        env=env,
    )
    assert done.returncode != 0
    assert "no DMG at" in done.stderr


def test_dmg_brain_check_lock():
    if sys.version_info < (3, 11):
        pytest.skip("dmg_brain.py needs Python 3.11+ (tomllib)")
    done = subprocess.run(
        [sys.executable, str(SCRIPTS / "dmg_brain.py"), "check-lock"],
        capture_output=True,
        text=True,
    )
    assert done.returncode == 0, done.stderr
    assert "brain-lock.txt matches pyproject.toml" in done.stdout
