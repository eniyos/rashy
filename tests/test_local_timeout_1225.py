"""public #1225: a model on this computer gets time to read a screenshot.

On a modest GPU a local vision model can need over a minute before its first
token for a 1920 px screenshot; the provider read timeout was 60 s for every
server. A loopback server now gets LOCAL_TIMEOUT (the task's own time limit
still ends a long run).

No network: the HTTP clients are only built, the planner is a fake.
"""

import asyncio

import pytest

from rashy.providers import _http
from rashy.providers._http import DEFAULT_TIMEOUT, LOCAL_TIMEOUT, timeout_for


@pytest.mark.parametrize(
    "url", ["http://127.0.0.1:11434/v1", "http://localhost:1234/v1/chat", "http://[::1]:8000/v1", "http://127.0.0.2:9"]
)
def test_a_loopback_server_gets_the_local_timeout(url):
    assert timeout_for(url) == LOCAL_TIMEOUT
    assert LOCAL_TIMEOUT.read > DEFAULT_TIMEOUT.read >= 60


@pytest.mark.parametrize("url", ["https://openrouter.ai/api/v1", "http://gpu-box.lan:11434/v1", "", "not a url"])
def test_anything_else_keeps_the_default(url):
    assert timeout_for(url) == DEFAULT_TIMEOUT


def test_the_pooled_client_uses_it():
    async def run():
        try:
            local = _http.client("http://127.0.0.1:11434")
            remote = _http.client("https://openrouter.ai")
            return local.timeout.read, remote.timeout.read
        finally:
            await _http.aclose_all()

    assert asyncio.run(run()) == (LOCAL_TIMEOUT.read, DEFAULT_TIMEOUT.read)
