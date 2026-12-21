"""The client's own on-device speech (capability "speech.ondevice").

The app that picks Apple's on-device speech turns push to talk into text on
the Mac and sends only text (`input.text.append`, spoken). The brain must not
name a speech company it never uses, must never keep or transcribe audio on
that session, and must refuse Live (which streams the microphone).
"""

import asyncio
import json
from pathlib import Path

import pytest

from rashy.config import Config
from rashy.server import session as session_mod
from rashy.server.session import HEADER, Session


class WS:
    def __init__(self):
        self.sent = []

    async def send(self, msg):
        self.sent.append(json.loads(msg))


def _created(capabilities, stt="openai:gpt-4o-mini-transcribe"):
    async def run():
        ws = WS()
        s = Session(Config(stt=stt, provider="fake:demo", decider="local"), ws=ws)
        await s.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": capabilities})
        return s, next(e for e in ws.sent if e["type"] == "session.created")

    return asyncio.run(run())


def test_on_device_speech_client_reports_local_voice_and_no_speech_company():
    from jsonschema import Draft202012Validator

    spec = json.loads((Path(__file__).resolve().parents[1] / "protocol" / "rashy-protocol.v1.json").read_text())
    validator = Draft202012Validator(spec)

    s, ev = _created(["speech.ondevice"])
    assert s.speech_on_device
    assert ev["data"]["voice_local"] is True
    assert ev["data"]["stt"] == "off"  # no cloud speech company is named for text-only voice
    assert not list(validator.iter_errors(ev))

    # Without the capability the brain reports its own speech-to-text as before.
    s2, ev2 = _created([])
    assert not s2.speech_on_device
    assert ev2["data"]["voice_local"] is False
    assert ev2["data"]["stt"] == "openai:gpt-4o-mini-transcribe"
    assert not list(validator.iter_errors(ev2))

    # A brain configured for local whisper keeps its reported spec.
    s3, ev3 = _created(["speech.ondevice"], stt="whisper-local")
    assert ev3["data"]["voice_local"] is True
    assert ev3["data"]["stt"] == "whisper-local"
    assert not list(validator.iter_errors(ev3))


def test_audio_frames_from_an_on_device_speech_client_are_never_kept_or_transcribed(monkeypatch):
    async def run():
        s = Session(Config(stt="openai:gpt-4o-mini-transcribe", provider="fake:demo", decider="local"))
        events = []

        async def emit(kind, **data):
            events.append((kind, data))

        s.emit = emit
        monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: pytest.fail("audio was handed to speech-to-text"))
        await s.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": ["speech.ondevice"]})
        voiced = b"\x00\x10\x00\xf0" * 800
        await s.receive(HEADER.pack(2, 0.1, 1) + voiced)
        assert not s.audio and s.early is None
        assert s.transcription is None
        await s.receive(json.dumps({"type": "input.audio.end", "data": {"pointer": {"x": 1, "y": 2}}}))
        assert not s.audio and s.transcription is None
        assert events[-1] == ("error", {"code": "audio_empty", "message": "No audio: hold the talk keys"})
        await s.close()

    asyncio.run(run())


def test_live_is_refused_for_an_on_device_speech_client():
    async def run():
        s = Session(Config(stt="openai:gpt-4o-mini-transcribe", provider="fake:demo", decider="local"))
        events = []

        async def emit(kind, **data):
            events.append((kind, data))

        s.emit = emit
        await s.create({"mode": "dry-run", "modes": ["dry-run"], "capabilities": ["speech.ondevice"]})
        s.owner = True
        with pytest.raises(ValueError, match="voice stays on this Mac"):
            await s.live_start("openai-realtime:gpt-realtime")
        live = [d for kind, d in events if kind == "live.state"][-1]
        assert live["on"] is False and "on this Mac" in live["error"]
        assert s.live is None
        await s.close()

    asyncio.run(run())
