"""Final report fields (user playbook 2026-12-21): RESULT / STEPS with method
rung / EVIDENCE / UNVERIFIED-ISSUES, built from what actually ran, stored with
the task and exposed as text."""

import asyncio
import json

import pytest

from rashy.brain.report import (
    RUNG_ACCESS,
    RUNG_CLI,
    RUNG_COORDS,
    RUNG_KEYBOARD,
    action_label,
    build_report,
    format_report,
    rung_of,
    steps_from_timings,
)
from rashy.commands import parse_line
from rashy.decide.fake import FakeDecider
from rashy.elements import parse_table
from test_brain import _live, make

W, H = 128, 96


def el(n, role, title=None, x=0, y=0, w=40, h=12):
    d = dict(n=n, role=role, x=x, y=y, w=w, h=h)
    if title is not None:
        d["title"] = title
    return d


TABLE = parse_table(
    dict(
        table="t1",
        frame_seq=17,
        frame=[W, H],
        elements=[el(1, "AXTextField", "Search"), el(2, "AXButton", "Open")],
    )
)


@pytest.mark.parametrize(
    "line, rung",
    [
        ('open "https://www.example.com"', RUNG_CLI),
        ('open "Notes"', RUNG_CLI),
        ("press return", RUNG_KEYBOARD),
        ('type "hello"', RUNG_KEYBOARD),
        ("hold shift", RUNG_KEYBOARD),
        ("press #2", RUNG_ACCESS),
        ('type #1 "hello"', RUNG_ACCESS),
        ("click #2", RUNG_ACCESS),
        ("focus #1", RUNG_ACCESS),
        ("click 10 20", RUNG_COORDS),
        ("double 10 20", RUNG_COORDS),
        ("scroll 640 400 0 300", RUNG_COORDS),
        ("drag 1 2 3 4", RUNG_COORDS),
    ],
)
def test_rung_of_maps_commands_to_the_action_ladder(line, rung):
    cmd = parse_line(line, elements=TABLE)
    assert rung_of(cmd) == rung
    assert rung_of(cmd.verb) == rung


def test_action_label_redacts_typed_text_and_url_queries():
    assert action_label(parse_line('type "private words here"')) == "type [redacted]"
    assert action_label(parse_line('type #1 "private words"', elements=TABLE)) == "type [redacted]"
    label = action_label(parse_line('open "https://www.youtube.com/results?search_query=medical+terms"'))
    assert label == "open www.youtube.com/results?…" and "medical" not in label
    assert action_label(parse_line('open "mailto:bob@example.com?body=secret"')) == "open mailto draft"
    assert action_label(parse_line("click 614 118")) == "click 614 118"
    assert action_label(parse_line("press #2", elements=TABLE)) == "press #2 (AXButton)"
    assert action_label(parse_line('point "click Bob\'s message"')) == "point"


def test_report_for_verified_done_has_all_four_fields_and_is_stored():
    brain, provider, _, _ = _live(
        ['open "https://www.youtube.com/results?search_query=tamil+songs"\n', 'done "Opened YouTube results"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        early_done_threshold=None,
    )
    brain.frontmost_app = lambda: "Brave"
    result = asyncio.run(brain.run("search YouTube for Tamil songs"))
    assert result.status == "done"
    rep = result.report
    assert rep["result"] == "Opened YouTube results"
    assert rep["steps"] == [{"action": "open www.youtube.com/results?…", "rung": "CLI/URI", "ok": True}]
    assert any("step_done p=0.95" in e for e in rep["evidence"])
    assert any("Brave" in e for e in rep["evidence"])
    assert rep["unverified"] == []
    assert rep["status"] == "done" and rep["turns"] == 2 and rep["verified_p"] == 0.95
    text = result.report_text()
    lines = text.splitlines()
    assert lines[0].startswith("RESULT: ") and lines[1].startswith("STEPS: ")
    assert lines[2].startswith("EVIDENCE: ") and lines[3].startswith("UNVERIFIED / ISSUES: ")
    assert "CLI/URI" in lines[1] and "none" in lines[3]
    # Stored with the task, plus a compact human-readable history line.
    stored = brain.tasks.reports()
    assert stored and json.loads(stored[0]) == rep
    task_id = brain.tasks.active().id
    assert brain.tasks.reports(task_id)
    hist = brain.tasks.db.execute("SELECT kind, text FROM history WHERE kind='task_report'").fetchall()
    assert hist and hist[0][1].startswith("RESULT: Opened YouTube results")


def test_report_for_stuck_task_has_evidence_and_unverified_reason():
    brain, _, backend, _ = _live(["click 746 519\n"] * 5, max_turns=10)
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "stuck"
    rep = result.report
    assert rep["result"].startswith("not finished (stuck):")
    assert "third attempt" in rep["result"]
    assert [s["action"] for s in rep["steps"]] == ["click 746 519"] * 3
    assert [s["ok"] for s in rep["steps"]] == [True, True, False]
    assert rep["steps"][-1].get("blocked") is True
    assert any("2 action(s) ran" in e for e in rep["evidence"])
    assert any("failed or were blocked" in e for e in rep["evidence"])
    assert rep["unverified"] and "third attempt" in rep["unverified"][0]
    text = format_report(rep)
    assert "UNVERIFIED / ISSUES: skipped a third attempt" in text
    assert "click 746 519 [vision/coords]" in text


def test_report_for_unverified_task_keeps_the_claim_and_reason():
    brain, _, _, _ = _live(
        ["click 10 10\n", 'done "Playing Tamil songs on YouTube"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.2}),
        max_turns=3,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Open YouTube and play Tamil songs"))
    assert result.status == "unverified"
    assert "not finished (unverified)" in result.report["result"]
    assert any("step_done p=0.20" in e for e in result.report["evidence"])
    assert result.report["unverified"]


def test_dry_run_done_report_marks_commands_as_not_executed():
    brain, provider, backend, _ = make(
        ['open "https://www.example.com/a?q=secret"\ntype "private words"\nclick 30 30\ndone "did it"\n'],
        verify_done=False,
    )
    result = asyncio.run(brain.run("do the thing"))
    assert result.status == "done"
    rep = result.report
    assert [(s["rung"], s["ok"]) for s in rep["steps"]] == [
        ("CLI/URI", True),
        ("keyboard", True),
        ("vision/coords", True),
    ]
    assert all("private" not in s["action"] and "secret" not in s["action"] for s in rep["steps"])
    assert any("dry-run" in issue for issue in rep["unverified"])
    assert "private words" not in json.dumps(rep) and "secret" not in json.dumps(rep)


def test_asked_task_report_names_the_question():
    brain, _, _, _ = make(['say "Which account should I use?"\n'], max_turns=2)
    result = asyncio.run(brain.run("send the invoice"))
    assert result.status == "asked"
    assert result.report["result"].startswith("asked the user:")
    assert result.report["unverified"] and "waiting for the user" in result.report["unverified"][0]


def test_build_report_handles_missing_steps_and_errors():
    rep = build_report(
        status="error",
        summary="",
        error="Task failed: boom",
        verified_p=None,
        timings=[],
        turns=0,
        dry_run=False,
    )
    assert rep["steps"] == [] and rep["result"].startswith("not finished (error)")
    assert "no mutating action ran" in rep["evidence"]
    assert rep["unverified"] == ["Task failed: boom"]
    assert steps_from_timings([]) == []
