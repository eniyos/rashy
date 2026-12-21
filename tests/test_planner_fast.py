"""Planner per-turn overhead: a fresh task's first planner turn must not wait
for a focus report when no line has moved focus yet; after a focus-moving
line (in this task or an earlier one on the session) the wait is kept."""

from __future__ import annotations

import asyncio
import time

from rashy.server import dispatch as dispatch_mod
from rashy.server.dispatch import SessionBrain


class _Session:
    state_t = time.monotonic()
    state: dict = {}
    serial = 0
    focus_moved_serial = 0


class _Exec:
    def __init__(self, s):
        self.s = s
        self.killswitch = None


class _Brain:
    def __init__(self, s):
        self.cfg = type("C", (), {"dry_run": False})()
        self._focus = None
        self._focus_moved_turn = 0
        self._focus_moved_t = 0.0
        self.executor = _Exec(s)

    def _stopping(self):
        return False

    def client_focus(self):
        return None


def test_first_planner_turn_in_a_fresh_session_does_not_wait_for_a_focus_report(monkeypatch):
    monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_WAIT_S", 2.0)
    b = _Brain(_Session())
    started = time.monotonic()
    asyncio.run(SessionBrain._fresh_focus(b, 1))
    assert time.monotonic() - started < 0.2


def test_first_planner_turn_after_an_earlier_focus_move_still_waits(monkeypatch):
    monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_WAIT_S", 0.15)
    s = _Session()
    s.focus_moved_t = time.monotonic()
    b = _Brain(s)
    started = time.monotonic()
    asyncio.run(SessionBrain._fresh_focus(b, 1))
    assert time.monotonic() - started >= 0.1


def test_turn_after_a_focus_moving_line_still_waits(monkeypatch):
    monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_WAIT_S", 0.15)
    s = _Session()
    s.focus_moved_t = time.monotonic()
    b = _Brain(s)
    b._focus_moved_turn = 1
    b._focus_moved_t = time.monotonic()
    started = time.monotonic()
    asyncio.run(SessionBrain._fresh_focus(b, 2))
    assert time.monotonic() - started >= 0.1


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
