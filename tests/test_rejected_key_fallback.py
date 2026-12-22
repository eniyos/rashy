"""A stored API key the vendor rejects is treated like a missing one.

A key saved by an older install (or revoked later) passed the "is a key set"
check, so the brain chose the hosted safety checker and cloud speech-to-text
and every call got HTTP 401: tasks ended "step_done returned no verdict" or
"command failed or denied", and each push to talk logged another 401. Now a
refused key (checked once at serve start, or when a live call is refused)
falls back to the offline checker and speech on this Mac, says why once in
brain.log and in the app, and is never called again.
"""

from __future__ import annotations

import asyncio
import json

import httpx
import pytest

from rashy import cli
from rashy.brain import Brain, BrainConfig, RunResult
from rashy.config import Config
from rashy.decide import GuardedDecider, guard_decider
from rashy.decide.base import Question
from rashy.keycheck import (
    auth_rejection,
    key_refused,
    refusal,
    refused_keys,
    rejection_notice,
    request,
)
from rashy.providers.base import ProviderError
import rashy.server.session as session_mod


def _status_error(status: int, url="https://api.openai.com/v1/decisions") -> httpx.HTTPStatusError:
    request_ = httpx.Request("POST", url)
    response = httpx.Response(status, request=request_)
    return httpx.HTTPStatusError(f"HTTP {status}", request=request_, response=response)


# ------------------------------------------------------------------ keycheck


@pytest.mark.parametrize(
    "vendor, key, base, want_url",
    [
        ("openai", "sk-x", None, "https://api.openai.com/v1/models"),
        ("openai", "sk-x", "https://gw.example/v1/", "https://gw.example/v1/models"),
        ("openrouter", "sk-or-x", None, "https://openrouter.ai/api/v1/key"),
        ("anthropic", "sk-ant-x", None, "https://api.anthropic.com/v1/models"),
        ("gemini", "AIza-x", None, "https://generativelanguage.googleapis.com/v1beta/models"),
        ("deepseek", "sk-ds-x", None, "https://api.deepseek.com/models"),
        ("groq", "gsk_x", None, "https://api.groq.com/openai/v1/models"),
    ],
)
def test_request_routes_match_the_app_key_check(vendor, key, base, want_url):
    url, headers = request(vendor, key, base)
    assert url == want_url
    assert any(v == key or v == f"Bearer {key}" for v in headers.values())


def test_unknown_or_missing_keys_have_no_request():
    assert request("local", "x") is None
    assert request("openai-compatible", "x") is None
    assert request("openai", "") is None


def test_refusal_only_counts_auth_errors():
    assert refusal("openai", 401) == 401
    assert refusal("openai", 403) == 403
    assert refusal("openai", 429) is None and refusal("openai", 500) is None
    assert refusal("openai", 400) is None  # a bad request is not a bad key
    assert refusal("gemini", 400) == 400  # Gemini answers 400 API_KEY_INVALID


def test_key_refused_is_a_free_models_request_and_fails_open_on_errors():
    seen = []

    def handler(req: httpx.Request) -> httpx.Response:
        seen.append((str(req.url), req.headers.get("authorization")))
        if req.url.host == "bad.example":
            return httpx.Response(401, json={"error": {"code": "invalid_issuer", "message": "bad token"}})
        if req.url.host == "forbidden.example":
            return httpx.Response(403)
        if req.url.host == "down.example":
            return httpx.Response(503)
        return httpx.Response(200, json={"data": []})

    transport = httpx.MockTransport(handler)
    assert asyncio.run(key_refused("openai", "not-an-sk-token", transport=transport)) is None
    assert asyncio.run(key_refused("openai", "x", "https://bad.example/v1", transport=transport)) == 401
    assert asyncio.run(key_refused("openai", "x", "https://forbidden.example/v1", transport=transport)) == 403
    assert asyncio.run(key_refused("openai", "x", "https://down.example/v1", transport=transport)) is None
    assert str(seen[0][0]) == "https://api.openai.com/v1/models"
    assert seen[0][1] == "Bearer not-an-sk-token"
    assert all("/models" in url for url, _ in seen)


def test_key_refused_never_raises_on_network_failure():
    def handler(req):
        raise httpx.ConnectError("offline", request=req)

    assert asyncio.run(key_refused("openai", "x", transport=httpx.MockTransport(handler))) is None


def test_refused_keys_probes_each_present_keyed_vendor_once(monkeypatch):
    imported = Config()
    seen = []

    async def fake_refused(vendor, key, base_url=None, **kw):
        seen.append((vendor, key, base_url))
        return 401 if vendor == "openai" else None

    monkeypatch.setattr("rashy.keycheck.key_refused", fake_refused)
    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-openai-token")
    monkeypatch.setenv("GEMINI_API_KEY", "synthetic-gemini-token")
    specs = ["openai:gpt-6-luna", "openai:gpt-4o-mini-transcribe", "gemini:gemini-3.5-flash", "local", "fake:x", "off"]
    rejected = asyncio.run(refused_keys(imported, specs))
    assert rejected == {"openai": 401}
    assert sorted(v for v, _, _ in seen) == ["gemini", "openai"]
    assert seen[0][2] == imported.base_urls["openai"]


def test_refused_keys_never_probes_openai_compatible():
    cfg = Config()
    monkeypatch_key = "synthetic-token"
    import os

    old = os.environ.get("OPENAI_COMPATIBLE_API_KEY")
    os.environ["OPENAI_COMPATIBLE_API_KEY"] = monkeypatch_key
    try:
        assert asyncio.run(refused_keys(cfg, ["openai-compatible:some/model"])) == {}
    finally:
        if old is None:
            os.environ.pop("OPENAI_COMPATIBLE_API_KEY", None)
        else:
            os.environ["OPENAI_COMPATIBLE_API_KEY"] = old


@pytest.mark.parametrize(
    "exc, vendor, want",
    [
        (_status_error(401), "openai", 401),
        (_status_error(403), "openai", 403),
        (ProviderError("HTTP 401 from api.openai.com", status=401), "openai", 401),
        (
            RuntimeError("STT HTTP 401: Your authentication token is not from a valid issuer. (invalid_issuer)"),
            "openai",
            401,
        ),
        (RuntimeError("No key for OpenAI"), "openai", None),
        (RuntimeError("STT HTTP 429: rate limited"), "openai", None),
        (RuntimeError("Gemini Decisions answered HTTP 400"), "gemini", 400),
        (RuntimeError("Gemini Decisions answered HTTP 400"), "openai", None),
        (TimeoutError("slow"), "openai", None),
    ],
)
def test_auth_rejection_reads_httpx_provider_and_http_text(exc, vendor, want):
    assert auth_rejection(exc, vendor) == want


def test_rejection_notice_names_the_vendor_status_and_fallback():
    both = rejection_notice({"decider": ("openai", 401), "stt": ("openai", 401)})
    assert both == (
        "OpenAI rejected the saved API key (HTTP 401); the safety check uses the offline checker "
        "and speech-to-text uses this Mac instead. Replace or remove the key in Settings > Models."
    )
    assert rejection_notice({"decider": ("openai", 401)}) == (
        "OpenAI rejected the saved API key (HTTP 401); the safety check uses the offline checker instead. "
        "Replace or remove the key in Settings > Models."
    )
    assert rejection_notice({}) is None


# ------------------------------------------------------------------ serve_notes / session.created


def test_serve_notes_treats_a_rejected_key_as_missing_and_says_so(monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-not-a-real-key")
    cfg = Config(
        provider="openai-compatible:openai/gpt-6.3-astra",
        decider="openai:gpt-6-luna",
        stt="openai:gpt-4o-mini-transcribe",
    )
    notes = cli.serve_notes(cfg, {"openai": 401})
    assert cfg.decider == "local" and cfg.stt == "off"
    assert cfg.rejected_keys == {"openai": 401}
    assert cfg.rejected_jobs == {"decider": ("openai", 401), "stt": ("openai", 401)}
    assert cfg.stt_key_rejected == "openai"
    assert any("OpenAI rejected the key (HTTP 401)" in n and "offline" in n for n in notes)
    assert any("push to talk uses this Mac's speech" in n for n in notes)
    assert not any("synthetic-not-a-real-key" in n for n in notes)


def test_a_rejected_openai_stt_falls_back_to_deepseek_asr_for_a_deepseek_planner(monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-not-a-real-key")
    monkeypatch.setenv("DEEPSEEK_API_KEY", "synthetic-deepseek-key")
    cfg = Config(provider="deepseek:deepseek-flash", decider="local", stt="openai:gpt-4o-mini-transcribe")
    notes = cli.serve_notes(cfg, {"openai": 401})
    assert cfg.stt == "deepseek:asr"
    assert any("using deepseek:asr" in n and "OpenAI rejected" in n for n in notes)
    # Speech still works (through the named planner's vendor), so nothing to
    # report in What happened; only the log line says OpenAI refused the key.
    assert cfg.rejected_jobs == {} and cfg.stt_key_rejected == ""


def test_session_created_reports_local_and_off_and_tells_the_app_why(tmp_path):
    monkeypatch_key = "synthetic-not-a-real-key"
    import os

    old = os.environ.get("OPENAI_API_KEY")
    os.environ["OPENAI_API_KEY"] = monkeypatch_key
    try:
        cfg = Config(
            provider="fake:demo",
            decider="openai:gpt-6-luna",
            stt="openai:gpt-4o-mini-transcribe",
            data_dir=str(tmp_path),
        )
        cli.serve_notes(cfg, {"openai": 401})
    finally:
        if old is None:
            os.environ.pop("OPENAI_API_KEY", None)
        else:
            os.environ["OPENAI_API_KEY"] = old

    class WS:
        def __init__(self):
            self.sent = []

        async def send(self, msg):
            self.sent.append(json.loads(msg))

    async def run():
        ws = WS()
        s = session_mod.Session(cfg, ws=ws)
        await s.create({"mode": "dry-run", "modes": ["dry-run"]})
        await s.close()
        return ws.sent

    events = asyncio.run(run())
    kinds = [e["type"] for e in events]
    created = next(e for e in events if e["type"] == "session.created")
    assert created["data"]["decider"] == "local" and created["data"]["stt"] == "off"
    assert "error" in kinds
    notice = next(e for e in events if e["type"] == "error")
    assert notice["data"]["code"] == "key_rejected"
    assert notice["data"]["message"] == rejection_notice({"decider": ("openai", 401), "stt": ("openai", 401)})
    assert kinds.index("session.created") < kinds.index("computer.label.updated") < kinds.index("error")


def test_serve_startup_probes_keys_and_prints_the_fallback(monkeypatch, capsys, tmp_path):
    import rashy.server as server

    seen = []

    async def fake_serve(host, port, cfg):
        seen.append(cfg)

    async def fake_probe(cfg):
        return {"openai": 401}

    monkeypatch.setattr(server, "serve", fake_serve)
    monkeypatch.setattr(cli, "probe_serve_keys", fake_probe)
    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-not-a-real-key")
    monkeypatch.setenv("OPENROUTER_API_KEY", "synthetic-openrouter-key")
    args = cli.build_parser().parse_args(["serve", "--provider", "openrouter:google/gemini-3.1-flash-lite"])
    assert args.func(args) in (None, 0)
    out = capsys.readouterr().out
    assert (
        "note: safety checker openai:gpt-6-luna: OpenAI rejected the key (HTTP 401), using the offline 'local' checker"
        in out
    )
    assert "note: speech-to-text openai:gpt-4o-mini-transcribe: OpenAI rejected the key (HTTP 401)" in out
    assert (
        "brain listening on ws://127.0.0.1:8765/v1/session "
        "(provider=openrouter:google/gemini-3.1-flash-lite decider=local)" in out
    )
    assert len(seen) == 1 and seen[0].decider == "local" and seen[0].stt == "off"


# ------------------------------------------------------------------ decider fallback at runtime


class RejectingDecider:
    name = "openai:gpt-6-luna"

    def __init__(self, status=401):
        self.status = status
        self.calls = 0

    async def decide(self, questions, *, text="", images=(), state=None):
        self.calls += 1
        raise _status_error(self.status)


def test_guarded_decider_falls_back_to_local_once_and_tells_the_caller():
    cfg = Config()
    inner = RejectingDecider()
    told = []

    def rejected(vendor, status):
        told.append((vendor, status))

    decider = GuardedDecider(inner, "openai", cfg, on_reject=rejected)

    async def run():
        first = await decider.decide([Question("step_done", "predicate", "Done?")], text="Task: x")
        second = await decider.decide([Question("step_done", "predicate", "Done?")], text="Task: x")
        return first, second

    first, second = asyncio.run(run())
    assert first[0].probability == 0.5 and second[0].probability == 0.5
    assert inner.calls == 1 and told == [("openai", 401)]
    assert cfg.rejected_keys == {"openai": 401}
    assert decider.name == "local"


def test_guarded_decider_lets_other_errors_through():
    class Busy:
        name = "openai:gpt-6-luna"

        async def decide(self, questions, **kw):
            raise _status_error(429)

    cfg = Config()
    decider = GuardedDecider(Busy(), "openai", cfg)
    with pytest.raises(httpx.HTTPStatusError):
        asyncio.run(decider.decide([Question("step_done", "predicate", "Done?")]))
    assert cfg.rejected_keys == {}


def test_guard_decider_skips_keyless_specs():
    class D:
        name = "fake"

    inner = D()
    assert guard_decider(inner, "local", Config()) is inner
    assert guard_decider(inner, "fake:scripted", Config()) is inner
    wrapped = guard_decider(inner, "openai:gpt-6-luna", Config())
    assert isinstance(wrapped, GuardedDecider)


def test_a_failed_decider_reason_reaches_the_task_error_and_the_warning_log():
    from rashy.act.executor import Executor
    from rashy.act.quartz import DryRunBackend
    from rashy.capture.ring import FrameRing
    from rashy.clock import SessionClock
    from rashy.providers.fake import FakeProvider
    from rashy.safety.gate import SafetyGate
    from rashy.safety.killswitch import KillSwitch
    from rashy.types import DisplayGeometry, Frame

    class Broken:
        name = "broken"

        async def decide(self, questions, **kw):
            raise TimeoutError("offline test")

    clock = SessionClock()
    ring = FrameRing()
    ring.push(Frame(b"\xff\xd8jpeg", 1280, 831, clock.now(), display=DisplayGeometry(1, 0, 0, 1512, 982, 2.0)))
    warnings = []
    brain = Brain(
        provider=FakeProvider(script=['done "ready"\n']),
        decider=Broken(),
        ring=ring,
        executor=Executor(DryRunBackend(), clock, KillSwitch()),
        gate=SafetyGate(Broken()),
        clock=clock,
        killswitch=KillSwitch(),
        config=BrainConfig(max_turns=2, dry_run=False),
        printer=lambda _: None,
        warn=warnings.append,
    )
    result = asyncio.run(brain.run("check the label"))
    assert result.status == "unverified" and result.verified_p is None
    assert "step_done returned no verdict" in result.error
    assert "TimeoutError: offline test" in result.error
    assert any("decide step_done failed" in w and "offline test" in w for w in warnings)
    assert "verification" in session_mod.failure_message(result) and "offline test" in session_mod.failure_message(
        result
    )
    # The exact old message is still used when the decider answered nothing.
    plain = RunResult("unverified", summary="sent", error="model said done but step_done returned no verdict")
    assert (
        session_mod.failure_message(plain)
        == "Task ended without verification: model said done but step_done returned no verdict"
    )


def test_a_rejected_decider_keeps_the_task_working_and_notifies_the_app(monkeypatch, tmp_path):
    from rashy.providers.fake import FakeProvider
    from test_elements import client
    from test_server import send

    rejecting = RejectingDecider()
    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-not-a-real-key")
    monkeypatch.setattr("rashy.server.session.get_decider", lambda *a, **k: rejecting)
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *a, **k: FakeProvider(script=['done "ready"\n']))

    async def run():
        async with client(mode="background", target="FixtureApp", decider="openai:gpt-6-luna") as (ws, s):
            s.cfg.data_dir = str(tmp_path)
            await send(ws, "input.text.append", text="check the label")
            events = []
            async with asyncio.timeout(5):
                while True:
                    event = json.loads(await ws.recv())
                    events.append(event)
                    if event["type"] == "computer.commands":
                        for c in event["data"]["cmds"]:
                            await send(
                                ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)]
                            )
                    if event["type"] == "task.updated" and event["data"].get("state") in ("done", "failed", "stopped"):
                        return events, s

    events, s = asyncio.run(run())
    done = next(e["data"] for e in events if e["type"] == "task.updated" and e["data"]["state"] == "done")
    assert done["state"] == "done" and done["notes"] == ["ready"]
    assert rejecting.calls >= 1
    assert s.cfg.decider == "local"
    assert s.cfg.rejected_jobs == {"decider": ("openai", 401)}
    notice = next(e["data"] for e in events if e["type"] == "error")
    assert notice == {"code": "key_rejected", "message": rejection_notice({"decider": ("openai", 401)})}
    assert rejection_notice(s.cfg.rejected_jobs) in s._key_notices
    # After the fallback the task kept going: every safety check used the
    # offline checker, and the rejected vendor was called at most once.
    finished = [e["data"] for e in events if e["type"] == "computer.safety.finished"]
    assert finished and all(f["outcome"] == "allow" for f in finished)
    assert rejection_notice(s.cfg.rejected_jobs).startswith("OpenAI rejected the saved API key (HTTP 401)")


def test_a_declined_or_timed_out_confirmation_says_so_in_the_task_error(monkeypatch):
    from rashy.providers.fake import FakeProvider
    from test_elements import client
    from test_server import send, until

    monkeypatch.setenv("RASHY_FAKE_ANSWERS", json.dumps({"risk": 4}))
    planner = FakeProvider(script=["click 10 10\n", 'done "x"\n'])
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *a, **k: planner)

    async def run():
        async with client(mode="background", target="FixtureApp", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="send hi to Amma")
            q = await until(ws, "confirm.request")
            await send(ws, "confirm.reply", confirm_id=q["confirm_id"], approved=False)
            return await until(ws, "error")

    error = asyncio.run(run())
    assert error["code"] == "stopped"
    assert error["message"] == "Task stopped: the action was not confirmed"
    # Long enough for the app's What happened card (its overlay line is 40 chars).
    assert len(error["message"]) > 40


# ------------------------------------------------------------------ speech: no repeated 401s


def test_startup_rejected_speech_uses_this_mac_without_any_cloud_call(monkeypatch, capsys, tmp_path):
    from unittest.mock import AsyncMock

    monkeypatch.setenv("OPENAI_API_KEY", "synthetic-not-a-real-key")
    cfg = Config(provider="fake:demo", decider="local", stt="openai:gpt-4o-mini-transcribe", data_dir=str(tmp_path))
    cli.serve_notes(cfg, {"openai": 401})
    monkeypatch.setattr("rashy.server.session.heard_speech", lambda *a: True)

    calls = []
    monkeypatch.setattr(
        "rashy.server.session.make_stt",
        lambda spec, c: calls.append(spec) or (_ for _ in ()).throw(AssertionError("cloud speech was called")),
    )

    async def run():
        s = session_mod.Session(cfg)
        s.emit = AsyncMock()
        await s.listen(b"\x00\x20" * 400)
        await s.close()
        return s

    s = asyncio.run(run())
    assert calls == []
    assert s.emit.await_args_list == [
        (("error",), {"code": "audio", "message": "OpenAI key rejected. See Settings.", "speech_fallback": True})
    ]
    assert "push to talk:" not in capsys.readouterr().err


def test_runtime_rejected_speech_logs_once_and_never_calls_the_vendor_again(monkeypatch, capsys, tmp_path):
    from unittest.mock import AsyncMock

    cfg = Config(provider="fake:demo", decider="local", stt="openai:gpt-4o-mini-transcribe", data_dir=str(tmp_path))
    calls = []

    class Cloud:
        async def transcribe(self, pcm, rate):
            calls.append("cloud")
            raise RuntimeError("STT HTTP 401: Your authentication token is not from a valid issuer. (invalid_issuer)")

    monkeypatch.setattr(session_mod, "make_stt", lambda spec, c: Cloud())
    monkeypatch.setattr(session_mod.local_speech, "downloaded", lambda **kw: None)
    monkeypatch.setattr(session_mod, "heard_speech", lambda *a: True)

    async def run():
        s = session_mod.Session(cfg)
        s.emit = AsyncMock()
        await s.listen(b"\x00\x20" * 400)
        await s.listen(b"\x00\x20" * 400)
        await s.close()
        return s

    s = asyncio.run(run())
    assert calls == ["cloud"]  # second push to talk never reaches the vendor
    assert cfg.stt == "off" and cfg.stt_key_rejected == "openai"
    assert cfg.rejected_keys == {"openai": 401}
    assert cfg.rejected_jobs["stt"] == ("openai", 401)
    events = [call for call in s.emit.await_args_list if call.args and call.args[0] == "error"]
    notices = [c.kwargs for c in events if c.kwargs.get("code") == "key_rejected"]
    assert len(notices) == 1 and "OpenAI rejected the saved API key (HTTP 401)" in notices[0]["message"]
    audio = [c.kwargs for c in events if c.kwargs.get("code") == "audio"]
    assert audio and all(
        a.get("speech_fallback") is True and a["message"] == "OpenAI key rejected. See Settings." for a in audio
    )
    err = capsys.readouterr().err
    assert err.count("OpenAI API key rejected (HTTP 401)") == 1
    assert "STT HTTP 401" not in err and "push to talk:" not in err
