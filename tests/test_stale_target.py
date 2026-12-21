"""RASH-53 (Wave 11): a task never spends its turns re-clicking into
stale_target drops.

The client already refuses a command whose target region changed since the
screenshot, and the brain recovers once with the fresh frame and a hint to
change approach. It used to recover forever: the planner repeated the same
click with a few pixels of jitter on an animating screen until max_turns
(10 turns in Drive). Now a second stale refusal on the same target, or three
in a row across targets, stops the task with an honest, specific note.
"""

from __future__ import annotations

import asyncio
from types import SimpleNamespace

from brain_host import as_brain_host
from rashy.commands import parse_line
from rashy.server.dispatch import (
    STALE_TARGET_HINT,
    STALE_TARGET_NOTES,
    STALE_TARGET_RADIUS,
    STALE_TARGET_SAME_LIMIT,
    STALE_TARGET_STREAK_LIMIT,
    same_stale_target,
    stale_target_key,
)
from test_planner_cross import of, scripted, task_flow

CLICK_STOP = "Task stopped: " + STALE_TARGET_NOTES["click"]


def stale_clicks(line):
    return dict(ok=False, error="stale_target") if line.startswith(("click", "double")) else None


def test_same_target_stale_drops_stop_after_two_turns(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    # yt4 in live pass 5: five clicks on the same search box, 1-15 px apart,
    # every one refused stale_target, until max_turns.
    seen = scripted(
        monkeypatch,
        [
            ["click 60 40"],
            ["click 64 43"],  # same target: 5 px jitter is within tolerance
            ["click 52 30"],  # must never run
        ],
    )
    lines, events, final = asyncio.run(task_flow("drive", "click the search box on the page", stale_clicks))
    assert lines == ["click 60 40", "click 64 43"]
    assert len(seen) == 2
    assert final["state"] == "stopped"
    assert final["notes"] == [CLICK_STOP]
    errors = of(events, "error")
    assert errors and errors[-1]["message"] == CLICK_STOP
    # After the first refusal the planner was told what happened and what to
    # try instead (element lines, keyboard, or a fresh plan), not to repeat it.
    feedback = seen[1][1]
    assert "click 60 40 did not run (stale_target)" in feedback
    assert STALE_TARGET_HINT in feedback
    assert "press #N" in feedback and "keyboard" in feedback


def test_stale_drops_at_different_targets_stop_on_the_third(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(
        monkeypatch,
        [
            ["click 20 20"],
            ["click 100 20"],  # different target: one more chance
            ["click 60 80"],  # third in a row with no action succeeding: stop
            ['done "never"'],
        ],
    )
    lines, events, final = asyncio.run(task_flow("drive", "click the buttons on the page", stale_clicks))
    assert lines == ["click 20 20", "click 100 20", "click 60 80"]
    assert len(seen) == 3
    assert final["state"] == "stopped"
    assert final["notes"] == [CLICK_STOP]
    assert of(events, "error")[-1]["message"] == CLICK_STOP
    # Both recoverable refusals carried the hint; nothing ran after the stop.
    assert STALE_TARGET_HINT in seen[1][1] and STALE_TARGET_HINT in seen[2][1]


def test_a_different_approach_after_one_stale_drop_finishes_the_task(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(
        monkeypatch,
        [
            ["click 40 30"],
            ['open "https://www.youtube.com" in brave'],
            ['done "Opened YouTube"'],
        ],
    )
    # "Open YouTube and play Tamil songs" is now claimed by the deterministic
    # instant lane (RASH-50/56); this planner-bound task exercises the same
    # stale-drop recovery without the instant shortcut.
    lines, events, final = asyncio.run(
        task_flow("drive", "click the search box and open the first result", stale_clicks)
    )
    assert lines == ["click 40 30", 'open "https://www.youtube.com" in brave', 'done "Opened YouTube"']
    assert len(seen) == 3
    assert final["state"] == "done"
    assert "click 40 30 did not run (stale_target)" in seen[1][1]
    assert STALE_TARGET_HINT in seen[1][1]
    assert of(events, "error") == []


def test_a_successful_action_resets_the_stale_streak(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    # The same click stales once before and once after a successful action:
    # that is not two refusals in a row on the same target, so the task goes on.
    seen = scripted(
        monkeypatch,
        [
            ["click 40 30"],
            ['open "https://www.youtube.com" in brave'],
            ["click 40 30"],
            ['open "https://example.com" in brave'],
            ['done "finished"'],
        ],
    )
    lines, events, final = asyncio.run(task_flow("drive", "click the buttons and open the pages", stale_clicks))
    assert lines == [
        "click 40 30",
        'open "https://www.youtube.com" in brave',
        "click 40 30",
        'open "https://example.com" in brave',
        'done "finished"',
    ]
    assert len(seen) == 5
    assert final["state"] == "done"
    assert of(events, "error") == []


def test_stale_target_keys_group_near_points_and_same_elements():
    frame = SimpleNamespace(meta={})
    click = parse_line("click 100 100")
    assert stale_target_key(click, frame) == ("pt", 100, 100)
    drag = parse_line("drag 10 20 500 600")
    assert stale_target_key(drag, frame) == ("pt", 10, 20)
    # wait/press have no point: they cannot be grouped by target
    assert stale_target_key(parse_line("wait 100"), frame) is None
    assert stale_target_key(parse_line("press return"), frame) is None

    class Table:
        table = "t1"

        def __init__(self, el):
            self.el = el

        def get(self, n):
            return self.el if n == 1 else None

    el = dict(role="AXButton", title="Search", x=10, y=10, w=40, h=20, enabled=True)
    press = parse_line("press #1", elements=Table(el))
    key = stale_target_key(press, frame)
    assert key == ("el", 1, "AXButton", "Search")
    # A fresh table with the same element #1 at the same name is the same
    # target; another element number is not.
    el2 = dict(el, x=500, y=500, title="Settings")
    assert stale_target_key(parse_line("press #1", elements=Table(el2)), frame) != key

    assert same_stale_target(("pt", 100, 100), ("pt", 100 + STALE_TARGET_RADIUS, 100))
    assert same_stale_target(("pt", 100, 100), ("pt", 100, 100 - STALE_TARGET_RADIUS))
    assert not same_stale_target(("pt", 100, 100), ("pt", 100 + STALE_TARGET_RADIUS + 1, 100))
    assert same_stale_target(key, stale_target_key(press, frame))
    assert not same_stale_target(("pt", 100, 100), key)
    assert not same_stale_target(None, key)
    assert not same_stale_target(("pt", 100, 100), None)
    # The limits keep the worst case well under max_turns (10 in Drive).
    assert STALE_TARGET_SAME_LIMIT == 2 and STALE_TARGET_STREAK_LIMIT == 3
