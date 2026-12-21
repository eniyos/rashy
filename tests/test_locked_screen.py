"""Locked screen / no frames diagnosis (RASH-37 L1/L2).

On a locked Mac the app delivers zero screen frames; every lane must name the
client-reported reason (locked screen, display asleep, no display, Screen
Recording off) instead of blaming Screen Recording, wait for no frame when the
reason is known, and never act on an older frame. Older clients that send no
frames_unavailable keep the old wording. Synthetic frames only; no screen, no
model, no OS input.
"""

import asyncio
import json

import pytest

from brain_host import as_brain_host  # noqa: F401  (real test uses os pin from conftest)
from rashy import app_status
from rashy.brain.loop import capture_issue_text, no_frames_error
from rashy.providers.fake import FakeProvider
from test_server import ack, client, frame, send, until

LOCKED = "screen_locked"
LOCKED_MESSAGE = "Your Mac's screen is locked. Unlock your Mac and try again."
START_FAILED = "capture_start_failed"
START_FAILED_MESSAGE = "Rashy couldn't start capturing the screen. Unlock or wake your Mac and try again; if it still fails, reconnect Rashy."
NO_REASON_PREFIX = "no screen frame yet — is the screen locked or asleep?"


async def state(ws, **extra):
    await send(ws, "client.state", held=[], frontmost_app=None, pointer={"x": 1, "y": 1}, **extra)
    await asyncio.sleep(0.05)


async def until_event(ws, predicate, timeout=3):
    """Every event up to (and including) the first one matching predicate."""
    events = []
    async with asyncio.timeout(timeout):
        while True:
            event = json.loads(await ws.recv())
            events.append(event)
            if predicate(event):
                return event, events


def test_client_state_parses_frames_unavailable_and_old_clients_work():
    async def run():
        async with client("background", with_frame=False) as (ws, s):
            # An older client never sends the field: no reason, old behavior.
            assert s.frames_unavailable is None and s.capture_issue() is None
            await state(ws)
            assert s.capture_issue() is None

            await state(ws, frames_unavailable=LOCKED)
            assert s.frames_unavailable[0] == LOCKED
            assert s.capture_issue() == LOCKED
            assert s.capture_issue_message() == LOCKED_MESSAGE
            assert s.state.get("frames_unavailable") == LOCKED

            # A different reason keeps its first report time.
            since = s.frames_unavailable[1]
            await state(ws, frames_unavailable="display_asleep")
            assert s.frames_unavailable == ("display_asleep", since)
            assert s.capture_issue_message() == "Your Mac's display is asleep. Wake it and try again."

            # Absent once frames can be sent again (no stale reason in state).
            await state(ws)
            assert s.frames_unavailable is None
            assert s.capture_issue() is None
            assert "frames_unavailable" not in s.state

    asyncio.run(run())


@pytest.mark.parametrize("bad", [12, "", "x" * 201, "line\nbreak", True])
def test_malformed_frames_unavailable_is_refused(bad):
    async def run():
        async with client("background") as (_, s):
            with pytest.raises(ValueError, match="invalid frames_unavailable"):
                s.note_frames_unavailable(bad)

    asyncio.run(run())


def test_a_malformed_capture_reason_rejects_the_whole_report():
    async def run():
        async with client("drive", drive_consent=True) as (ws, s):
            assert s.consent
            await state(ws, frames_unavailable=12, drive_consent=False)
            assert s.frames_unavailable is None and s.consent and s.state.get("drive_consent") is not False

    asyncio.run(run())


@pytest.mark.parametrize(
    ("reason", "expected"),
    [
        (LOCKED, LOCKED_MESSAGE),
        ("display_asleep", "Your Mac's display is asleep. Wake it and try again."),
        ("no_display", "No display is available to capture. Connect a display and try again."),
        ("screen_recording", "Rashy needs Screen Recording to act."),
        ("frames_missing", "Rashy isn't receiving screen frames from the app."),
        (START_FAILED, "Rashy couldn't start capturing the screen."),
    ],
)
def test_instant_no_frames_names_the_client_reason(reason, expected):
    async def run():
        async with client("background", with_frame=False) as (ws, s):
            await state(ws, frames_unavailable=reason)
            await send(ws, "input.text.append", text="open notes")
            event, events = await until_event(ws, lambda e: e["type"] == "error", timeout=1.5)
            assert event["data"]["code"] == "instant"
            assert expected in event["data"]["message"]
            assert not [e for e in events if e["type"] == "computer.commands"]
            if reason != "screen_recording":
                assert "Screen Recording" not in event["data"]["message"]
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_instant_without_a_client_reason_keeps_the_old_message():
    async def run():
        async with client("background", with_frame=False) as (ws, s):

            async def no_frames(timeout=5.0):
                return None

            s.ring.wait_first = no_frames  # old client, no reason, no frames
            await send(ws, "input.text.append", text="open notes")
            event, _ = await until_event(ws, lambda e: e["type"] == "error", timeout=1.5)
            message = event["data"]["message"]
            assert message.startswith(NO_REASON_PREFIX)
            assert "Screen Recording" not in message
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


@pytest.mark.parametrize("reason", [LOCKED, "display_asleep", "no_display", "frames_missing", START_FAILED])
def test_instant_with_a_client_reason_never_mentions_screen_recording(reason):
    async def run():
        async with client("background", with_frame=False) as (ws, s):
            await state(ws, frames_unavailable=reason)
            await send(ws, "input.text.append", text="open notes")
            event, _ = await until_event(ws, lambda e: e["type"] == "error", timeout=1.5)
            assert "Screen Recording" not in event["data"]["message"]
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


@pytest.mark.parametrize("stale_frame", [False, True])
def test_planner_locked_screen_says_unlock_and_never_plans(monkeypatch, stale_frame):
    provider = FakeProvider(script=('done "unexpected"\n',))
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: provider)

    async def run():
        async with client("dry-run", with_frame=stale_frame) as (ws, s):
            await state(ws, frames_unavailable=LOCKED)
            await send(ws, "input.text.append", text="take a screenshot and open it")
            _, events = await until_event(
                ws,
                lambda e: e["type"] == "error" or (e["type"] == "task.updated" and e["data"].get("state") == "stopped"),
                timeout=2,
            )
            errors = [e["data"]["message"] for e in events if e["type"] == "error"]
            assert errors == ["Task failed: " + LOCKED_MESSAGE]
            assert provider.calls == []  # no planner turn on a locked screen / stale frame
            assert not [e for e in events if e["type"] == "computer.commands"]
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_planner_without_a_client_reason_keeps_the_old_message(monkeypatch):
    provider = FakeProvider(script=('done "unexpected"\n',))
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: provider)

    async def run():
        async with client("dry-run", with_frame=False) as (ws, s):

            async def no_frames(timeout=5.0):
                return None

            s.ring.wait_first = no_frames
            await send(ws, "input.text.append", text="take a screenshot and open it")
            event, _ = await until_event(ws, lambda e: e["type"] == "error", timeout=2)
            message = event["data"]["message"]
            assert message.startswith("Task failed: " + NO_REASON_PREFIX)
            assert "Screen Recording" not in message
            assert provider.calls == []
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


@pytest.mark.parametrize("reason", [LOCKED, "display_asleep", "no_display", "frames_missing", START_FAILED])
def test_planner_with_a_client_reason_names_it_and_never_blames_screen_recording(monkeypatch, reason):
    provider = FakeProvider(script=('done "unexpected"\n',))
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: provider)

    async def run():
        async with client("dry-run", with_frame=False) as (ws, s):
            await state(ws, frames_unavailable=reason)
            await send(ws, "input.text.append", text="take a screenshot and open it")
            event, events = await until_event(
                ws,
                lambda e: e["type"] == "error" or (e["type"] == "task.updated" and e["data"].get("state") == "stopped"),
                timeout=2,
            )
            message = event["data"]["message"]
            assert message == "Task failed: " + capture_issue_text(reason)
            assert "Screen Recording" not in message
            assert provider.calls == []
            assert not [e for e in events if e["type"] == "computer.commands"]
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_mcp_and_live_refuse_stale_frames_and_name_the_reason():
    async def run():
        async with client("drive", drive_consent=True) as (ws, s):
            await state(ws, frames_unavailable=LOCKED)
            with pytest.raises(ValueError, match="screen is locked"):
                await s.call("observe")
            with pytest.raises(ValueError, match="screen is locked"):
                await s.call("act", lines=["click 10 10"])
            assert await s.live_act(["click 10 10"]) == [LOCKED_MESSAGE]

    asyncio.run(run())


def test_unlocking_and_new_frames_run_requests_again():
    async def run():
        async with client("background", with_frame=False) as (ws, s):
            await state(ws, frames_unavailable=LOCKED)
            await ws.send(frame(seq=18))
            await send(ws, "media.frame.meta", seq=18, display=7)
            await state(ws)
            await send(ws, "input.text.append", text="next tab")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "press control+tab"
            await ack(ws, c)
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_reason_texts_and_fallbacks():
    assert capture_issue_text(LOCKED) == LOCKED_MESSAGE
    assert capture_issue_text(START_FAILED) == START_FAILED_MESSAGE
    assert "Screen Recording" not in START_FAILED_MESSAGE
    assert capture_issue_text(None) is None
    assert (
        capture_issue_text("future_reason")
        == "The app cannot send screen frames (future_reason); check the Mac and try again."
    )
    assert no_frames_error(LOCKED) == LOCKED_MESSAGE
    assert no_frames_error(START_FAILED) == START_FAILED_MESSAGE
    assert no_frames_error(None).startswith(NO_REASON_PREFIX)
    assert "Screen Recording" not in no_frames_error(None)


def test_protocol_schema_accepts_frames_unavailable_backward_compatibly():
    from test_protocol_spec import DEFS, envelope, errors

    props = DEFS["ClientState"]["properties"]
    assert "frames_unavailable" in props
    assert "frames_unavailable" not in DEFS["ClientState"].get("required", [])
    old = {"held": [], "pointer": {"x": 1, "y": 1}}
    assert not errors(envelope("client.state", old))
    assert not errors(envelope("client.state", {**old, "frames_unavailable": LOCKED}))
    assert not errors(envelope("client.state", {**old, "frames_unavailable": START_FAILED}))
    assert errors(envelope("client.state", {**old, "frames_unavailable": "x" * 201}))


def test_doctor_surfaces_capture_issue_instead_of_false_all_clear():
    status = {
        "version": 1,
        "checked_at": "2027-01-15T07:57:00Z",
        "app_path": "/Applications/Rashy.app",
        "screen_recording": True,
        "screen_frames_seen": False,
        "capture_issue": LOCKED,
        "accessibility": True,
        "microphone": "allowed",
        "model_key": "saved",
        "provider": "OpenAI",
        "problems": ["screen-locked"],
    }
    lines, fixes = app_status.report(status, None, now=1_800_000_000.0)
    assert any("Capture" in line and "LOCKED" in line for line in lines)
    assert fixes == ["Rashy.app cannot see the screen: the Mac's screen is locked. Unlock your Mac and try again."]


def test_doctor_surfaces_capture_start_failure():
    status = {
        "version": 1,
        "checked_at": "2027-01-15T07:57:00Z",
        "app_path": "/Applications/Rashy.app",
        "screen_recording": True,
        "screen_frames_seen": False,
        "capture_issue": START_FAILED,
        "accessibility": True,
        "microphone": "allowed",
        "model_key": "saved",
        "provider": "OpenAI",
        "problems": ["capture-start-failed"],
    }
    lines, fixes = app_status.report(status, None, now=1_800_000_000.0)
    assert any("Capture" in line and "FAILED TO START" in line for line in lines)
    assert fixes == [
        "Rashy.app could not start screen capture. Unlock or wake your Mac and try again; if it still fails, reconnect Rashy."
    ]


def test_fresh_refuses_a_stale_frame_when_the_screen_cannot_send_frames():
    async def run():
        async with client("background") as (ws, s):
            s.fresh_after = s.clock.now()
            await state(ws, frames_unavailable=LOCKED)
            with pytest.raises(ValueError, match="screen is locked"):
                await s.fresh()
            with pytest.raises(ValueError, match="screen is locked"):
                await s.fresh(allow_held=True)

    asyncio.run(run())
