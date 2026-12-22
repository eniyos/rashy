import asyncio

import httpx
import pytest

from rashy.providers import _http
from rashy.providers.base import Message, ProviderError
from rashy.providers.openai_compatible import OpenAICompatibleProvider


def collect(monkeypatch, body: str) -> list[str]:
    async def stream():
        transport = httpx.MockTransport(lambda _: httpx.Response(200, text=body))
        async with httpx.AsyncClient(transport=transport) as client:
            monkeypatch.setattr(_http, "client", lambda base_url: client)
            provider = OpenAICompatibleProvider("test", None, "https://example.invalid")
            return [s async for s in provider.stream([Message("user", "hello")])]

    return asyncio.run(stream())


def test_comments_alone_are_not_stream_data(monkeypatch):
    with pytest.raises(ProviderError, match="sent no stream events"):
        collect(monkeypatch, ": keepalive\n\n")


def test_stream_can_finish_without_text(monkeypatch):
    assert collect(monkeypatch, "data: [DONE]\n\n") == []
    assert collect(monkeypatch, ': keepalive\n\ndata: {"usage": {"prompt_tokens": 7}}\n\n') == []


def test_multiline_event_keeps_nested_data_and_ignores_comments(monkeypatch):
    body = (
        "event: message\r\n"
        'data: {"choices": [\r\n'
        ": keepalive\r\n"
        'data: {"delta": {"content": "hello"}}\r\n'
        "data:]}\r\n\r\n"
        "data: [DONE]\r\n\r\n"
        'data: {"choices": [{"delta": {"content": "ignored"}}]}\r\n\r\n'
    )
    assert collect(monkeypatch, body) == ["hello"]


def test_blank_line_discards_incomplete_event_and_eof_keeps_last_event(monkeypatch):
    body = 'data: {"choices":\n\ndata: {"choices":\ndata: [{"delta": {"content": "last"}}]}'
    assert collect(monkeypatch, body) == ["last"]


def test_single_line_events_without_blank_separators(monkeypatch):
    body = (
        'data: {"choices": [{"delta": {"content": "one"}}]}\n'
        'data: {"choices": [{"delta": {"content": "two"}}]}\n'
        "data: [DONE]\n"
    )
    assert collect(monkeypatch, body) == ["one", "two"]


def test_bad_line_does_not_hide_next_complete_object(monkeypatch):
    body = 'data: not-json\ndata: {"choices": [{"delta": {"content": "ok"}}]}\n\n'
    assert collect(monkeypatch, body) == ["ok"]


def test_stream_yields_each_event_before_the_server_sends_the_next():
    """Streaming must not buffer the whole reply: the provider yields the
    first text while the server is still holding the connection open for
    the rest. The loopback server waits for the test to see the first chunk
    before sending the second, so a buffering implementation deadlocks."""

    async def run():
        first_seen = asyncio.Event()
        payloads = []

        async def handle(reader, writer):
            try:
                head = await reader.readuntil(b"\r\n\r\n")
                content_length = 0
                for line in head.split(b"\r\n"):
                    if line.lower().startswith(b"content-length:"):
                        content_length = int(line.split(b":", 1)[1].strip())
                if content_length:
                    await reader.readexactly(content_length)
                payloads.append(content_length)
                writer.write(
                    b"HTTP/1.1 200 OK\r\n"
                    b"Content-Type: text/event-stream\r\n"
                    b"Transfer-Encoding: chunked\r\n"
                    b"Connection: close\r\n\r\n"
                )
                await writer.drain()

                def chunk(data: bytes):
                    return f"{len(data):x}\r\n".encode() + data + b"\r\n"

                writer.write(chunk(b'data: {"choices":[{"delta":{"content":"first"}}]}\n\n'))
                await writer.drain()
                await asyncio.wait_for(first_seen.wait(), timeout=4)
                writer.write(chunk(b'data: {"choices":[{"delta":{"content":"second"}}]}\n\n'))
                writer.write(chunk(b"data: [DONE]\n\n"))
                writer.write(b"0\r\n\r\n")
                await writer.drain()
            finally:
                writer.close()
                await writer.wait_closed()

        server = await asyncio.start_server(handle, "127.0.0.1", 0)
        port = server.sockets[0].getsockname()[1]
        seen = []

        async def bounded():
            async with asyncio.timeout(5):
                provider = OpenAICompatibleProvider("test", None, f"http://127.0.0.1:{port}")
                async for text in provider.stream([Message("user", "hello")]):
                    seen.append(text)
                    if text == "first":
                        first_seen.set()

        try:
            await bounded()
        finally:
            server.close()
            await server.wait_closed()
            await _http.aclose_all()
        return seen, payloads

    seen, payloads = asyncio.run(run())
    assert seen == ["first", "second"]
    assert payloads and payloads[0] > 0
