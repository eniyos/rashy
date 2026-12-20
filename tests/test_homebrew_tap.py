"""Homebrew cask fill and the tap update workflow.

The tap (eniyos/homebrew-rashy) must only ever receive a notarized release, and
the cask must carry the Gatekeeper caveat only while the DMG is not notarized.
"""

from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("fill_cask", ROOT / "scripts" / "ci" / "fill_cask.py")
fill_cask = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fill_cask)

TEMPLATE = ROOT / "packaging" / "homebrew" / "rashy.rb"
TAP_WORKFLOW = ROOT / ".github" / "workflows" / "homebrew-tap.yml"
RELEASE_WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"

CAVEAT = "Rashy is not notarized yet"


def test_version_from_tag():
    assert fill_cask.version_from_tag("v1.2.3") == "1.2.3"
    assert fill_cask.version_from_tag("v0.3.1-rc.1") == "0.3.1-rc.1"
    for bad in ("1.2.3", "release-1.2.3", "v1.2", "v1.2.3/../x", ""):
        with pytest.raises(SystemExit):
            fill_cask.version_from_tag(bad)


def test_unnotarized_fill_keeps_the_caveat_without_markers():
    out = fill_cask.fill(TEMPLATE.read_text(), "0.3.0", "ab" * 32)
    assert CAVEAT in out
    assert fill_cask.bundle_id() + ".plist" in out
    assert "__UNNOTARIZED_CAVEAT" not in out
    assert "__BUNDLE_ID__" not in out
    assert 'version "0.3.0"' in out and f'sha256 "{"ab" * 32}"' in out


def test_notarized_fill_drops_the_caveat():
    out = fill_cask.fill(TEMPLATE.read_text(), "0.4.0", "cd" * 32, notarized=True)
    assert CAVEAT not in out
    assert "caveats" not in out
    assert "__UNNOTARIZED_CAVEAT" not in out
    assert "__BUNDLE_ID__" not in out
    assert 'version "0.4.0"' in out and f'sha256 "{"cd" * 32}"' in out


def test_notarized_fill_refuses_a_template_without_the_caveat_block():
    cask = 'cask "rashy" do\n  version "0.0.0"\n  sha256 "' + "0" * 64 + '"\nend\n'
    with pytest.raises(SystemExit):
        fill_cask.fill(cask, "1.2.3", "ab" * 32, notarized=True)
    assert 'version "1.2.3"' in fill_cask.fill(cask, "1.2.3", "ab" * 32)


def test_a_stray_caveat_marker_fails():
    text = TEMPLATE.read_text().replace("# __UNNOTARIZED_CAVEAT_END__\n", "")
    with pytest.raises(SystemExit):
        fill_cask.fill(text, "1.2.3", "ab" * 32)


def test_tap_workflow_runs_on_published_releases_only():
    text = TAP_WORKFLOW.read_text()
    assert "release:" in text
    assert "types: [published]" in text
    assert "draft" in text and "prerelease" in text


def test_tap_workflow_fails_closed_on_unnotarized_builds():
    text = TAP_WORKFLOW.read_text()
    for check in (
        "codesign --verify --strict --deep",
        "codesign -dv --verbose=4",
        "Authority=Developer ID Application",
        "flags=.*runtime",
        "spctl --assess --type execute",
        "xcrun stapler validate",
        "spctl --assess --type open",
        "SHA256SUMS",
    ):
        assert check in text, check


def test_tap_workflow_uses_the_notarized_cask_and_the_tap_token():
    text = TAP_WORKFLOW.read_text()
    assert "scripts/ci/fill_cask.py" in text and "--notarized" in text
    assert "repository: eniyos/homebrew-rashy" in text
    assert "secrets.HOMEBREW_TAP_TOKEN" in text
    assert "persist-credentials: false" in text
    assert "ruby -c" in text


def test_tap_workflow_never_puts_the_token_in_a_url_or_echoes_it():
    text = TAP_WORKFLOW.read_text()
    assert "x-access-token" not in text
    assert "secrets.HOMEBREW_TAP_TOKEN" in text
    # The token is checked via env, never pasted into a run script.
    assert "${{ secrets.HOMEBREW_TAP_TOKEN }}" in text
    for line in text.splitlines():
        if "HOMEBREW_TAP_TOKEN" in line and "secrets." in line:
            key = line.strip().split(":", 1)[0]
            assert key in ("TOKEN", "GH_TOKEN", "token"), line


def test_release_workflow_picks_the_caveat_from_the_notarized_output():
    text = RELEASE_WORKFLOW.read_text()
    assert "notarized: ${{ steps.mode.outputs.notarized }}" in text
    assert "NOTARIZED: ${{ needs.dmg.outputs.notarized }}" in text
    assert "--notarized" in text and '"$NOTARIZED" = "true"' in text
    assert "xcrun stapler validate dist/Rashy.dmg" in text
