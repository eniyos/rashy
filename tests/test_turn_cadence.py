"""Planner turn cadence: waits and per-line bookkeeping cost nothing extra.

Measures what the loop actually does, with scripted zero-latency providers
and a frame ring that never changes unless a test pushes a frame:

- `_settle` waits at most once per mutating line (a done-only turn after an
  already-settled action does not wait for the screen again);
- a successful action reuses the step record built when it was dispatched;
- the explicit-send signature check is introspected once per assess callable.
"""

from __future__ import annotations

import asyncio
import inspect
import time

import rashy.brain.loop as loop_mod
from rashy.commands import parse_line
from rashy.decide.fake import FakeDecider
from rashy.safety.gate import Verdict
from rashy.types import Frame
from test_brain import DISPLAY, make


def _changed_frame(brain, tag: int = 0) -> Frame:
    return Frame(
        b"\xff\xd8changed" + bytes([tag]),
        1280,
        831,
        brain.clock.now(),
        display=DISPLAY,
    )


def test_settle_waits_once_per_mutation():
    brain, _, _, _ = make([], dry_run=False, app_response_timeout_s=0.05)
    cmd = parse_line("click 10 10")
    calls: list[tuple[float, float, float | None]] = []

    async def wait_change_after(t, timeout, client_t=None):
        calls.append((t, timeout, client_t))
        return None

    brain.ring.wait_change_after = wait_change_after
    brain._last_dispatch_t = 1.0
    brain._last_dispatch_client_t = None
    brain._last_posted_client_t = None

    def mark_mutation(serial: int) -> None:
        brain._mutation_serial = serial
        brain._last_mutating_cmd = cmd
        brain._changes_at_mutation = brain.ring.changes
        brain._seq_at_mutation = brain.ring.seq

    async def go():
        mark_mutation(1)
        first = await brain._settle()
        second = await brain._settle()  # no new mutation: no second wait
        mark_mutation(2)
        third = await brain._settle()
        return first, second, third

    first, second, third = asyncio.run(go())
    assert [c[1] for c in calls] == [0.05, 0.05]
    assert (first, second, third) == (True, False, True)


def test_done_turn_after_no_change_action_waits_once_not_twice():
    brain, provider, _, _ = make(
        ["click 10 10\n", 'done "Clicked"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        dry_run=False,
        app_response_timeout_s=0.1,
        early_done_threshold=None,
    )
    waits: list[float] = []
    ring_wait = brain.ring.wait_change_after

    async def counted_wait(t, timeout, client_t=None):
        waits.append(timeout)
        return await ring_wait(t, timeout, client_t=client_t)

    async def no_watcher(timing):
        return None

    brain.ring.wait_change_after = counted_wait
    brain._watch_app_response = no_watcher  # isolate _settle's own waits
    started = time.monotonic()
    result = asyncio.run(brain.run("click the button"))
    elapsed = time.monotonic() - started
    assert result.status == "done" and result.turns == 2
    assert len(provider.calls) == 2
    # One _settle wait for the click; the done-only turn does not wait again.
    assert waits == [0.1]
    # Two waits would take at least 0.2 s.
    assert elapsed < 0.19, elapsed


def test_successful_action_computes_its_step_once(monkeypatch):
    brain, provider, _, _ = make(
        ['click 10 10\ndone "Clicked"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    execute = brain.executor.execute

    async def execute_and_change(cmd, frame):
        res = await execute(cmd, frame)
        brain.ring.push(_changed_frame(brain, brain.ring.seq))
        return res

    brain.executor.execute = execute_and_change
    labels: list[str] = []
    rungs: list[str] = []
    real_label, real_rung = loop_mod.action_label, loop_mod.rung_of

    def count_label(cmd):
        labels.append(cmd.verb)
        return real_label(cmd)

    def count_rung(cmd):
        rungs.append(cmd.verb)
        return real_rung(cmd)

    monkeypatch.setattr(loop_mod, "action_label", count_label)
    monkeypatch.setattr(loop_mod, "rung_of", count_rung)
    result = asyncio.run(brain.run("click the button"))
    assert result.status == "done" and len(provider.calls) == 1
    assert labels == ["click"] and rungs == ["click"]
    step = result.timings[0].extra["step"]
    assert step == {"verb": "click", "action": "click 10 10", "rung": "vision/coords"}
    assert brain._executed_steps == [step]
    assert result.report["steps"] == [{"action": "click 10 10", "rung": "vision/coords", "ok": True}]


class _CountingInspect:
    def __init__(self):
        self.calls = 0

    def signature(self, *args, **kwargs):
        self.calls += 1
        return inspect.signature(*args, **kwargs)

    Parameter = inspect.Parameter


def test_send_context_signature_is_checked_once(monkeypatch):
    brain, provider, _, _ = make(
        ['type "hi"\npress return\ndone "Sent"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    execute = brain.executor.execute

    async def execute_and_change(cmd, frame):
        res = await execute(cmd, frame)
        brain.ring.push(_changed_frame(brain, brain.ring.seq))
        return res

    brain.executor.execute = execute_and_change
    shim = _CountingInspect()
    monkeypatch.setattr(loop_mod, "inspect", shim)
    result = asyncio.run(brain.run('send a message to Bob saying "hi"'))
    assert result.status == "done" and len(provider.calls) == 1
    assert shim.calls == 1

    # An older monkeypatched assess() without send_context still works and
    # the answer is cached per callable.
    async def old_assess(cmd, frame, context="", targets=(), held=(), allow_fast=True, app=None):
        return Verdict("allow", "old")

    async def new_assess(cmd, frame, context="", targets=(), held=(), allow_fast=True, app=None, send_context=None):
        return Verdict("allow", "new")

    fresh, _, _, _ = make([])
    fresh._send_context = object()
    calls_before = shim.calls
    fresh.gate.assess = old_assess
    assert fresh._assess_takes_send_context() is False
    assert fresh._assess_takes_send_context() is False
    assert shim.calls == calls_before + 1
    assert "send_context" not in fresh._plan(parse_line('type "hi"'))
    fresh.gate.assess = new_assess
    assert fresh._assess_takes_send_context() is True
    assert fresh._assess_takes_send_context() is True
    assert shim.calls == calls_before + 2
    assert fresh._plan(parse_line('type "hi"'))["send_context"] is fresh._send_context
