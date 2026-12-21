"""A leading "Hey Rashy," / "Rashy," is a wake phrase, not part of the request.

Planner context already drops it; the session's stored task title/start must
drop it too so task titles, history and instant commands hold the request.
"""

import asyncio
import json
from types import SimpleNamespace

from rashy.audio.utterance import strip_wake
from rashy.config import Config
from rashy.server.session import Session


def test_strip_wake_removes_only_a_leading_wake_phrase():
    assert strip_wake("Hey Rashy, open YouTube and play Tamil songs") == "open YouTube and play Tamil songs"
    assert strip_wake("  hey, rashy open notes") == "open notes"
    assert strip_wake("Rashy, open Safari") == "open Safari"
    assert strip_wake("Rashy open Safari") == "open Safari"
    assert strip_wake("Rashy open.") == "open."
    assert strip_wake("Rashy is ready") == "Rashy is ready"
    assert strip_wake("Rashy's window is open") == "Rashy's window is open"
    assert strip_wake("Hey Rashy's window is open") == "Hey Rashy's window is open"
    assert strip_wake("open the Rashy app") == "open the Rashy app"
    assert strip_wake("Hey Rashy") == ""
    assert strip_wake("   ") == ""


def test_planner_prompt_wake_rule_matches_the_session_rule():
    """One wake rule for the session title, the planner Task and the Swift client."""
    from rashy.brain.prompt import strip_wake as prompt_strip

    for text in (
        "Hey Rashy, open YouTube and play Tamil songs",
        "Rashy, open Safari",
        "Rashy: open notes",
        "hey rashy open notes",
        "OK Rashy — open YouTube",
        "Rashy open Safari",
        "open the Rashy app",
        "open Rashy's window",
        "Rashy's window is open",
        "Hey Rashy's window is open",
        "Rashy is ready",
        "Rashy said open notes",
        "Rashy keeps closing Safari",
        "open YouTube and play Tamil songs",
    ):
        assert prompt_strip(text) == strip_wake(text), text
    # The planner prompt keeps a wake-only message as written; the session
    # treats an empty request as "asked for a command" instead.
    assert prompt_strip("Hey Rashy") == "Hey Rashy"
    assert prompt_strip("Rashy,") == "Rashy,"
    assert strip_wake("Hey Rashy") == ""


def test_spoken_and_typed_starts_drop_the_wake_phrase_from_the_stored_title():
    async def run():
        async def send(raw):
            pass

        def make():
            return Session(
                Config(stt="openai:gpt-4o-mini-transcribe", provider="fake:demo", decider="local"),
                ws=SimpleNamespace(send=send),
            )

        s = make()
        await s.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": ["speech.ondevice"]})
        try:
            task = await s.start("Hey Rashy, open notes", user=True)
            assert task["title"] == "open notes"
            assert s.tasks.get(task["task_id"]).title == "open notes"
        finally:
            await s.close()

        # The app's own transcript path (speech heard/transcribed by STT).
        s2 = make()
        await s2.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": ["speech.ondevice"]})
        try:
            await s2.receive(
                json.dumps({"type": "input.text.append", "data": {"text": "Rashy, open Safari", "spoken": True}})
            )
            stored = s2.tasks.list()[-1]
            assert stored.title == "open Safari"
        finally:
            await s2.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_wake_only_spoken_utterance_asks_for_a_command():
    async def run():
        sent, errors = [], []

        async def send(raw):
            event = json.loads(raw)
            sent.append(event)
            if event["type"] == "error":
                errors.append(event["data"])

        s = Session(
            Config(stt="openai:gpt-4o-mini-transcribe", provider="fake:demo", decider="local"),
            ws=SimpleNamespace(send=send),
        )
        await s.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": ["speech.ondevice"]})
        try:
            await s.receive(json.dumps({"type": "input.text.append", "data": {"text": "Hey Rashy", "spoken": True}}))
            assert not s.tasks.list()
            assert errors == [{"code": "audio", "message": "No speech heard"}]
        finally:
            await s.close()

    asyncio.run(asyncio.wait_for(run(), 5))
