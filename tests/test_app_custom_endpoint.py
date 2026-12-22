"""The app's Custom endpoint contract against the brain.

The app's Custom endpoint is a thin Swift preset over the brain's built-in
openai-compatible vendor. The app launches the brain with
`--app-provider openai-compatible:<model>` and puts
`RASHY_OPENAI_COMPATIBLE_BASE_URL`, `OPENAI_COMPATIBLE_API_KEY` (only when the
Keychain has a key) and `RASHY_PROVIDER` in the child environment. No
production Python code was added for it; these tests lock the brain behaviour
the app relies on.
"""

from __future__ import annotations

import asyncio
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from rashy.cli import build_parser, serve_notes
from rashy.config import Config, check_base_url, load_config
from rashy.providers import get_provider
from rashy.providers.base import Frame, Message, ProviderError
from rashy.providers.openai_compatible import OpenAICompatibleProvider
from rashy.safety.egress import is_local

BAD_KEY = "sk-" + "secret-" + "1234567890"  # synthetic key shape, built at runtime

ENV_NAMES = (
    "RASHY_OPENAI_COMPATIBLE_BASE_URL",
    "RASHY_PROVIDER",
    "OPENAI_COMPATIBLE_API_KEY",
    "RASHY_APP_KEYS",
    "RASHY_ALLOW_CLEARTEXT_BASE_URL",
    "OPENAI_API_KEY",
    "RASHY_DECIDER",
    "RASHY_STT",
)


@pytest.fixture(autouse=True)
def clean_env(monkeypatch):
    for name in ENV_NAMES:
        monkeypatch.delenv(name, raising=False)


def app_env(monkeypatch, *, base="https://api.gmi-serving.com/v1/", model="openai/gpt-6.3-astra", key="test-token"):
    spec = f"openai-compatible:{model}"
    monkeypatch.setenv("RASHY_OPENAI_COMPATIBLE_BASE_URL", base)
    monkeypatch.setenv("RASHY_PROVIDER", spec)
    monkeypatch.setenv("RASHY_APP_KEYS", "OPENAI_COMPATIBLE_API_KEY" if key is not None else "")
    if key is not None:
        monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", key)
    return spec


def config_file(tmp_path, text=""):
    path = tmp_path / "config.toml"
    path.write_text(text)
    return path


def test_app_launch_contract_reaches_the_openai_compatible_vendor(tmp_path, monkeypatch):
    spec = app_env(monkeypatch)
    cfg = load_config(config_file(tmp_path), app_provider=spec)
    assert cfg.provider == spec
    p = get_provider(cfg.provider, cfg)
    assert isinstance(p, OpenAICompatibleProvider)
    assert p.name == "openai-compatible:openai/gpt-6.3-astra"
    assert p.model == "openai/gpt-6.3-astra"
    assert p.base_url == "https://api.gmi-serving.com/v1"  # trailing slash stripped
    assert p.headers()["authorization"] == "Bearer test-token"


def test_rashy_provider_keeps_the_app_model_over_a_config_file(tmp_path, monkeypatch):
    spec = app_env(monkeypatch)
    for provider in ("openrouter:google/gemini-3.1-flash-lite", "openai-compatible:from-config"):
        path = config_file(tmp_path, f'provider = "{provider}"\n')
        cfg = load_config(path, app_provider=spec)
        assert cfg.provider == spec
    # Without the app's RASHY_PROVIDER a same-vendor config model wins while
    # the app's base URL still applies: the gap the child environment closes.
    path = config_file(tmp_path, 'provider = "openai-compatible:from-config"\n')
    monkeypatch.delenv("RASHY_PROVIDER")
    cfg = load_config(path, app_provider=spec)
    assert cfg.provider == "openai-compatible:from-config"
    p = get_provider(cfg.provider, cfg)
    assert p.model == "from-config"
    assert p.base_url == "https://api.gmi-serving.com/v1"


def test_missing_key_is_keyless_and_a_named_key_env_falls_back(tmp_path, monkeypatch):
    spec = app_env(monkeypatch, key=None)
    cfg = load_config(config_file(tmp_path), app_provider=spec)
    p = get_provider(cfg.provider, cfg)
    assert "authorization" not in p.headers()
    # The built-in vendor is keyless in the CLI; the app surfaces remote key
    # state itself, so the brain never reports a missing model key for it.
    notes = serve_notes(cfg)
    assert not any(note.startswith(f"model {spec} needs") for note in notes)

    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", "test-token")
    monkeypatch.setenv("RASHY_APP_KEYS", "OPENAI_COMPATIBLE_API_KEY")
    path = config_file(tmp_path, '[keys]\nopenai-compatible = "OTHER"\n')
    cfg2 = load_config(path, app_provider=spec)
    assert get_provider(cfg2.provider, cfg2).headers()["authorization"] == "Bearer test-token"
    monkeypatch.setenv("OTHER", "other-token")
    cfg3 = load_config(path, app_provider=spec)
    assert get_provider(cfg3.provider, cfg3).headers()["authorization"] == "Bearer other-token"


def test_base_url_rules_match_the_app_validation(monkeypatch):
    check_base_url("openai-compatible", "https://api.gmi-serving.com/v1")
    check_base_url("openai-compatible", "http://127.0.0.1:8000/v1")
    check_base_url("openai-compatible", "http://[::1]:8000/v1")
    with pytest.raises(ValueError, match="must not contain credentials"):
        check_base_url("openai-compatible", "https://user:secret@example.com/v1")
    with pytest.raises(ValueError, match="uses cleartext http://"):
        check_base_url("openai-compatible", "http://gpu.example/v1")
    monkeypatch.setenv("RASHY_ALLOW_CLEARTEXT_BASE_URL", "1")
    check_base_url("openai-compatible", "http://gpu.example/v1")
    with pytest.raises(ValueError, match="must be an http:// or https:// URL"):
        check_base_url("openai-compatible", "ftp://example.com/v1")


def test_loopback_keeps_the_safety_check_local_and_remote_keeps_hosted_defaults(tmp_path, monkeypatch):
    path = config_file(tmp_path)
    loop_spec = app_env(monkeypatch, base="http://127.0.0.1:8000/v1/", model="mock-vision")
    local_cfg = load_config(path, app_provider=loop_spec)
    assert local_cfg.provider == loop_spec
    assert is_local("provider", local_cfg.provider, local_cfg)
    assert local_cfg.decider == "local" and local_cfg.stt == "off"
    assert len(local_cfg.kept_local) == 2

    remote_spec = app_env(monkeypatch, base="https://api.gmi-serving.com/v1/", model="openai/gpt-6.3-astra")
    remote_cfg = load_config(path, app_provider=remote_spec)
    assert remote_cfg.provider == remote_spec
    assert not is_local("provider", remote_cfg.provider, remote_cfg)
    assert remote_cfg.decider == Config().decider
    assert remote_cfg.stt == Config().stt
    assert remote_cfg.kept_local == []


class MockOpenAI:
    """A local OpenAI-compatible server: /v1/chat/completions SSE replies."""

    def __init__(self):
        self.requests = []
        self.mode = "ok"
        owner = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                length = int(self.headers.get("content-length", "0"))
                body = json.loads(self.rfile.read(length) or b"{}")
                owner.requests.append({"path": self.path, "headers": dict(self.headers), "body": body})
                if owner.mode == "401":
                    self.send_response(401)
                    payload = json.dumps({"error": {"message": f"bad credential {BAD_KEY}"}}).encode()
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                    return
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.end_headers()
                if owner.mode == "error-event":
                    self.wfile.write(b'data: {"error": {"message": "bad key ' + BAD_KEY.encode() + b'"}}\n\n')
                    self.wfile.flush()
                    return
                if owner.mode == "empty-stop":
                    self.wfile.write(
                        b'data: {"choices": [{"delta": {}, "finish_reason": "stop"}], '
                        b'"usage": {"prompt_tokens": 4, "completion_tokens": 0}}\n\n'
                    )
                    self.wfile.write(b"data: [DONE]\n\n")
                    self.wfile.flush()
                    return
                self.wfile.write(b'data: {"choices": [{"delta": {"content": "done "}}]}\n\n')
                self.wfile.flush()
                self.wfile.write(b'data: {"choices": [{"delta": {"content": "opened Notes"}}]}\n\n')
                self.wfile.write(
                    b'data: {"choices": [{"delta": {}, "finish_reason": "stop"}], '
                    b'"usage": {"prompt_tokens": 12, "completion_tokens": 3}}\n\n'
                )
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


@pytest.mark.parametrize(("mode", "expected"), [("ok", ["done ", "opened Notes"]), ("empty-stop", [])])
def test_streaming_against_a_local_mock_server(tmp_path, monkeypatch, mode, expected):
    mock = MockOpenAI()
    try:
        spec = app_env(monkeypatch, base=f"http://127.0.0.1:{mock.port}/v1/", model="mock-vision")
        mock.mode = mode
        cfg = load_config(config_file(tmp_path), app_provider=spec)
        p = get_provider(cfg.provider, cfg)
        frame = Frame(b"jpeg-bytes", 64, 32, 0.5)

        async def collect():
            return [text async for text in p.stream([Message("user", "open the notes")], images=[frame])]

        assert asyncio.run(collect()) == expected
        request = mock.requests[-1]
        assert request["path"] == "/v1/chat/completions"
        assert request["headers"]["authorization"] == "Bearer test-token"
        body = request["body"]
        assert body["model"] == "mock-vision" and body["stream"] is True
        parts = body["messages"][-1]["content"]
        assert parts[0]["type"] == "image_url" and parts[0]["image_url"]["url"].startswith("data:image/jpeg;base64,")
        assert parts[-1] == {"type": "text", "text": "open the notes"}
    finally:
        mock.close()


def test_stream_errors_are_scrubbed(tmp_path, monkeypatch):
    mock = MockOpenAI()
    try:
        spec = app_env(monkeypatch, base=f"http://127.0.0.1:{mock.port}/v1", key=BAD_KEY)
        cfg = load_config(config_file(tmp_path), app_provider=spec)
        p = get_provider(cfg.provider, cfg)

        async def collect():
            return [text async for text in p.stream([Message("user", "hi")])]

        mock.mode = "error-event"
        with pytest.raises(ProviderError) as caught:
            asyncio.run(collect())
        assert "bad key" in str(caught.value)
        assert "sk-secret" not in str(caught.value)

        mock.mode = "401"
        with pytest.raises(ProviderError) as caught:
            asyncio.run(collect())
        text = str(caught.value)
        assert text.startswith("HTTP 401 from 127.0.0.1:")
        assert "bad credential" in text and "sk-secret" not in text
    finally:
        mock.close()


def test_serve_logs_the_openai_compatible_provider(tmp_path, monkeypatch, capsys):
    path = config_file(tmp_path)
    monkeypatch.setenv("RASHY_OPENAI_COMPATIBLE_BASE_URL", "http://127.0.0.1:8123/v1")
    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", "test-token")
    monkeypatch.setenv("RASHY_APP_KEYS", "OPENAI_COMPATIBLE_API_KEY")

    async def fake_serve(host, port, cfg, *args, **kwargs):
        pass

    monkeypatch.setattr("rashy.server.serve", fake_serve)
    args = build_parser().parse_args(
        ["serve", "--config", str(path), "--app-provider", "openai-compatible:mock-vision"]
    )
    assert args.func(args) in (None, 0)
    out = capsys.readouterr().out
    assert (
        "brain listening on ws://127.0.0.1:8765/v1/session (provider=openai-compatible:mock-vision decider=local)"
        in out
    )
    assert "model openai-compatible:mock-vision needs" not in out
