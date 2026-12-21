"""Planner per-turn overhead: a turn never blocks waiting for a client report.

The Mac client reads AX focus after the last command result and publishes
client.state at once (ClientSession.finish -> startFocusRead -> publishState);
the brain trusts any report whose after_cmd covers the last focus move and
starts the next turn right away, like Freefall. These tests pin that: with no
report at all, the turn after a click or a named open still starts at once.
"""

from __future__ import annotations

import asyncio
import time

import pytest

from brain_host import as_brain_host
from test_planner_playback import session_flow


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


def test_turn_after_a_click_does_not_wait_for_a_focus_report(monkeypatch):
    script = ["click 40 20\n", "wait 50\n", 'done "Clicked the search box"\n']
    started = time.monotonic()
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            task="Click the search box on the YouTube page",
            focus_after={},  # the client never reports focus
        )
    )
    elapsed = time.monotonic() - started
    assert flow.lines == ["click 40 20", "wait 50", 'done "Clicked the search box"']
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 3
    # The old blocking wait held this flow 2.0 s before its second turn.
    assert elapsed < 0.8, elapsed


def test_turn_after_a_named_open_does_not_wait_for_a_front_report(monkeypatch):
    script = ['open "https://www.youtube.com" in brave\n', "wait 50\n", 'done "Opened YouTube in Brave"\n']
    started = time.monotonic()
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            task="Open YouTube in Brave, then wait briefly and report that it is loaded",
            focus_after={},  # the client never reports a new front app
        )
    )
    elapsed = time.monotonic() - started
    assert flow.lines == ['open "https://www.youtube.com" in brave', "wait 50", 'done "Opened YouTube in Brave"']
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 3
    # The old blocking wait held this flow 1.0 s before its second turn.
    assert elapsed < 0.7, elapsed


def test_planner_prompt_stays_under_10000_chars():
    # Wave 10's 6,000-char cap was set before the user's operating manual was
    # encoded as planner doctrine (RASH-55, ~4.6k chars of playbook + safety
    # rules); the Wave 13 integration agreed hard cap for the default prompt
    # is 10,000 chars. Optional capability notes (elements, pointer,
    # open_browser, draw_visible) are appended only for clients that use them
    # and stay under a 12,000-char ceiling.
    from rashy.brain.prompt import system_prompt

    for platform in ("macos", "windows", "linux"):
        prompt = system_prompt(platform=platform, app_client=True)
        assert len(prompt) <= 10_000, (platform, len(prompt))
    for platform in ("macos", "windows", "linux"):
        prompt = system_prompt(platform=platform, app_client=True, open_browser=True, draw_visible=True)
        assert len(prompt) <= 12_000, (platform, len(prompt))
    assert len(system_prompt(platform="macos", app_client=True)) <= 10_000


def test_context_keeps_only_recent_confirmed_feedback_and_transcript():
    from rashy.brain.prompt import build_context
    from rashy.types import Frame

    ctx = build_context(
        task="t",
        frame=Frame(b"", 128, 96, 0.0),
        turn=4,
        max_turns=6,
        held="none",
        confirmed=[f"cmd {i}" for i in range(1, 10)],
        feedback=[f"fb {i}" for i in range(1, 6)],
        transcript=[f"turn {i}" for i in range(1, 7)],
    )
    assert "cmd 3" not in ctx and "cmd 4" in ctx and "cmd 9" in ctx
    assert "fb 2" not in ctx and "fb 3" in ctx and "fb 5" in ctx
    assert "turn 3" not in ctx and "turn 4" in ctx and "turn 6" in ctx
