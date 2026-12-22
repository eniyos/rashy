"""A stream can have valid events and still give the planner no text (#832).

The brain now plans that turn once more with extra output room (a reasoning
model can spend max_tokens before writing anything); a second empty reply ends
the task with a clear error."""

import asyncio
import json

import httpx
import pytest

from rashy.providers import _http
from rashy.providers.openai_compatible import OpenAICompatibleProvider
from test_brain import make

ROLE = 'data: {"choices":[{"delta":{"role":"assistant"}}]}\n\n'
BLANK = 'data: {"choices":[{"delta":{"content":" \\t\\n"}}]}\n\n'
COMMAND = 'data: {"choices":[{"delta":{"content":"done \\"ready\\""}}]}\n\n'
USAGE = 'data: {"choices":[],"usage":{"prompt_tokens":7}}\n\n'
EMPTY_AT_LIMIT = 'data: {"choices":[{"delta":{},"finish_reason":"length"}]}\n\n'
END = "data: [DONE]\n\n"


def plan(monkeypatch, body, *, stop=False):
    brain, _, backend, _ = make("", verify_done=False)
    brain.provider = OpenAICompatibleProvider("test", None, "https://example.invalid")
    requests = []

    def reply(request):
        requests.append(request)
        if stop:
            brain.killswitch.trigger("user stop")
        return httpx.Response(200, text=body, headers={"content-type": "text/event-stream"})

    async def run():
        async with httpx.AsyncClient(transport=httpx.MockTransport(reply)) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            return await brain.run("read the label")

    result = asyncio.run(run())
    assert not backend.posted
    return result, requests


@pytest.mark.parametrize("body", [END, USAGE, ROLE + END, BLANK + BLANK + END, EMPTY_AT_LIMIT])
def test_empty_plan_is_retried_once_then_stops_with_the_reason(monkeypatch, body):
    result, requests = plan(monkeypatch, body)
    assert len(requests) == 2, "one retry for an empty reply"
    assert result.status == "error" and result.failed_model == "openai-compatible:test"
    assert result.error == "the planner returned no text after one retry"
    assert result.commands == 0
    first, second = (json.loads(r.content) for r in requests)
    assert first["max_tokens"] == 600 and second["max_tokens"] > first["max_tokens"]


def test_text_can_follow_a_role_and_whitespace_and_end_with_usage(monkeypatch):
    result, requests = plan(monkeypatch, ROLE + BLANK + COMMAND + USAGE + END)
    assert len(requests) == 1
    assert result.status == "done" and result.commands == 1 and result.summary == "ready"


def test_an_empty_reply_then_a_command_line_finishes_the_same_turn(monkeypatch):
    brain, _, backend, _ = make("", verify_done=False)
    brain.provider = OpenAICompatibleProvider("test", None, "https://example.invalid")
    requests = []
    replies = [END, ROLE + BLANK + COMMAND + END]

    def reply(request):
        requests.append(request)
        return httpx.Response(200, text=replies[len(requests) - 1], headers={"content-type": "text/event-stream"})

    async def run():
        async with httpx.AsyncClient(transport=httpx.MockTransport(reply)) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            return await brain.run("read the label")

    result = asyncio.run(run())
    assert len(requests) == 2 and result.status == "done" and result.summary == "ready"
    assert result.turns == 1
    retry = json.loads(requests[1].content)
    first = json.loads(requests[0].content)
    assert retry["max_tokens"] == first["max_tokens"] + 512
    text = retry["messages"][-1]["content"][-1]["text"]
    assert "Turn 1 of 3" in text
    assert "Your last reply was empty" in text


def test_stopping_before_the_first_token_is_not_a_model_failure(monkeypatch):
    result, requests = plan(monkeypatch, END, stop=True)
    assert len(requests) == 1
    assert result.status == "stopped" and result.summary == "user stop"
    assert not result.failed_model
