"""The bundle identifier lives in one place (identity.json) and is generated
or read from there everywhere else; the generated bindings are never stale."""

from __future__ import annotations

import json
import plistlib
import subprocess
import sys
from pathlib import Path

import rashy
from rashy import cli
from rashy.identity import BUNDLE_ID, FIXTURE_BUNDLE_ID
from rashy.providers import _http

ROOT = Path(__file__).resolve().parents[1]


def identity() -> dict:
    return json.loads((ROOT / "identity.json").read_text(encoding="utf-8"))


def test_the_config_has_the_final_bundle_identifier():
    assert identity()["bundle_id"] == "ai.rashy.app"
    assert set(identity()) == {"bundle_id", "fixture_bundle_id"}


# Built from parts so this file never matches itself.
MARKERS = (b"TODO(" + b"RASHY_DOMAIN)", b"PLACE" + b"HOLDER")


def test_no_placeholder_markers_remain():
    listed = (
        subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z"], check=True, capture_output=True)
        .stdout.decode("utf-8")
        .split("\0")
    )
    offenders = []
    for rel in filter(None, listed):
        path = ROOT / rel
        if not path.is_file():
            continue
        data = path.read_bytes()
        if MARKERS[0] in data or MARKERS[1] in data:
            offenders.append(rel)
    assert offenders == [], offenders


def test_generated_bindings_are_current():
    done = subprocess.run(
        [sys.executable, str(ROOT / "scripts" / "generate_identity.py"), "--check"],
        capture_output=True,
        text=True,
    )
    assert done.returncode == 0, done.stderr


def test_python_reads_the_generated_binding():
    assert BUNDLE_ID == identity()["bundle_id"] == cli.APP_ID
    assert FIXTURE_BUNDLE_ID == identity()["fixture_bundle_id"]


def test_plists_are_templates_filled_from_the_config():
    for name, key in (("Rashy-Info.plist", "RASHY_BUNDLE_ID"), ("FixtureApp-Info.plist", "RASHY_FIXTURE_BUNDLE_ID")):
        plist = plistlib.loads((ROOT / "app" / "Resources" / name).read_bytes())
        assert plist["CFBundleIdentifier"] == f"$({key})"
    bundle = (ROOT / "app" / "scripts" / "bundle.sh").read_text(encoding="utf-8")
    assert "plutil -extract bundle_id raw -o - ../identity.json" in bundle
    assert "plutil -replace CFBundleIdentifier" in bundle


def test_no_source_hardcodes_the_bundle_identifier():
    generated = {
        ROOT / "src" / "rashy" / "identity.py",
        ROOT / "app" / "Sources" / "RashyCore" / "Identity.swift",
        ROOT / "clients" / "linux" / "src" / "identity.rs",
    }
    allowed = generated | {ROOT / "tests" / "test_identity.py", ROOT / "identity.json"}
    offenders = []
    for folder in ("app", "src", "clients/linux/src", "tests"):
        for path in (ROOT / folder).rglob("*"):
            if not path.is_file() or path in allowed:
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            if "ai.rashy.app" in text:
                offenders.append(str(path.relative_to(ROOT)))
    assert offenders == [], offenders


def test_provider_user_agent_follows_the_package_version():
    assert _http.USER_AGENT == f"rashy/{rashy.__version__}"
