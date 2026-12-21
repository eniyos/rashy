"""Pytest wrapper around scripts/e2e/voice_matrix.py (headless, offline).

Every case runs the real brain pieces on loopback with a scripted planner and
the simulated Mac client (scripts/e2e/headless_mac.py), which models the merged
Wave-1 product behaviour: Background `open` stays non-activating, coordinate
pointer actions on a hidden app refuse `background_app_hidden` (raw pointer
input in Background refuses `background_pointer`), Background screenshot chords
are refused by the planner with Drive guidance, and the false-done guard ends
`unverified`/stopped with a clear reason after a refused action. Every
Wave-1 defect is fixed, so KNOWN_DEFECTS is empty: any failing case fails the
test unless a real-world limitation is documented as an explicit xfail.

Wave 2 gate: `.venv/bin/python scripts/e2e/voice_matrix.py --strict`
(fails on any case that does not meet its expected outcome).
"""

from __future__ import annotations

import sys
from pathlib import Path
from urllib.parse import urlsplit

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


# Defects found on base d4f00ac (see handoffs/voice-e2e/defects-wave-1.md)
# were fixed by the Wave-1 seams integrated on fix/voice-reliability:
# V1 honest Background refusals + false-done guard, V2 Apple Music alias,
# V3 app-before-folder, V4 Background screenshot refusal with Drive guidance,
# V5 instant Spotlight phrasing, V6 wake-phrase strip, V7 ax_focus reports.
# id -> (defect, short reason). Add an entry only for a documented defect.
KNOWN_DEFECTS: dict[str, tuple[str, str]] = {}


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
                f"{case.id} now passes; remove it from KNOWN_DEFECTS ({defect}: {reason}) and update defects-wave-1.md"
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


def test_headless_mac_matches_merged_open_rules():
    """The simulated client mirrors the merged ApplicationNames/OpenTarget:
    Apple Music resolves to Music.app, apps win over same-named folders, and
    explicit folder names stay folders."""
    from headless_mac import HeadlessMac

    for name in ("Apple Music", "Music", "Music.app", "com.apple.Music"):
        mac = HeadlessMac(front="Finder", mode="background")
        ok, err, observed = mac.run(f'open "{name}"')
        assert ok and err is None, (name, err)
        assert mac.opens == ["Music"], (name, mac.opens)
        assert "Music" in mac.running and mac.front == "Finder"
        assert mac.key_target == "Music"
        assert observed.get("frontmost") == "false", (name, observed)
    for name in ("Music folder", "music folder", "Downloads folder", "~/Music"):
        mac = HeadlessMac(front="Finder", mode="background")
        ok, err, observed = mac.run(f'open "{name}"')
        assert ok and err is None, (name, err)
        assert mac.opens == ["folder:Music" if "music" in name.lower() else "folder:Downloads"], (name, mac.opens)
        assert observed.get("via") == "workspace" and observed.get("open") == "folder"
    mac = HeadlessMac(front="Finder", mode="drive")
    ok, err, observed = mac.run('open "Apple Music"')
    assert ok and mac.opens == ["Music"] and mac.front == "Music" and mac.running >= {"Music", "Finder"}
    assert observed.get("frontmost") == "true" and observed.get("opened_app") == "Music"


def test_headless_mac_refuses_background_pointer_actions_honestly():
    """Merged Executor behaviour: a Background-opened hidden app refuses
    coordinate pointer actions with background_app_hidden; raw pointer input in
    Background refuses background_pointer; nothing is sent or recorded."""
    from headless_mac import BACKGROUND_APP_HIDDEN, HeadlessMac

    mac = HeadlessMac(front="Finder", mode="background")
    assert mac.run('open "https://www.youtube.com"')[0]
    assert mac.front == "Finder" and mac.key_target == "Brave Browser"
    for line in ("click 580 138", "double 580 138", "scroll 580 138 0 200", "drag 10 10 10 20"):
        ok, err, observed = mac.run(line)
        assert not ok and err == BACKGROUND_APP_HIDDEN, (line, err)
        assert observed["via"] == "none"
    assert mac.clicks == [] and mac.scrolls == []
    assert [code for _, code in mac.refused_cmds] == ["background_app_hidden"] * 4

    front = HeadlessMac(front="Safari", mode="background", running=("Safari",), start_url="https://example.com/article")
    for line in ("click 700 420", "scroll 700 420 0 360"):
        ok, err, observed = front.run(line)
        assert not ok and err.startswith("background_pointer:") and "Drive mode" in err, (line, err)
        assert observed["via"] == "none"
    assert front.clicks == [] and front.scrolls == []
    assert [code for _, code in front.refused_cmds] == ["background_pointer", "background_pointer"]


def test_headless_mac_drive_pointer_actions_land_and_ax_focus_is_reported():
    """Drive mode posts pointer events at the point; a focused search box is
    reported through ax_focus (V7) so the safety gate knows what typing and
    Return land on."""
    from headless_mac import HeadlessMac

    mac = HeadlessMac(
        front="Brave Browser",
        mode="drive",
        running=("Brave Browser",),
        start_url="https://www.youtube.com",
    )
    assert mac.ax_focus() is None
    assert mac.run("click 580 138")[0]
    assert mac.ax_focus() == {"role": "AXSearchField", "title": "Search"}
    assert mac.run('type "Tamil songs"')[0]
    assert mac.tabs["Brave Browser"][-1].search_buf == "Tamil songs"
    assert mac.run("press return")[0]
    assert ("youtube", "Tamil songs") in mac.searches

    page = HeadlessMac(front="Safari", mode="drive", running=("Safari",), start_url="https://example.com/article")
    assert page.run("click 700 420")[0]
    assert page.run("scroll 700 420 0 360")[0]
    assert page.clicks == [("Safari", 700, 420)]
    assert page.tabs["Safari"][-1].scroll_y == 360


@pytest.mark.parametrize("browser", ["Safari", "Brave Browser"])
def test_background_youtube_cases_follow_the_platform_default_browser(browser):
    """Regression: clean macOS CI runners default to Safari. The Background
    YouTube cases must judge the hidden-open app against the session's default
    browser, not a hardcoded Brave Browser."""
    for cid in (
        "open-youtube",
        "open-youtube-play-tamil-background",
        "open-youtube-play-tamil-background-false-done",
    ):
        case = next(c for c in CASES if c.id == cid)
        result = run_case(case, default_browser=browser)
        assert result["status"] == "PASS", (cid, browser, result["failure"])
        hit = next(
            (
                app
                for app, url in result["mac"]["navigations"]
                if (urlsplit(url).hostname or "").lower() == "www.youtube.com"
            ),
            None,
        )
        assert hit == browser, (cid, hit, result["mac"]["navigations"])


def test_instant_case_is_deterministic(default_browser):
    case = next(c for c in CASES if c.id == "open-notes")
    a = run_case(case, default_browser=default_browser)
    b = run_case(case, default_browser=default_browser)
    assert a["status"] == b["status"] == "PASS"
    assert a["mac"]["lines"] == b["mac"]["lines"]
    assert a["outcome"]["state"] == b["outcome"]["state"] == "done"


def test_headless_mac_media_keys_drive_music_state():
    """Wave 12: `media pause|playpause|next|previous` is a system transport
    key; the simulated Mac pauses/resumes/skips the playing track and refuses
    unknown actions."""
    from headless_mac import HeadlessMac

    mac = HeadlessMac(front="Music", mode="drive", running=("Music",))
    mac.music.results = ["Song 1", "Song 2", "Song 3"]
    mac.music.playing = "Song 1"
    ok, err, observed = mac.run("media pause")
    assert ok and err is None and observed == {"via": "media", "media": "pause"}
    assert mac.music.paused == "Song 1" and mac.music.playing == ""
    assert mac.run("media playpause")[0] and mac.music.playing == "Song 1" and mac.music.paused == ""
    assert mac.run("media next")[0] and mac.music.playing == "Song 2"
    assert mac.run("media previous")[0] and mac.music.playing == "Song 1"
    ok, err, _ = mac.run("media jump")
    assert not ok and "media needs" in err
    assert mac.media_keys == ["pause", "playpause", "next", "previous"]


def test_headless_mac_reopening_a_closed_tab_and_scheme_routing():
    """Wave 12: messaging links route to their handler, bad schemes are
    refused, and cmd+w / cmd+shift+t move a tab on and off the closed stack."""
    from headless_mac import HeadlessMac

    mac = HeadlessMac(
        front="Safari", mode="background", running=("Safari",), start_url="https://example.com/a", start_tabs=2
    )
    # Keys go to the browser in front until another app is opened.
    assert len(mac.tabs["Safari"]) == 2
    assert mac.run("press cmd+w")[0] and len(mac.tabs["Safari"]) == 1
    assert mac.run("press cmd+shift+t")[0] and len(mac.tabs["Safari"]) == 2
    assert mac.run('open "https://wa.me/919876543210?text=hi+there"')[0]
    assert ("Brave Browser", "https://wa.me/919876543210?text=hi+there") in mac.navigations
    for line, url, handler in [
        ('open "tg://resolve?domain=durov"', "tg://resolve?domain=durov", "Telegram"),
        ('open "imessage://+15551234567"', "imessage://+15551234567", "Messages"),
        ('open "sms:+15551234567"', "sms:+15551234567", "Messages"),
        ('open "mailto:a@example.com?subject=Hi"', "mailto:a@example.com?subject=Hi", "Mail"),
    ]:
        ok, err, observed = mac.run(line)
        assert ok and err is None, (line, err)
        assert f"url:{url}" in mac.opens and mac.key_target == handler
        assert observed["open"] == ("draft" if url.startswith("mailto:") else "url")
    for bad in (
        'open "tg://resolve?domain=abc"',
        'open "sms:12345"',
        'open "imessage://bad address"',
        'open "javascript:alert(1)"',
    ):
        ok, err, _ = mac.run(bad)
        assert not ok and err in ("open_invalid_url", "open_scheme_refused"), (bad, err)


def test_headless_mac_open_running_app_in_drive_does_not_relaunch():
    """Wave 12: a Drive open of a running app brings it to the front and does
    not count as a launch; opening a stopped app does."""
    from headless_mac import HeadlessMac

    running = HeadlessMac(front="Finder", mode="drive", running=("Notes",))
    ok, err, observed = running.run('open "Notes"')
    assert ok and err is None and running.front == "Notes"
    assert running.launched == [] and running.opens == ["Notes"] and observed.get("frontmost") == "true"
    stopped = HeadlessMac(front="Finder", mode="drive")
    assert stopped.run('open "Notes"')[0]
    assert stopped.launched == ["Notes"] and stopped.front == "Notes"
