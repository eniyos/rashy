"""Pytest wrapper around scripts/e2e/voice_matrix.py (headless, offline).

Every case runs the real brain pieces on loopback with a scripted planner and
the simulated Mac client (scripts/e2e/headless_mac.py). Known defects on the
current base are marked xfail with the defect id from
handoffs/voice-e2e/defects-wave-1.md; once a defect is fixed its case starts
passing and this test fails until the entry is removed from KNOWN_DEFECTS.

Wave 2 gate: `.venv/bin/python scripts/e2e/voice_matrix.py --strict`
(fails on any case that does not meet its expected outcome).
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[2]
for _p in (str(REPO / "scripts" / "e2e"), str(REPO / "tests")):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from brain_host import as_brain_host  # noqa: E402
from voice_cases import CASES, LIVE_CASES, REQUIRED_UTTERANCES  # noqa: E402
from voice_matrix import detect_default_browser, run_case  # noqa: E402


@pytest.fixture(autouse=True)
def _macos_brain(monkeypatch):
    """The matrix always opens a macOS session; tell tests/conftest.py's OS pin."""
    as_brain_host(monkeypatch, "macos")

# Defects found on base d4f00ac (see handoffs/voice-e2e/defects-wave-1.md).
# id -> (defect, short reason). Remove an entry when its case passes.
KNOWN_DEFECTS = {
    "open-apple-music-instant": ("V2", "'Apple Music' does not resolve to Music.app; open_not_found"),
    "open-music-instant": ("V3", "'Music' opens the ~/Music folder in Finder before Music.app"),
    "open-youtube-play-tamil-background": (
        "V1",
        "Background mode opens YouTube behind Finder; clicks hit Finder; no search/play, false done",
    ),
    "apple-music-dock-tamil-background": (
        "V1/V2/V3",
        "Background mode: 'Apple Music' not found, 'Music' opens folder, hidden window, false done",
    ),
    "take-a-screenshot-background": (
        "V4",
        "Background mode refuses cmd+shift+3 with a vague 'press failed: the app could not complete the action'",
    ),
    "open-notes-using-spotlight": (
        "V5",
        "instant grammar sends open \"Notes using Spotlight\" instead of the planner",
    ),
}


@pytest.fixture(scope="module")
def default_browser() -> str:
    return detect_default_browser()


@pytest.mark.parametrize("case", CASES, ids=[c.id for c in CASES])
def test_voice_case_meets_expected_outcome(case, default_browser):
    result = run_case(case, default_browser=default_browser)
    why = result["failure"]
    if result["status"] == "PASS":
        if case.id in KNOWN_DEFECTS:
            defect, reason = KNOWN_DEFECTS[case.id]
            pytest.fail(
                f"{case.id} now passes; remove it from KNOWN_DEFECTS ({defect}: {reason}) "
                "and update defects-wave-1.md"
            )
        assert why == ""
        return
    assert why, f"{case.id} failed without a reason"
    if case.id in KNOWN_DEFECTS:
        defect, reason = KNOWN_DEFECTS[case.id]
        pytest.xfail(f"{defect}: {why} [{reason}]")
    pytest.fail(f"new failure in {case.id}: {why}")


def test_required_utterances_are_covered():
    texts = [c.utterance.lower() for c in CASES + LIVE_CASES]
    missing = [u for u in REQUIRED_UTTERANCES if not any(u.lower() in t for t in texts)]
    assert not missing, f"required utterances missing from the matrix: {missing}"


def test_cases_are_well_formed():
    ids = [c.id for c in CASES]
    assert len(ids) == len(set(ids))
    for c in CASES:
        assert c.expected and c.reason, c.id
        assert c.mode in ("background", "drive"), c.id
        assert c.lane == "headless"
    assert {c.mode for c in CASES} == {"background", "drive"}


def test_live_probe_caps_keep_calls_small():
    assert sum(c.max_turns for c in LIVE_CASES) <= 10


def test_instant_case_is_deterministic(default_browser):
    case = next(c for c in CASES if c.id == "open-notes")
    a = run_case(case, default_browser=default_browser)
    b = run_case(case, default_browser=default_browser)
    assert a["status"] == b["status"] == "PASS"
    assert a["mac"]["lines"] == b["mac"]["lines"]
    assert a["outcome"]["state"] == b["outcome"]["state"] == "done"
