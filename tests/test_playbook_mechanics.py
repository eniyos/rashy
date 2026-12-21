"""User playbook (2026-12-21): retry ladder, loop guard, hard caps, settle /
wrong-click feedback, and known-good playbooks.

Deterministic scripted-planner tests: no model call, no real app.
"""

import asyncio

import pytest

from rashy.brain import Brain, BrainConfig
from rashy.brain.playbooks import (
    MAX_HINT_CHARS,
    MAX_PLAYBOOKS,
    PlaybookStore,
    method_of,
    shape_url,
    task_kind,
)
from rashy.brain.report import action_label, rung_of
from rashy.commands import parse_line
from rashy.decide.fake import FakeDecider
from rashy.providers.fake import FakeProvider
from rashy.tasks import TaskStore
from rashy.types import Frame
from test_brain import DISPLAY, _clicks, _live, make

# ----------------------------------------------------------- loop guard/caps


def test_identical_click_five_turns_stops_at_retry_three():
    brain, provider, backend, _ = _live(["click 746 519\n"] * 5, max_turns=10)
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "stuck" and result.turns == 3 and len(provider.calls) == 3
    assert _clicks(backend) == 2
    assert "third attempt" in result.error and "retry 3 forbidden" in result.error
    assert "screenshot" in result.error
    # The planner was warned at the second failed attempt to switch method.
    assert "That was failed attempt 2 at click 746 519" in provider.calls[2]["messages"][1].content
    assert "change method" in provider.calls[2]["messages"][1].content
    assert "press escape" in provider.calls[2]["messages"][1].content


def test_identical_open_five_turns_stops_before_max_turns():
    brain, provider, backend, _ = _live(['open "https://www.youtube.com"\n'] * 5, max_turns=10)
    result = asyncio.run(brain.run("open youtube"))
    assert result.status == "stuck" and result.turns == 3 and len(provider.calls) == 3
    assert "third attempt" in result.error and "youtube" in result.error
    assert any("skipped: this link was already opened" in c for c in brain.confirmed)


def test_identical_type_five_turns_stops_and_never_exposes_typed_text():
    brain, provider, backend, _ = _live(['type "hello secret words"\n'] * 5, max_turns=10)
    result = asyncio.run(brain.run("type the phrase"))
    assert result.status == "stuck" and result.turns == 3 and len(provider.calls) == 3
    assert "type [redacted]" in result.error and "hello secret words" not in result.error
    assert "hello secret words" not in result.report["result"]
    assert all("hello secret words" not in s["action"] for s in result.report["steps"])


def test_stale_target_loop_stops_before_retry_three():
    brain, provider, backend, _ = _live(["click 10 10\n"] * 5, max_turns=10)
    run = brain.executor.execute

    async def stale(cmd, frame):
        res = await run(cmd, frame)
        res.error = "stale_target"
        return res

    brain.executor.execute = stale
    brain.stops_on_refused_line = False
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "stuck" and result.turns == 3 and len(provider.calls) == 3
    assert _clicks(backend) == 2
    assert "third attempt" in result.error and "retry 3 forbidden" in result.error
    told = provider.calls[2]["messages"][1].content
    assert "stale_target" in told and "change method" in told


def test_consecutive_failed_or_no_change_actions_hit_the_hard_cap():
    script = [f"click {i} 100\n" for i in range(1, 12)]
    brain, provider, backend, _ = _live(script, max_turns=15)
    result = asyncio.run(brain.run("do something"))
    assert result.status == "stuck" and result.turns == 8 and len(provider.calls) == 8
    assert _clicks(backend) == 8
    assert "8 actions in a row failed or showed no visible change" in result.error
    assert "latest screenshot" in result.error
    assert result.report["unverified"] and "no visible change" in result.report["unverified"][0]


def test_hard_cap_is_configurable():
    script = [f"click {i} 100\n" for i in range(1, 8)]
    brain, provider, backend, _ = _live(script, max_turns=10, max_failed_actions=3)
    result = asyncio.run(brain.run("do something"))
    assert result.status == "stuck" and result.turns == 3 and _clicks(backend) == 3
    assert "3 actions in a row failed" in result.error


def test_progress_resets_the_failure_cap():
    brain, provider, backend, _ = _live(["click 900 700\n"] * 6, max_turns=6)
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        brain.ring.push(
            Frame(b"\xff\xd8page" + bytes([brain.ring.seq]), 1280, 831, brain.ring.newest().t, display=DISPLAY)
        )
        return res

    brain.executor.execute = execute
    result = asyncio.run(brain.run("next page"))
    assert result.status == "max_turns" and result.turns == 6


def test_a_different_method_after_the_warning_continues():
    scripts = ["click 10 10\n", "click 10 10\n", "click 200 200\n", 'done "done"\n']
    brain, provider, backend, _ = _live(
        scripts, decider=FakeDecider({"risk": 0, "step_done": 0.9}), early_done_threshold=None
    )
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        if cmd.verb == "click" and cmd.args.get("x") == 200:
            brain.ring.push(Frame(b"\xff\xd8ok", 1280, 831, brain.ring.newest().t, display=DISPLAY))
        return res

    brain.executor.execute = execute
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "done" and result.turns == 4


def test_no_change_click_feedback_suggests_safe_recovery_and_ladder():
    brain, provider, backend, _ = _live(
        ["click 746 519\n", 'done "ok"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "done"
    told = provider.calls[1]["messages"][1].content
    assert "No visible screen change after click 746 519" in told
    assert "press escape" in told and "re-observe" in told
    assert "change method" in told and "Do not click the same spot again" in told


def test_no_change_return_feedback_mentions_escape_and_reobserve():
    brain, provider, _, _ = make(
        ["press return\n", 'done "submitted"\n'],
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    brain.gate.confirmations = False
    result = asyncio.run(brain.run("submit the search form"))
    assert result.status == "done"
    told = provider.calls[1]["messages"][1].content
    assert "No visible screen change after press return" in told
    assert "Submit button" in told and "press escape" in told


def test_failed_action_feedback_warns_not_to_repeat_and_to_reobserve():
    brain, provider, backend, _ = _live(["click 10 10\n", 'done "ok"\n'], max_turns=3)
    brain.stops_on_refused_line = False
    run = brain.executor.execute

    async def stale(cmd, frame):
        res = await run(cmd, frame)
        res.error = "stale_target"
        return res

    brain.executor.execute = stale
    asyncio.run(brain.run("click it"))
    told = provider.calls[1]["messages"][1].content
    assert "failed: stale_target" in told
    assert "Do not repeat that action" in told and "press escape" in told


# --------------------------------------------------------------- playbooks


@pytest.mark.parametrize(
    "task, kind",
    [
        ("search YouTube for Tamil songs", "search:youtube"),
        ("Open YouTube and play Tamil songs", "play:youtube"),
        ("send a message to Bob", "message"),
        ("send an email to Alice", "email"),
        ("type hello world", "type"),
        ("open Notes", "open:notes"),
        ("do the thing", "general"),
    ],
)
def test_task_kind_uses_a_fixed_vocabulary(task, kind):
    assert task_kind(task) == kind


def test_method_of_is_privacy_safe_and_readable():
    cases = [
        (
            'open "https://www.youtube.com/results?search_query=private+medical+terms"',
            "open YouTube search results URL",
        ),
        ('open "https://wa.me/919876543210?text=secret"', "open wa.me deep link"),
        ('open "mailto:bob@example.com?subject=private&body=secret"', "open mailto draft"),
        ('type "private message text"', "type"),
        ("press return", "press return"),
        ("click 746 519", "coordinate click"),
    ]
    for line, want in cases:
        cmd = parse_line(line)
        step = {"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}
        method = method_of([step])
        assert method == want, (line, method, want)
        assert "private" not in method and "secret" not in method and "medical" not in method


@pytest.mark.parametrize(
    ("url", "want"),
    [
        ("https://www.youtube.com/results?search_query=x", "YouTube search results URL"),
        ("https://www.youtube.com/watch?v=x", "YouTube watch URL"),
        ("https://www.google.com/search?q=x", "Google search URL"),
        ("https://wa.me/919876543210", "wa.me deep link"),
        ("https://evil-youtube.com/results?search_query=x", "evil-youtube.com/results?…"),
        ("https://youtube.com.evil.example/watch?v=x", "youtube.com.evil.example/watch?…"),
        ("https://evil-google.com/search?q=x", "evil-google.com/search?…"),
        ("https://wa.me.evil.example/919876543210", "wa.me.evil.example/919876543210"),
    ],
)
def test_shape_url_only_matches_exact_known_hosts(url, want):
    assert shape_url(url) == want


def test_method_of_compresses_a_sequence_without_typed_text():
    lines = ['type "my private words"', "press return"]
    steps = []
    for line in lines:
        cmd = parse_line(line)
        steps.append({"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)})
    method = method_of(steps)
    assert method == "type → press return"
    assert "private" not in method


def test_playbook_store_requires_verified_and_accumulates_counts():
    store = TaskStore(":memory:")
    pb = PlaybookStore(store)
    cmd = parse_line('open "https://www.youtube.com/results?search_query=cats"')
    steps = [{"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}]
    assert pb.record(app="Brave", task="search YouTube for cats", steps=steps, verified=False) is False
    assert pb.count() == 0
    assert pb.record(app="Brave", task="search YouTube for cats", steps=steps, verified=True) is True
    assert pb.record(app="Brave", task="search YouTube for dogs", steps=steps, verified=True) is True
    rows = pb.entries()
    assert len(rows) == 1 and rows[0]["count"] == 2 and rows[0]["kind"] == "search:youtube"
    assert rows[0]["app"] == "brave" and rows[0]["method"] == "open YouTube search results URL"


def test_playbook_store_is_bounded():
    store = TaskStore(":memory:")
    pb = PlaybookStore(store)
    for i in range(MAX_PLAYBOOKS + 12):
        steps = [{"verb": "open", "action": f'open "App {i}"', "rung": "CLI/URI"}]
        assert pb.record(app=f"App{i}", task="open it", steps=steps, verified=True)
    assert pb.count() == MAX_PLAYBOOKS


def test_playbook_hint_prefers_same_app_and_stays_tiny():
    store = TaskStore(":memory:")
    pb = PlaybookStore(store)
    cmd = parse_line('open "https://www.youtube.com/results?search_query=cats"')
    yt = [{"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}]
    pb.record(app="Safari", task="search YouTube for cats", steps=yt, verified=True)
    pb.record(app="Brave", task="search YouTube for cats", steps=yt, verified=True)
    hints = pb.hint_for("Brave", "search YouTube for dogs")
    assert len(hints) == 1 and "Brave".lower() in hints[0].lower() and "search:youtube" in hints[0]
    assert len(hints[0]) <= MAX_HINT_CHARS
    # A different task type is not recalled.
    assert pb.hint_for("Brave", "type a note") == []


def _memory_brain(script, tasks, *, decider=None, max_turns=4, **cfg):
    from rashy.act.executor import Executor
    from rashy.act.quartz import DryRunBackend
    from rashy.capture.ring import FrameRing
    from rashy.clock import SessionClock
    from rashy.safety.gate import SafetyGate
    from rashy.safety.killswitch import KillSwitch
    from rashy.types import Frame, DisplayGeometry

    clock = SessionClock()
    ring = FrameRing()
    ring.push(Frame(b"\xff\xd8jpeg", 1280, 831, clock.now(), display=DisplayGeometry(1, 0, 0, 1512, 982, 2.0)))
    backend = DryRunBackend()
    ks = KillSwitch()
    provider = FakeProvider(script=script, chunk=5)
    decider = decider or FakeDecider({"risk": 0, "step_done": 0.95})
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(backend, clock, ks),
        gate=SafetyGate(decider, platform=cfg.get("platform")),
        clock=clock,
        killswitch=ks,
        tasks=tasks,
        config=BrainConfig(
            **{
                "max_turns": max_turns,
                "dry_run": False,
                "app_response_timeout_s": 0.01,
                "early_done_threshold": None,
                **cfg,
            }
        ),
        printer=lambda msg: None,
    )
    return brain, provider, backend


def test_verified_done_records_a_known_good_playbook_and_next_task_recalls_it():
    store = TaskStore(":memory:")
    brain, provider, backend = _memory_brain(
        ['open "https://www.youtube.com/results?search_query=tamil+songs"\n', 'done "Opened YouTube results"\n'],
        store,
    )
    result = asyncio.run(brain.run("search YouTube for Tamil songs"))
    assert result.status == "done" and result.verified_p == 0.95
    pb = PlaybookStore(store)
    rows = pb.entries()
    assert len(rows) == 1 and rows[0]["kind"] == "search:youtube" and rows[0]["count"] == 1
    assert "tamil" not in rows[0]["method"].lower() and "search_query" not in rows[0]["method"]

    brain2, provider2, _ = _memory_brain(['done "done"\n'], store)
    asyncio.run(brain2.run("search YouTube for Tamil songs"))
    first = provider2.calls[0]["messages"][1].content
    assert "Known-good method for search:youtube" in first
    assert "Try it first" in first


def test_unverified_or_dry_run_done_does_not_record_a_playbook():
    store = TaskStore(":memory:")
    brain, _, _ = _memory_brain(
        ['open "https://www.youtube.com/results?search_query=cats"\n', 'done "Opened"\n'],
        store,
        decider=FakeDecider({"risk": 0, "step_done": 0.1}),
        max_turns=3,
    )
    result = asyncio.run(brain.run("search YouTube for cats"))
    assert result.status != "done"
    assert PlaybookStore(store).count() == 0

    store2 = TaskStore(":memory:")
    brain2, _, _ = _memory_brain(
        ['open "https://www.youtube.com/results?search_query=cats"\n', 'done "Opened"\n'],
        store2,
        dry_run=True,
    )
    asyncio.run(brain2.run("search YouTube for cats"))
    assert PlaybookStore(store2).count() == 0
