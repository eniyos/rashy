"""Every stopped task records why, and dry-run tasks say nothing was posted."""

from __future__ import annotations

import asyncio
import json

import pytest

from rashy.providers.fake import FakeProvider
from rashy.server.session import DRY_RUN_NOTE

from test_elements import client
from test_server import frame, send


class BlockingPlanner(FakeProvider):
    def __init__(self):
        super().__init__()
        self.entered = asyncio.Event()

    async def stream(self, *args, **kwargs):
        self.entered.set()
        await asyncio.Event().wait()
        yield 'done "ok"\n'


async def next_task(ws, state, **fields):
    """The next task.updated in `state`, acking any commands on the way."""
    async with asyncio.timeout(5):
        while True:
            event = json.loads(await ws.recv())
            data = event["data"]
            if event["type"] == "computer.commands":
                for c in data["cmds"]:
                    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
            elif event["type"] == "task.updated" and data.get("state") == state and fields.items() <= data.items():
                return data


async def wait_planner(planners, index):
    async with asyncio.timeout(3):
        while len(planners) <= index:
            await asyncio.sleep(0.01)
    await asyncio.wait_for(planners[index].entered.wait(), 3)


@pytest.mark.parametrize(
    "scope, note",
    [
        ("user-input", "Stopped: you used the mouse or keyboard."),
        ("userInput", "Stopped: you used the mouse or keyboard."),
        ("escape", "Stopped: Esc pressed twice."),
        ("permission", "Stopped: the app lost a required permission."),
        ("other", "Stopped: input was interrupted."),
    ],
)
def test_nack_records_why_the_task_stopped(monkeypatch, scope, note):
    async def run():
        planner = BlockingPlanner()
        monkeypatch.setattr("rashy.server.session.get_provider", lambda *a, **k: planner)
        async with client("background", target="FixtureApp", decider="local") as (ws, s):
            await send(ws, "input.text.append", text="send hi to Amma")
            await wait_planner([planner], 0)
            await send(ws, "computer.input.nack", scope=scope, cmd_ids=[], released=[])
            updated = await next_task(ws, "stopped")
            assert updated["notes"] == [note]
            assert s.tasks.notes(updated["task_id"]) == [note]

    asyncio.run(run())


def test_a_new_ask_replaces_the_running_task_and_says_so(monkeypatch):
    async def run():
        planners = []

        def provider(*args, **kwargs):
            planner = BlockingPlanner()
            planners.append(planner)
            return planner

        monkeypatch.setattr("rashy.server.session.get_provider", provider)
        async with client("background", target="FixtureApp", decider="local") as (ws, s):
            await send(ws, "input.text.append", text="first ask")
            await wait_planner(planners, 0)
            await send(ws, "input.text.append", text="second ask")
            stopped = await next_task(ws, "stopped")
            assert stopped["title"] == "first ask"
            assert stopped["notes"] == ["Stopped: replaced by a new request."]
            await ws.send(frame(18))
            await send(ws, "media.frame.meta", seq=18, display=7)
            await wait_planner(planners, 1)
            active = await next_task(ws, "active", title="second ask")
            assert active["task_id"] != stopped["task_id"]
            assert s.tasks.notes(stopped["task_id"]) == ["Stopped: replaced by a new request."]
            await send(ws, "computer.input.nack", scope="escape", cmd_ids=[], released=[])
            await next_task(ws, "stopped", title="second ask")

    asyncio.run(run())


def test_a_completed_dry_run_says_nothing_was_clicked_or_typed(monkeypatch):
    async def run():
        monkeypatch.setattr(
            "rashy.server.session.get_provider", lambda *a, **k: FakeProvider(script=['done "ready"\n'])
        )
        async with client("dry-run", target="FixtureApp", decider="local") as (ws, s):
            await send(ws, "input.text.append", text="tidy the desktop")
            updated = await next_task(ws, "done")
            assert updated["notes"] == ["ready", DRY_RUN_NOTE]
            assert s.tasks.notes(updated["task_id"]) == ["ready", DRY_RUN_NOTE]

    asyncio.run(run())


def test_a_dry_run_stopped_by_takeover_keeps_the_stop_reason_and_dry_run_note(monkeypatch):
    async def run():
        planner = BlockingPlanner()
        monkeypatch.setattr("rashy.server.session.get_provider", lambda *a, **k: planner)
        async with client("dry-run", target="FixtureApp", decider="local") as (ws, s):
            await send(ws, "input.text.append", text="send hi to Amma")
            await wait_planner([planner], 0)
            await send(ws, "computer.input.nack", scope="user-input", cmd_ids=[], released=[])
            updated = await next_task(ws, "stopped")
            assert updated["notes"] == ["Stopped: you used the mouse or keyboard.", DRY_RUN_NOTE]
            assert s.tasks.notes(updated["task_id"]) == ["Stopped: you used the mouse or keyboard.", DRY_RUN_NOTE]

    asyncio.run(run())
