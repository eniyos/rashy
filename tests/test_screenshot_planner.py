"""Wave 8 screenshot fixes (RASH-47).

1. The hosted planner (custom:openai/gpt-6-luna via GMI serving) intermittently
   streams an empty reply with finish_reason "stop" and billed reasoning tokens:
   the model answered, the stream dropped its text. The OpenAI-compatible
   provider now retries that empty stream once, bounded, before the brain
   reports "the planner returned no text"; reasoning_content is never executed.
2. Explicit whole-screen screenshot requests are an instant macOS command
   (`press cmd+shift+3`, the same line the planner writes). In Background mode
   the refusal says clearly to switch to Drive mode or take the screenshot
   yourself. Multi-step and window/region screenshot requests stay with the
   planner, where the D2 false-done guard still applies.
"""

from __future__ import annotations

import asyncio
import json

import httpx
import pytest

from rashy import instant
from rashy.brain.loop import SCREENSHOT_NEEDS_DRIVE
from rashy.commands import Command, parse_line
from rashy.providers import _http
from rashy.providers.base import Message
from rashy.providers.openai_compatible import OpenAICompatibleProvider
from rashy.safety.gate import SafetyGate

from brain_host import as_brain_host
from test_brain import make
from test_planner_playback import session_flow


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


# ----------------------------------------------------------- instant grammar


@pytest.mark.parametrize(
    "text",
    [
        "take a screenshot",
        "take screenshot",
        "screenshot",
        "screenshot this",
        "take a screenshot of the screen",
        "take screenshot of the screen",
        "take a screenshot of my screen",
        "take a screenshot of this screen",
        "take a screenshot of the whole screen",
        "take a screenshot of the entire screen",
        "take a screenshot of the full screen",
        "take a screenshot of the display",
        "screenshot the screen",
        "screenshot my screen",
        "screenshot this screen",
        "screenshot of the screen",
        "capture the screen",
        "capture my screen",
        "grab a screenshot",
        "take a screen shot",
        "take me a screenshot",
        "take a screenshot now",
        "take a screenshot right now",
        "Hey Rashy, take a screenshot",
        "Can you take a screenshot?",
        "take a screenshot please",
    ],
)
def test_explicit_whole_screen_screenshot_requests_are_instant(text):
    intent = instant.match(text, platform="macos")
    assert intent == instant.Intent("press", keys=("cmd", "shift", "3"))
    assert instant.plan(intent, 640, 400) == ["press cmd+shift+3"]


@pytest.mark.parametrize(
    "text",
    [
        "take a screenshot and open it",
        "take a screenshot and send it to Anna",
        "take a screenshot then tell me where it went",
        "screenshot this and paste it",
        "take a screenshot and save it to the Desktop",
        "take a screenshot of this window",
        "screenshot this window",
        "take a screenshot of the top left corner",
        "take a screenshot of just the board",
        "take a screenshot in 5 seconds",
        "take two screenshots",
        "take a screenshot for the report",
        "show me the screenshot",
        "",
    ],
)
def test_multi_step_and_targeted_screenshot_requests_stay_with_the_planner(text):
    assert instant.match(text, platform="macos") is None


@pytest.mark.parametrize("platform", ["windows", "linux"])
@pytest.mark.parametrize("text", ["take a screenshot", "screenshot", "screenshot this"])
def test_screenshot_chord_is_macos_only(text, platform):
    assert instant.match(text, platform=platform) is None


def test_screenshot_line_parses_and_the_gate_allows_it():
    cmd = parse_line("press cmd+shift+3", width=640, height=400)
    assert isinstance(cmd, Command) and cmd.verb == "press" and cmd.args["keys"] == ["cmd", "shift", "3"]
    verdict = asyncio.run(SafetyGate(platform="macos").check(cmd))
    assert verdict.action == "allow"


def test_drive_session_runs_screenshot_as_instant_with_no_planner_call(monkeypatch):
    flow, final, planner = asyncio.run(
        session_flow(monkeypatch, [], mode="drive", task="take a screenshot", initial_frame=True)
    )
    assert planner.calls == []
    assert flow.lines == ["press cmd+shift+3"]
    assert flow.confirmations == []
    assert flow.of("error") == []
    assert final["state"] == "done"
    assert final["title"] == "take a screenshot"


def test_background_session_refuses_instant_screenshot_with_drive_guidance(monkeypatch):
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            ['press cmd+shift+3\ndone "should not run"\n'],
            mode="background",
            task="take a screenshot",
            initial_frame=True,
        )
    )
    assert planner.calls == []
    assert flow.lines == []
    assert flow.confirmations == []
    assert final["state"] != "done"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "instant"
    message = errors[-1]["message"]
    assert "Background mode cannot take screenshots" in message
    assert "Drive mode" in message
    assert "take the screenshot yourself" in message


def test_private_drive_refusal_names_the_mode_and_never_sends_the_chord():
    brain, _, backend, _ = make(
        ['press cmd+shift+3\ndone "ok"\n', 'done "ok"\n'],
        private_drive=True,
        platform="macos",
        app_client=True,
        app_response_timeout_s=0.05,
        early_done_threshold=None,
        max_turns=2,
    )
    brain.cfg.dry_run = False
    asyncio.run(brain.run("take a screenshot"))
    assert backend.posted == []
    assert brain.timings[0].extra.get("error") == SCREENSHOT_NEEDS_DRIVE.format(mode="Private")


# ------------------------------------------- provider empty-stream resilience


def _sse(*events: dict) -> str:
    return "".join(f"data: {json.dumps(ev)}\n\n" for ev in events) + "data: [DONE]\n\n"


def _empty_stream(completion_tokens: int = 61) -> str:
    return _sse(
        {"choices": [{"delta": {"role": "assistant", "content": ""}}]},
        {"choices": [{"delta": {"content": ""}, "finish_reason": "stop"}]},
        {
            "choices": [],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": completion_tokens,
                "total_tokens": 100 + completion_tokens,
                "completion_tokens_details": {"reasoning_tokens": completion_tokens},
            },
        },
    )


def _text_stream(text: str, *, completion_tokens: int = 12) -> str:
    return _sse(
        {"choices": [{"delta": {"role": "assistant", "content": text}}]},
        {"choices": [{"delta": {}, "finish_reason": "stop"}]},
        {
            "choices": [],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": completion_tokens,
                "total_tokens": 100 + completion_tokens,
            },
        },
    )


def _collect(monkeypatch, bodies, *, model: str = "test", key: str | None = None):
    requests: list[dict] = []

    def reply(request: httpx.Request) -> httpx.Response:
        requests.append(json.loads(request.content))
        body = bodies.pop(0) if bodies else _sse()
        return httpx.Response(200, text=body, headers={"content-type": "text/event-stream"})

    provider = OpenAICompatibleProvider(model, key, "https://gateway.example/v1", vendor="custom")

    async def run():
        async with httpx.AsyncClient(transport=httpx.MockTransport(reply)) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            out = [piece async for piece in provider.stream([Message("user", "hello")])]
        return out

    return asyncio.run(run()), provider, requests


def test_empty_stream_with_reasoning_tokens_is_retried_once(monkeypatch):
    out, provider, requests = _collect(
        monkeypatch,
        [_empty_stream(61), _text_stream("press cmd+shift+3\n", completion_tokens=20)],
    )
    assert out == ["press cmd+shift+3\n"]
    assert len(requests) == 2
    assert requests[0] == requests[1]
    assert requests[0]["stream"] is True
    assert provider.timing.output_tokens == 20
    assert provider.timing.first_token_at is not None
    assert provider.timing.done_at is not None


def test_reasoning_content_is_never_executed_and_retry_recovers(monkeypatch):
    reasoning_only = _sse(
        {
            "choices": [
                {
                    "delta": {
                        "role": "assistant",
                        "content": "",
                        "reasoning_content": "I should press cmd+shift+3 and then done",
                    }
                }
            ]
        },
        {"choices": [{"delta": {"content": ""}, "finish_reason": "stop"}]},
        {"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 9}},
    )
    out, _, requests = _collect(monkeypatch, [reasoning_only, _text_stream('done "ok"\n')])
    assert out == ['done "ok"\n']
    assert len(requests) == 2


def test_a_stream_with_text_is_not_retried(monkeypatch):
    out, _, requests = _collect(monkeypatch, [_text_stream('done "ok"\n')])
    assert out == ['done "ok"\n']
    assert len(requests) == 1


@pytest.mark.parametrize(
    "body",
    [
        "data: [DONE]\n\n",
        _sse({"choices": [], "usage": {"prompt_tokens": 7}}),
        _sse({"choices": [{"delta": {"role": "assistant"}}]}),
        _sse({"choices": [{"delta": {"content": ""}, "finish_reason": "stop"}]}),
        _sse(
            {"choices": [{"delta": {"content": ""}, "finish_reason": "stop"}]},
            {"choices": [], "usage": {"prompt_tokens": 7, "completion_tokens": 0}},
        ),
        _sse(
            {"choices": [{"delta": {"content": ""}, "finish_reason": "length"}]},
            {"choices": [], "usage": {"prompt_tokens": 7, "completion_tokens": 50}},
        ),
    ],
)
def test_empty_stream_without_billed_stop_is_not_retried(monkeypatch, body):
    out, _, requests = _collect(monkeypatch, [body])
    assert out == []
    assert len(requests) == 1


def test_brain_recovers_after_one_empty_stream_without_another_turn(monkeypatch):
    brain, _, backend, _ = make("", verify_done=False)
    brain.provider = OpenAICompatibleProvider("test", None, "https://gateway.example/v1", vendor="custom")
    requests: list[dict] = []
    bodies = [_empty_stream(), _text_stream('done "recovered"\n')]

    def reply(request):
        requests.append(json.loads(request.content))
        return httpx.Response(200, text=bodies.pop(0), headers={"content-type": "text/event-stream"})

    async def run():
        async with httpx.AsyncClient(transport=httpx.MockTransport(reply)) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            return await brain.run("open the report")

    result = asyncio.run(run())
    assert len(requests) == 2
    assert result.status == "done"
    assert result.summary == "recovered"
    assert result.commands == 1
    assert backend.posted == []


def test_two_empty_reasoning_streams_stop_honestly_with_no_actions_or_false_done(monkeypatch):
    brain, _, backend, _ = make("", verify_done=False)
    brain.provider = OpenAICompatibleProvider("test", None, "https://gateway.example/v1", vendor="custom")
    requests: list[dict] = []

    def reply(request):
        requests.append(json.loads(request.content))
        return httpx.Response(200, text=_empty_stream(), headers={"content-type": "text/event-stream"})

    async def run():
        async with httpx.AsyncClient(transport=httpx.MockTransport(reply)) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            return await brain.run("open the report")

    result = asyncio.run(run())
    assert len(requests) == 2, "one bounded retry, never a loop"
    assert result.status == "error"
    assert result.error == "the planner returned no text"
    assert result.failed_model == "custom:test"
    assert result.commands == 0
    assert backend.posted == []
