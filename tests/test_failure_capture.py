"""Failure capture (user playbook 2026-12-21): compact, privacy-safe local
records with a fixed cause class, bounded in the task database."""

import asyncio
import json

import pytest

from rashy.brain.failures import CAUSES, MAX_FAILURES, FailureStore, classify_cause
from rashy.decide.fake import FakeDecider
from rashy.tasks import TaskStore
from test_brain import _live


def test_cause_classes_are_the_playbook_fixed_list():
    assert set(CAUSES) == {
        "WRONG_TARGET",
        "STALE_SCREENSHOT",
        "SCALE_MISMATCH",
        "FOCUS_LOST",
        "NOT_LOADED",
        "WRONG_RECIPIENT",
        "AMBIGUOUS_INPUT",
        "POPUP_BLOCKED",
        "LOOP",
    }


@pytest.mark.parametrize(
    "kwargs, cause",
    [
        (dict(status="stuck", error="click 10 10 (error: stale_target)", last_verb="click"), "STALE_SCREENSHOT"),
        (dict(status="unverified", signals="The screenshot was captured before your last action"), "STALE_SCREENSHOT"),
        (dict(status="stuck", error="skipped a third attempt at the same actions: click 1 1"), "LOOP"),
        (dict(status="stuck", error="open was skipped: you already opened that link"), "LOOP"),
        (dict(status="max_turns", error="", action_ran=True), "LOOP"),
        (dict(status="error", error="target app is not in front; nothing was typed"), "FOCUS_LOST"),
        (dict(status="error", error="the focused element is unknown"), "FOCUS_LOST"),
        (dict(status="stopped", error="The user interrupted; re-check the screen"), "FOCUS_LOST"),
        (dict(status="stopped", error="press did not run: confirmation was not granted"), "POPUP_BLOCKED"),
        (dict(status="error", signals="a dialog is blocking the window"), "POPUP_BLOCKED"),
        (dict(status="error", error="scale mismatch: point outside the screenshot"), "SCALE_MISMATCH"),
        (dict(status="error", error='No visible screen change yet after open "YouTube"'), "NOT_LOADED"),
        (dict(status="error", error="the page is still loading"), "NOT_LOADED"),
        (dict(status="timeout", error="", action_ran=True), "NOT_LOADED"),
        (
            dict(status="stuck", signals="No visible screen change after click 746 519", last_verb="click"),
            "WRONG_TARGET",
        ),
        (dict(status="stuck", error="click 9 9 failed: something", last_verb="click", action_ran=True), "WRONG_TARGET"),
        (dict(status="error", error="wrong recipient: chat header shows Alice"), "WRONG_RECIPIENT"),
        (dict(status="error", error="no valid command lines", action_ran=False), "AMBIGUOUS_INPUT"),
        (dict(status="unverified", error="model said done but no action was run", action_ran=False), "AMBIGUOUS_INPUT"),
    ],
)
def test_classify_cause_maps_signals(kwargs, cause):
    assert classify_cause(**kwargs) == cause


def test_failure_store_redacts_secrets_and_bounds_size():
    store = TaskStore(":memory:")
    fs = FailureStore(store)
    fake_key = "-".join(["sk", "test", "0123456789abcdef"])
    rid = fs.record(
        {
            "task_id": 7,
            "task": "send the report",
            "app": "Messages",
            "action": "press return",
            "rung": "keyboard",
            "expected": f"sent with key {fake_key}",
            "actual": f"error with {fake_key} while sending",
            "cause": "POPUP_BLOCKED",
        }
    )
    row = fs.recent(1)[0]
    assert row["id"] == rid and row["cause"] == "POPUP_BLOCKED" and row["task_id"] == 7
    assert row["app"] == "Messages" and row["action"] == "press return" and row["rung"] == "keyboard"
    assert fake_key not in json.dumps(row) and "[redacted]" in row["actual"]
    for i in range(MAX_FAILURES + 10):
        fs.record({"task_id": i, "task": "t", "cause": "WRONG_TARGET"})
    assert fs.count() == MAX_FAILURES
    assert fs.recent(1)[0]["task_id"] == MAX_FAILURES + 9
    assert fs.recent(500)[0]["task_id"] == MAX_FAILURES + 9 and len(fs.recent(500)) == MAX_FAILURES


def test_failure_store_rejects_unknown_cause():
    fs = FailureStore(TaskStore(":memory:"))
    with pytest.raises(ValueError):
        fs.record({"cause": "SOMETHING_ELSE"})


def test_stuck_loop_captures_one_compact_failure_record():
    brain, _, backend, _ = _live(["click 746 519\n"] * 5, max_turns=10)
    brain.frontmost_app = lambda: "Safari"
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "stuck"
    rows = FailureStore(brain.tasks).recent()
    assert len(rows) == 1
    row = rows[0]
    assert row["task"] == "open the video"
    assert row["task_id"] is not None
    assert row["app"] == "Safari"
    assert row["action"] == "click 746 519" and row["rung"] == "vision/coords"
    assert row["expected"] == "task completed as asked"
    assert "third attempt" in row["actual"]
    assert row["cause"] == "LOOP"
    assert "screenshot" not in row  # never a raw screenshot


def test_typed_text_and_secrets_are_never_stored_in_failure_records_or_reports():
    phrase = "hunter2 secret phrase"
    brain, _, _, _ = _live([f'type "{phrase}"\n'] * 5, max_turns=10)
    result = asyncio.run(brain.run("type the phrase"))
    assert result.status == "stuck"
    rows = FailureStore(brain.tasks).recent()
    assert rows and rows[0]["action"] == "type [redacted]" and rows[0]["rung"] == "keyboard"
    stored = json.dumps(rows) + json.dumps(result.report)
    reports = " ".join(brain.tasks.reports())
    assert phrase not in stored and phrase not in reports
    assert "type [redacted]" in result.report["steps"][0]["action"] or "type [redacted]" in stored


def test_no_failure_record_for_a_verified_done():
    brain, _, _, _ = _live(
        ['open "https://www.youtube.com"\n', 'done "Opened YouTube"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Open YouTube"))
    assert result.status == "done" and result.verified_p == 0.95
    assert FailureStore(brain.tasks).count() == 0


def test_false_done_with_no_change_captures_wrong_target():
    brain, _, _, _ = _live(
        ["click 10 10\n", 'done "Playing Tamil songs on YouTube"\n', 'done "Playing Tamil songs on YouTube"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        max_turns=2,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Open YouTube and play Tamil songs"))
    assert result.status == "unverified"
    rows = FailureStore(brain.tasks).recent()
    assert rows and rows[0]["cause"] == "WRONG_TARGET" and rows[0]["action"] == "click 10 10"
    assert "no visible screen change" in rows[0]["actual"].lower() or "p=0.50" in rows[0]["actual"]
