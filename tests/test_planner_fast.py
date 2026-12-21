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
