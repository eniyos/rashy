import asyncio
import json
from unittest.mock import patch

import httpx
import pytest

from rashy.cli import main, serve_notes
from rashy.config import Config, ConfigError, load_config
from rashy.providers import get_provider
from rashy.providers.base import Message
from rashy.providers.openai_compatible import OpenAICompatibleProvider
from rashy.safety.egress import is_local


@pytest.fixture(autouse=True)
def isolated_env(monkeypatch):
    for name in (
        "RASHY_CUSTOM_BASE_URL",
        "RASHY_PROVIDER",
        "RASHY_CUSTOM_API_KEY",
        "OPENAI_COMPATIBLE_API_KEY",
        "RASHY_ALLOW_CLEARTEXT_BASE_URL",
        "RASHY_APP_KEYS",
    ):
        monkeypatch.delenv(name, raising=False)


def test_custom_config_round_trip(tmp_path, monkeypatch):
    path = tmp_path / "config.toml"
    path.write_text(
        'provider = "custom:local/model:latest"\n'
        '[base_urls]\ncustom = " http://127.0.0.1:8000/api/v1/// "\n'
        '[keys]\ncustom = "TEST_CUSTOM_TOKEN"\n',
        encoding="utf-8",
    )
    monkeypatch.setenv("TEST_CUSTOM_TOKEN", "fixture-token")
    cfg = load_config(path)
    p = get_provider(cfg.provider, cfg)
    assert isinstance(p, OpenAICompatibleProvider)
    assert p.model == "local/model:latest"
    assert p.name == "custom:local/model:latest"
    assert p.base_url == "http://127.0.0.1:8000/api/v1"
    assert p.headers()["authorization"] == "Bearer fixture-token"
    assert is_local("provider", cfg.provider, cfg)
    assert cfg.decider == "local"

    monkeypatch.setenv("RASHY_CUSTOM_BASE_URL", "https://gateway.example/api/v1/")
    monkeypatch.setenv("RASHY_PROVIDER", "custom:env-model")
    cfg = load_config(path)
    assert cfg.provider == "custom:env-model"
    assert not is_local("provider", cfg.provider, cfg)

    monkeypatch.setenv("RASHY_APP_KEYS", "")
    cfg = load_config(path, app_provider="custom:app-model")
    p = get_provider(cfg.provider, cfg)
    assert p.model == "app-model"
    assert p.base_url == "https://gateway.example/api/v1"
    assert "authorization" not in p.headers()
    assert all("model custom:app-model needs" not in note for note in serve_notes(cfg))
    monkeypatch.setenv("RASHY_CUSTOM_API_KEY", "app-fixture-token")
    assert get_provider(cfg.provider, cfg).headers()["authorization"] == "Bearer app-fixture-token"


@pytest.mark.parametrize(
    ("url", "error"),
    [
        ("", "needs a base URL"),
        ("  \t ", "needs a base URL"),
        ("localhost:8000/v1", "must be an http:// or https:// URL"),
        ("https://localhost:99999/v1", "not a valid URL"),
        ("https://user:password@localhost/v1", "must not contain credentials"),
        ("https://localhost/v1?foo=bar", "a query, or a fragment"),
        ("https://localhost/v1#", "a query, or a fragment"),
        ("http://gateway.example/v1", "uses cleartext http://"),
    ],
)
def test_custom_base_url_errors(url, error):
    with pytest.raises(ConfigError, match=error):
        get_provider("custom:model", Config(base_urls={"custom": url}))


def test_custom_missing_model_and_serve_error(tmp_path, capsys):
    with pytest.raises(ConfigError, match="needs a model"):
        get_provider("custom:  ")
    path = tmp_path / "config.toml"
    path.write_text('provider = "custom:model"\n', encoding="utf-8")
    assert main(["serve", "--config", str(path)]) == 2
    assert "custom provider needs a base URL" in capsys.readouterr().err


@pytest.mark.parametrize("key", [None, "fixture-token"])
def test_custom_stream(key, monkeypatch):
    monkeypatch.setenv("RASHY_CUSTOM_BASE_URL", " http://[::1]:8000/api/v1/ ")
    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", "unrelated-fixture-token")
    if key is not None:
        monkeypatch.setenv("RASHY_CUSTOM_API_KEY", key)
    p = get_provider("custom:org/model:latest")

    def handle(request):
        assert str(request.url) == "http://[::1]:8000/api/v1/chat/completions"
        assert request.headers.get("authorization") == (f"Bearer {key}" if key else None)
        body = json.loads(request.content)
        assert body["model"] == "org/model:latest"
        assert body["stream"] is True
        return httpx.Response(
            200,
            headers={"content-type": "text/event-stream"},
            text='data: {"choices":[{"delta":{"content":"hello"}}]}\n\ndata: [DONE]\n\n',
        )

    async def collect():
        async with httpx.AsyncClient(transport=httpx.MockTransport(handle)) as client:
            with patch("rashy.providers._http.client", return_value=client):
                return [text async for text in p.stream([Message("user", "hi")])]

    assert asyncio.run(collect()) == ["hello"]
