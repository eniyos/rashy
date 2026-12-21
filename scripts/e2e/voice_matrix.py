#!/usr/bin/env python3
"""Headless end-to-end voice-command matrix for Rashy (scripts/e2e).

Feeds realistic user utterances through the real pieces of the voice pipeline
without a microphone or a real app:

    instant parser -> Hub/Session/Brain (real planner loop, safety gate,
    dispatch) -> scripted (or live custom-endpoint) planner -> WebSocket ->
    HeadlessMac (a simulated Mac client, see headless_mac.py)

Headless suite (default): deterministic, offline (non-loopback sockets and
DNS are blocked), one scripted planner per case. Instantly matched requests
must never call the planner.

Live probes (`--suite live`): a small, capped number of real planner calls
(default 10) against the user's configured custom endpoint, read from the
installed app's defaults (`customEndpoint.baseURL` / `.model`) and its key
from RASHY_CUSTOM_API_KEY or GMI_API_KEY. Keys and the base URL are never
printed or written to results.

Usage:
    .venv/bin/python scripts/e2e/voice_matrix.py
    .venv/bin/python scripts/e2e/voice_matrix.py --strict --json out.json --md out.md
    .venv/bin/python scripts/e2e/voice_matrix.py --suite live --live-budget 10
    .venv/bin/python scripts/e2e/voice_matrix.py --suite all --case open-notes
    .venv/bin/python scripts/e2e/voice_matrix.py --system-probe
    .venv/bin/python scripts/e2e/voice_matrix.py --app-selftest /tmp/rashy-selftest

Exit codes: 0 all selected cases passed (or only non-strict failures without
--strict); 1 with --strict when any headless case fails; 2 setup error.
"""

from __future__ import annotations

import argparse
import asyncio
import ctypes
import ctypes.util
import json
import os
import plistlib
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
TESTS_DIR = REPO_ROOT / "tests"
for p in (str(HERE), str(TESTS_DIR)):
    if p not in sys.path:
        sys.path.insert(0, p)


from headless_mac import (  # noqa: E402
    DISPLAY,
    HeadlessMac,
    snapshot,
)
from voice_cases import (  # noqa: E402
    CASES,
    LIVE_CASES,
    Case,
    Outcome,
)
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection  # noqa: E402

APPS_PLIST = Path.home() / "Library" / "Preferences" / "ai.rashy.app.plist"
INSTALLED_APP = Path("/Applications/Rashy.app")
SYS_APP_DIRS = (
    "/Applications",
    "/Applications/Utilities",
    "/System/Applications",
    "/System/Applications/Utilities",
    str(Path.home() / "Applications"),
)
REAL_CAPABILITIES = ["ax.query", "ax.elements", "live", "voice.out", "open.browser", "draw", "draw.visible"]


# --------------------------------------------------------------------- helpers


def _send(ws, kind: str, **data):
    return ws.send(json.dumps(dict(type=kind, data=data)))


@contextmanager
def no_external_network():
    """Block non-loopback sockets and DNS lookups while a headless case runs."""
    real_connect, real_connect_ex, real_gai = (
        socket.socket.connect,
        socket.socket.connect_ex,
        socket.getaddrinfo,
    )
    blocked: list[tuple[str, str]] = []

    def local(addr) -> bool:
        if isinstance(addr, (str, bytes)):
            return True  # AF_UNIX socket path
        host = addr[0]
        return host in ("127.0.0.1", "::1", "localhost") or str(host).startswith("127.")

    def connect(self, address):
        if self.family in (socket.AF_INET, socket.AF_INET6) and not local(address):
            blocked.append(("connect", str(address[0])))
            raise AssertionError(f"network blocked in voice_matrix: {address}")
        return real_connect(self, address)

    def connect_ex(self, address):
        if self.family in (socket.AF_INET, socket.AF_INET6) and not local(address):
            blocked.append(("connect_ex", str(address[0])))
            return 65
        return real_connect_ex(self, address)

    def getaddrinfo(host, *a, **kw):
        h = host.decode() if isinstance(host, bytes) else host
        if h is not None and h not in ("127.0.0.1", "::1", "localhost") and not str(h).startswith("127."):
            blocked.append(("dns", str(h)))
            raise socket.gaierror(f"name lookup blocked in voice_matrix: {h}")
        return real_gai(host, *a, **kw)

    socket.socket.connect = connect
    socket.socket.connect_ex = connect_ex
    socket.getaddrinfo = getaddrinfo
    try:
        yield blocked
    finally:
        socket.socket.connect = real_connect
        socket.socket.connect_ex = real_connect_ex
        socket.getaddrinfo = real_gai


@contextmanager
def patched_get_provider(factory):
    from rashy.server import session as session_mod

    original = session_mod.get_provider

    def make(spec, config=None, **kw):
        return factory(spec, config)

    session_mod.get_provider = make
    try:
        yield
    finally:
        session_mod.get_provider = original


def detect_default_browser() -> str:
    names = {"Brave Browser": "Brave Browser", "Safari": "Safari", "Google Chrome": "Google Chrome"}
    try:
        import AppKit
        import Foundation

        ws = AppKit.NSWorkspace.sharedWorkspace()
        url = Foundation.NSURL.URLWithString_("https://example.com")
        app = ws.URLForApplicationToOpenURL_(url)
        stem = Path(app.path()).stem if app and app.path() else ""
        if stem in names:
            return names[stem]
    except Exception:
        # AppKit is unavailable off macOS; use the default browser name.
        pass
    return "Brave Browser"


def _context_of(messages) -> str:
    for m in messages or []:
        if getattr(m, "role", "") == "user":
            content = getattr(m, "content", "")
            if isinstance(content, str):
                return content
    if len(messages or []) > 1:
        content = getattr(messages[1], "content", "")
        return content if isinstance(content, str) else ""
    return ""


def _task_line(context: str) -> str:
    for line in context.splitlines():
        if line.startswith("Task:"):
            return line[:300]
    return (context.splitlines()[0] if context else "")[:300]


# --------------------------------------------------------------------- planners


class ScriptedPlanner:
    """Deterministic planner: one scripted reply per turn (like providers/fake)."""

    name = "fake:scripted"
    timing = None
    supports_images = True
    supports_audio_in = False

    def __init__(self, turns) -> None:
        self.turns = list(turns)
        self.call_log: list[dict] = []
        self.overrun = False

    async def warm(self):
        return None

    async def stream(self, messages, *, images=(), tools=(), max_tokens=800):
        context = _context_of(messages)
        idx = len(self.call_log)
        if idx < len(self.turns):
            text = self.turns[idx]
        else:
            self.overrun = True
            text = 'done "no more scripted turns"\n'
        self.call_log.append(
            dict(
                turn=idx + 1,
                task=_task_line(context),
                context_tail=context[-1500:],
                output=text[:1200],
                images=len(images),
            )
        )
        for i in range(0, len(text), 18):
            yield text[i : i + 18]


class Budget:
    def __init__(self, total: int) -> None:
        self.total = total
        self.used = 0
        self.skipped = 0

    @property
    def remaining(self) -> int:
        return self.total - self.used


class BudgetedProvider:
    """Wraps a real provider: caps calls by a shared budget and records metadata (never keys)."""

    supports_images = True
    supports_audio_in = False

    def __init__(self, inner, budget: Budget) -> None:
        self.inner = inner
        self.budget = budget
        self.name = getattr(inner, "name", "custom")
        self.timing = None
        self.call_log: list[dict] = []
        self._counter = 0

    async def warm(self):
        return None

    async def stream(self, messages, *, images=(), tools=(), max_tokens=800):
        self._counter += 1
        context = _context_of(messages)
        if self.budget.remaining <= 0:
            self.budget.skipped += 1
            self.call_log.append(dict(turn=self._counter, skipped="budget", task=_task_line(context)))
            yield 'done "live probe budget reached"\n'
            return
        self.budget.used += 1
        start = time.monotonic()
        meta = dict(turn=self._counter, task=_task_line(context), context_tail=context[-1200:], images=len(images))
        chunks: list[str] = []
        try:
            async for piece in self.inner.stream(messages, images=images, tools=tools, max_tokens=max_tokens):
                chunks.append(piece)
                yield piece
        finally:
            meta["duration_s"] = round(time.monotonic() - start, 2)
            meta["output"] = "".join(chunks)[:1200]
            timing = getattr(self.inner, "timing", None)
            if timing is not None:
                meta["input_tokens"] = getattr(timing, "input_tokens", None)
                meta["output_tokens"] = getattr(timing, "output_tokens", None)
            self.call_log.append(meta)


# --------------------------------------------------------------------- runner


async def _run_case_async(
    case: Case, *, live_ctx: dict | None = None, default_browser: str = "Brave Browser", data_dir: str = ""
) -> dict:
    from rashy.config import Config
    from rashy.server import Hub
    from rashy.server import session as session_mod

    HEADER = session_mod.HEADER

    live = live_ctx is not None
    case_mode = case.mode
    if live:
        case_mode = live_ctx.get("mode") or case.mode
    mac = HeadlessMac(
        front=case.front,
        mode=case_mode,
        running=case.running,
        default_browser=default_browser,
        page_scrolls=case.page_scrolls,
        start_url=case.start_url,
        start_tabs=case.start_tabs,
        docs=case.docs,
        draft_body=case.draft_body,
    )
    t0 = time.monotonic()

    def now() -> float:
        return time.monotonic() - t0

    errors: list[str] = []
    says: list[str] = []
    last_cmd_id: str | None = None
    confirmations: list[str] = []
    confirm_reasons: list[str] = []
    safety: list[dict] = []
    titles: list[str] = []
    labels: list[str] = []
    events: list[str] = []
    states: list[str] = []
    state_by_title: dict[str, str] = {}
    seq = 0
    timed_out = False
    timed_out_msg = ""
    exc_text = ""
    env = {}

    if live:
        cfg = Config(
            provider=f"custom:{live_ctx['model']}",
            decider="local",
            stt="fake:search",
            max_turns=case.max_turns,
            app_response_timeout_s=0.8,
            data_dir=data_dir,
        )
    else:
        env["OPENAI_API_KEY"] = os.environ.get("OPENAI_API_KEY") or "test-key-not-used"
        cfg = Config(
            provider="openai:gpt-6-luna",
            decider="local",
            stt="fake:search",
            max_turns=case.max_turns,
            app_response_timeout_s=1.0,
            data_dir=data_dir,
        )
    saved_env = {k: os.environ.get(k) for k in env}
    for k, v in env.items():
        os.environ[k] = v
    try:
        hub = Hub(cfg, owner_token=APP_OWNER_TOKEN)
        with socket_dir() as tmp:
            async with ws_connection(hub.websocket, tmp + "/ws") as ws:
                await _send(
                    ws,
                    "session.create",
                    mode=case_mode,
                    modes=["dry-run", "background", "drive"],
                    drive_consent=True,
                    capabilities=REAL_CAPABILITIES,
                    platform="macos",
                    capture="screen",
                    **owner_fields(),
                    displays=[DISPLAY],
                )
                async with asyncio.timeout(5):
                    while not hub.sessions:
                        await asyncio.sleep(0.01)
                s = next(iter(hub.sessions))

                def state_fields() -> dict:
                    """The client.state a real Mac session sends: the front app
                    and its bundle id, plus the focused AX element (with the
                    last command that had run when it was read, `after_cmd`)."""
                    fields: dict = dict(held=[], frontmost_app=mac.front)
                    bundle = mac.bundle_id(mac.front)
                    if bundle:
                        fields["frontmost_bundle"] = bundle
                    focus = mac.ax_focus()
                    if focus is not None:
                        f = dict(focus)
                        if last_cmd_id is not None:
                            f["after_cmd"] = last_cmd_id
                        fields["ax_focus"] = f
                    if case.locked:
                        fields["frames_unavailable"] = "screen_locked"
                    return fields

                async def show() -> None:
                    nonlocal seq
                    seq += 1
                    at = now()
                    await ws.send(HEADER.pack(1, at, seq) + mac.jpeg())
                    await _send(ws, "media.frame.meta", seq=seq, display=7, captured=at)
                    await _send(ws, "client.state", **state_fields())

                if case.locked:
                    # A locked Mac delivers no screen frames: report why and
                    # never send a frame (RASH-37 L1).
                    await _send(ws, "client.state", **state_fields())
                else:
                    await show()
                    await s.ring.wait_first()

                async def loop() -> None:
                    nonlocal last_cmd_id
                    while s.job is None:
                        await asyncio.sleep(0.01)
                    quiet = 0.0
                    # The real client republishes state every 0.5 s (its 0.5 s
                    # timer); a focus report only counts once it is newer than
                    # the brain's 1.2 s trust lag after a focus-moving line.
                    next_state = time.monotonic() + 0.4
                    while True:
                        try:
                            raw = await asyncio.wait_for(ws.recv(), 0.05)
                        except TimeoutError:
                            if time.monotonic() >= next_state:
                                await _send(ws, "client.state", **state_fields())
                                next_state = time.monotonic() + 0.5
                            if s.job.done():
                                quiet += 0.05
                                if quiet >= 0.5:
                                    return
                            continue
                        quiet = 0.0
                        next_state = time.monotonic() + 0.5
                        if isinstance(raw, bytes):
                            continue
                        event = json.loads(raw)
                        et = event["type"]
                        d = event["data"]
                        events.append(et)
                        if et == "error":
                            errors.append(d.get("message", ""))
                        elif et == "say":
                            says.append(d.get("text", ""))
                        elif et == "confirm.request":
                            confirmations.append(d.get("summary") or d.get("line") or "?")
                            await _send(
                                ws,
                                "confirm.reply",
                                confirm_id=d["confirm_id"],
                                approved=(case.confirm == "approve"),
                            )
                        elif et == "computer.safety.finished":
                            rec = dict(
                                cmd_id=d.get("cmd_id"),
                                outcome=d.get("outcome"),
                                reason=d.get("reason"),
                                risk=d.get("risk"),
                            )
                            safety.append(rec)
                            if d.get("outcome") == "confirm" and d.get("reason"):
                                confirm_reasons.append(d["reason"])
                        elif et == "task.updated":
                            title = d.get("title", "")
                            titles.append(title)
                            st = d.get("state", "none")
                            state_by_title[title] = st
                            states.append(st)
                        elif et == "computer.label.updated":
                            labels.append(d.get("label", ""))
                        elif et == "computer.commands":
                            for c in d["cmds"]:
                                ok, error, observed = mac.run(c["line"])
                                last_cmd_id = c["cmd_id"]
                                result = dict(cmd_id=c["cmd_id"], at=now(), ok=ok, observed=observed)
                                if error:
                                    result["error"] = error
                                await _send(ws, "computer.command.results", results=[result])
                                await asyncio.sleep(0.01)
                                if not case.locked:
                                    await show()

                request = dict(text=case.utterance, spoken=case.spoken)
                if case.pointer is not None:
                    request["pointer"] = {"x": case.pointer[0], "y": case.pointer[1]}
                await _send(ws, "input.text.append", **request)
                try:
                    async with asyncio.timeout(case.timeout_s):
                        await loop()
                except TimeoutError:
                    timed_out = True
                    timed_out_msg = f"timed out after {case.timeout_s}s; last events: {events[-12:]}"
                try:
                    await asyncio.wait_for(s.job, 1)
                except Exception:
                    if s.job is not None and not s.job.done():
                        s.job.cancel()
                if s.job is not None and not s.job.done():
                    s.job.cancel()
    except Exception as exc:
        exc_text = f"{type(exc).__name__}: {exc}"
    finally:
        for k, old in saved_env.items():
            if old is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = old

    state = state_by_title.get(case.utterance, "")
    if not state and states:
        state = states[-1]
    if not state:
        state = "none"
    if timed_out:
        errors.append(timed_out_msg)
    if exc_text:
        errors.append(exc_text)

    return dict(
        mac=mac,
        state=state,
        errors=errors,
        says=says,
        confirmations=confirmations,
        confirm_reasons=confirm_reasons,
        safety=safety,
        titles=titles,
        labels=labels,
        events=events,
        timed_out=timed_out or bool(exc_text),
        duration_ms=round((time.monotonic() - t0) * 1000, 1),
    )


def run_case(case: Case, *, live_ctx: dict | None = None, default_browser: str = "Brave Browser") -> dict:
    from contextlib import ExitStack

    live = live_ctx is not None
    planner = ScriptedPlanner(case.script) if not live else None
    blocked_net: list = []
    with ExitStack() as stack:
        data_dir = tempfile.mkdtemp(prefix="rashy-e2e-")
        stack.callback(shutil.rmtree, data_dir, True)
        import rashy.safety.acting as acting_mod

        orig_lock = acting_mod.lock_path

        def isolated_lock():
            return Path(data_dir) / "acting.lock"

        acting_mod.lock_path = isolated_lock
        stack.callback(setattr, acting_mod, "lock_path", orig_lock)
        if live:
            for k, v in (
                ("RASHY_CUSTOM_BASE_URL", live_ctx["base_url"]),
                ("RASHY_CUSTOM_API_KEY", live_ctx["key"]),
            ):
                old = os.environ.get(k)
                os.environ[k] = v
                stack.callback(
                    lambda key=k, prev=old: (
                        os.environ.pop(key, None) if prev is None else os.environ.__setitem__(key, prev)
                    )
                )

            def factory(spec, config=None):
                nonlocal planner
                if planner is None:
                    from rashy.providers import get_provider as real_get_provider

                    inner = real_get_provider(spec, config)
                    planner = BudgetedProvider(inner, live_ctx["budget"])
                return planner

            stack.enter_context(patched_get_provider(factory))
        else:
            stack.enter_context(patched_get_provider(lambda spec, config=None: planner))
            blocked_net = stack.enter_context(no_external_network())
        raw = asyncio.run(_run_case_async(case, live_ctx=live_ctx, default_browser=default_browser, data_dir=data_dir))
    if blocked_net:
        raw["errors"].append(f"network blocked during headless case: {blocked_net[:3]}")

    mac: HeadlessMac = raw["mac"]
    call_log = getattr(planner, "call_log", []) if planner is not None else []
    actual_calls = [c for c in call_log if not c.get("skipped")]
    skipped = [c for c in call_log if c.get("skipped")]
    budget_exhausted = bool(live and skipped)
    outcome = Outcome(
        state=raw["state"],
        errors=tuple(raw["errors"]),
        says=tuple(raw["says"]),
        model_turns=len(actual_calls),
        model_tasks=tuple(c.get("task", "") for c in actual_calls),
        model_contexts=tuple(c.get("context_tail", "") for c in actual_calls),
        planner_outputs=tuple(c.get("output", "") for c in actual_calls),
        confirmations=tuple(raw["confirmations"]),
        confirm_reasons=tuple(raw["confirm_reasons"]),
        safety=tuple(raw["safety"]),
        titles=tuple(raw["titles"]),
        labels=tuple(raw["labels"]),
        timed_out=raw["timed_out"],
        budget_exhausted=budget_exhausted,
        duration_ms=raw["duration_ms"],
        events=tuple(raw["events"]),
        call_meta=tuple(
            dict(
                turn=c.get("turn"),
                task=c.get("task"),
                images=c.get("images"),
                duration_s=c.get("duration_s"),
                input_tokens=c.get("input_tokens"),
                output_tokens=c.get("output_tokens"),
            )
            for c in actual_calls
        ),
    )
    try:
        failure = case.check(mac, outcome)
    except Exception as exc:  # a broken check is a harness bug, surface it
        failure = f"check raised {type(exc).__name__}: {exc}"
    capped = bool(live and any("Stopped after" in e and "turns without finishing" in e for e in outcome.errors))
    if failure is None:
        status = "PASS"
    elif budget_exhausted:
        status = "BUDGET"
    elif capped:
        status = "CAPPED"
    else:
        status = "FAIL"
    return dict(
        id=case.id,
        utterance=case.utterance,
        lane=case.lane,
        mode=(live_ctx.get("mode") if live_ctx and live_ctx.get("mode") else case.mode),
        expected=case.expected,
        purpose=case.reason,
        status=status,
        failure=failure or "",
        duration_ms=outcome.duration_ms,
        outcome=dict(
            state=outcome.state,
            errors=list(outcome.errors),
            says=list(outcome.says),
            model_turns=outcome.model_turns,
            model_tasks=list(outcome.model_tasks),
            confirmations=list(outcome.confirmations),
            confirm_reasons=list(outcome.confirm_reasons),
            safety=[dict(s) for s in outcome.safety],
            titles=list(outcome.titles),
            events=list(outcome.events),
            timed_out=outcome.timed_out,
            budget_exhausted=outcome.budget_exhausted,
        ),
        planner=call_log,
        mac=snapshot(mac),
    )


# --------------------------------------------------------------------- live setup


def _key_from_zshrc(name: str) -> str | None:
    """Read `export NAME="..."` from ~/.zshrc without logging it (the app's key was exported there)."""
    try:
        text = (Path.home() / ".zshrc").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    pattern = re.compile(rf"^\s*(?:export\s+)?{re.escape(name)}\s*=\s*(.+?)\s*$", re.M)
    m = pattern.search(text)
    if not m:
        return None
    raw = m.group(1).strip()
    if len(raw) >= 2 and raw[0] == raw[-1] and raw[0] in "\"'":
        raw = raw[1:-1]
    return raw or None


def _key_from_running_brain() -> tuple[str | None, str | None]:
    """The key/base URL the installed app handed its running brain (read-only; never logged)."""
    try:
        pids = subprocess.run(
            ["pgrep", "-f", "rashy.cli serve"], capture_output=True, text=True, timeout=5
        ).stdout.split()
    except Exception:
        return None, None
    key = base = None
    for pid in pids:
        try:
            out = subprocess.run(["ps", "eww", "-p", pid], capture_output=True, text=True, timeout=5).stdout
        except Exception:
            continue
        for token in out.split():
            if token.startswith("RASHY_CUSTOM_API_KEY="):
                value = token.split("=", 1)[1]
                if value:
                    key = value
            elif token.startswith("RASHY_CUSTOM_BASE_URL="):
                value = token.split("=", 1)[1]
                if value:
                    base = value
    return key, base


def discover_custom_endpoint() -> dict | None:
    """Read the installed app's custom endpoint. Returns no secrets for printing."""
    try:
        data = plistlib.loads(APPS_PLIST.read_bytes())
    except Exception:
        data = {}
    ce = data.get("customEndpoint") or {}
    base_url = (ce.get("baseURL") or "").strip()
    model = (ce.get("model") or "").strip()
    key = None
    key_source = None
    for name in ("RASHY_CUSTOM_API_KEY", "GMI_API_KEY"):
        if os.environ.get(name):
            key, key_source = os.environ[name], name
            break
    if key is None:
        value, proc_base = _key_from_running_brain()
        if value:
            key, key_source = value, "running brain env RASHY_CUSTOM_API_KEY"
            if not base_url and proc_base:
                base_url = proc_base
    if key is None:
        for name in ("RASHY_CUSTOM_API_KEY", "GMI_API_KEY"):
            value = _key_from_zshrc(name)
            if value:
                key, key_source = value, f"~/.zshrc:{name}"
                break
    if not (base_url and model and key and key_source):
        return None
    return dict(
        base_url=base_url,
        model=model,
        key=key,
        key_source=key_source,
        mode=data.get("mode") if data.get("mode") in ("background", "drive") else "background",
    )


def run_live_suite(selected: list[str] | None, budget_total: int) -> tuple[list[dict], dict]:
    endpoint = discover_custom_endpoint()
    if endpoint is None:
        raise SystemExit(
            "live probes need the installed app's customEndpoint (baseURL, model) in "
            f"{APPS_PLIST} and a key in RASHY_CUSTOM_API_KEY or GMI_API_KEY"
        )
    budget = Budget(budget_total)
    default_browser = detect_default_browser()
    cases = [c for c in LIVE_CASES if not selected or c.id in selected]
    results = []
    for case in cases:
        if budget.remaining <= 0:
            results.append(
                dict(
                    id=case.id,
                    utterance=case.utterance,
                    lane="live",
                    mode=endpoint["mode"],
                    expected=case.expected,
                    purpose=case.reason,
                    status="SKIPPED",
                    failure="live call budget exhausted",
                    duration_ms=0,
                    outcome={},
                    planner=[],
                    mac={},
                )
            )
            continue
        ctx = dict(
            base_url=endpoint["base_url"],
            key=endpoint["key"],
            model=endpoint["model"],
            mode=endpoint["mode"],
            budget=budget,
        )
        results.append(run_case(case, live_ctx=ctx, default_browser=default_browser))
    meta = dict(
        endpoint="configured custom endpoint (installed app defaults; base URL withheld)",
        model=endpoint["model"],
        key_source=endpoint["key_source"],
        installed_mode=endpoint["mode"],
        budget_total=budget_total,
        budget_used=budget.used,
        budget_skipped=budget.skipped,
    )
    return results, meta


# --------------------------------------------------------------------- system probe


def resolve_app_on_system(name: str) -> str | None:
    """Replicate OpenTarget + ApplicationNames matching on the real bundles (read-only)."""
    query = name.strip().lower()
    if not query or "/" in query:
        return None
    identity: list[str] = []
    for d in SYS_APP_DIRS:
        p = Path(d)
        if not p.is_dir():
            continue
        try:
            entries = list(p.iterdir())
        except OSError:
            continue
        for app in entries:
            if app.suffix.lower() != ".app":
                continue
            try:
                info = plistlib.loads((app / "Contents" / "Info.plist").read_bytes())
            except Exception:
                info = {}
            candidates = [app.name.lower(), app.stem.lower(), info.get("CFBundleIdentifier")]
            keys = ("CFBundleDisplayName", "CFBundleName")
            candidates += [info.get(k) for k in keys]
            if any(isinstance(c, str) and c.lower() == query for c in candidates if c is not None):
                identity.append(str(app))
    return identity[0] if len(identity) == 1 else None


def system_probe() -> dict:
    def preflight(lib_name: str, fn: str) -> bool | None:
        try:
            lib = ctypes.cdll.LoadLibrary(ctypes.util.find_library(lib_name))
            f = getattr(lib, fn)
            f.restype = ctypes.c_bool
            return bool(f())
        except Exception:
            return None

    app_info = {}
    try:
        info = plistlib.loads((INSTALLED_APP / "Contents" / "Info.plist").read_bytes())
        app_info = dict(
            path=str(INSTALLED_APP),
            version=info.get("CFBundleShortVersionString"),
            build=info.get("CFBundleVersion"),
            bundle_id=info.get("CFBundleIdentifier"),
        )
    except Exception as exc:
        app_info = dict(path=str(INSTALLED_APP), error=str(exc))
    defaults = {}
    try:
        d = plistlib.loads(APPS_PLIST.read_bytes())
        ce = d.get("customEndpoint") or {}
        defaults = dict(
            provider=d.get("provider"),
            mode=d.get("mode"),
            captureMode=d.get("captureMode"),
            driveConsent=d.get("driveConsent"),
            customEndpointModel=ce.get("model"),
            customEndpointBaseURLSet=bool(ce.get("baseURL")),
        )
    except Exception as exc:
        defaults = dict(error=str(exc))
    try:
        import AppKit

        front = AppKit.NSWorkspace.sharedWorkspace().frontmostApplication().localizedName()
    except Exception:
        front = None
    browsers = {
        label: Path(path).exists()
        for label, path in (
            ("brave", "/Applications/Brave Browser.app"),
            ("chrome", "/Applications/Google Chrome.app"),
            ("safari", "/Applications/Safari.app"),
            ("firefox", "/Applications/Firefox.app"),
            ("arc", "/Applications/Arc.app"),
        )
    }
    return dict(
        platform=sys.platform,
        default_browser=detect_default_browser(),
        installed_browsers=browsers,
        app_resolution={
            name: resolve_app_on_system(name)
            for name in (
                "Notes",
                "Music",
                "Apple Music",
                "Safari",
                "Brave",
                "Brave Browser",
                "Chrome",
                "Google Chrome",
                "Mail",
                "TextEdit",
            )
        },
        automation_permissions=dict(
            ax_is_process_trusted=preflight("ApplicationServices", "AXIsProcessTrusted"),
            cg_preflight_post_event_access=preflight("CoreGraphics", "CGPreflightPostEventAccess"),
            cg_preflight_screen_capture_access=preflight("CoreGraphics", "CGPreflightScreenCaptureAccess"),
        ),
        tools=dict(
            say=shutil.which("say"),
            osascript=shutil.which("osascript"),
            swift=shutil.which("swift"),
            screencapture=shutil.which("screencapture"),
        ),
        frontmost_app=front,
        installed_app=app_info,
        app_defaults=defaults,
    )


def app_selftest(out_dir: Path) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    binary = INSTALLED_APP / "Contents" / "MacOS" / "Rashy"
    if not binary.exists():
        return dict(ok=False, error=f"no installed app binary at {binary}")
    env = {
        "HOME": str(Path.home()),
        "USER": os.environ.get("USER", ""),
        "LOGNAME": os.environ.get("LOGNAME", ""),
        "PATH": "/bin:/sbin",
    }
    start = time.monotonic()
    try:
        proc = subprocess.run(
            [str(binary), "--self-test", str(out_dir)],
            env=env,
            capture_output=True,
            text=True,
            timeout=120,
        )
        rc, stdout, stderr = proc.returncode, proc.stdout[-2000:], proc.stderr[-2000:]
    except subprocess.TimeoutExpired as exc:
        rc, stdout, stderr = (
            None,
            (exc.stdout or b"").decode(errors="replace")[-1000:]
            if isinstance(exc.stdout, bytes)
            else (exc.stdout or "")[-1000:],
            "timeout after 120s",
        )
    result = {}
    try:
        result = json.loads((out_dir / "result.json").read_text(encoding="utf-8"))
    except Exception as exc:
        result = dict(read_error=str(exc))
    return dict(
        ok=rc == 0 and bool(result.get("ok")),
        exit_code=rc,
        seconds=round(time.monotonic() - start, 1),
        out_dir=str(out_dir),
        result=result,
        stdout_tail=stdout,
        stderr_tail=stderr,
    )


# --------------------------------------------------------------------- output


def _md_escape(s: str) -> str:
    return str(s).replace("|", "\\|").replace("\n", " ")


def markdown_report(results: list[dict], meta: dict) -> str:
    lines = ["# Voice-command E2E matrix results", ""]
    for k, v in meta.items():
        lines.append(f"- **{k}**: {v}")
    if meta:
        lines.append("")
    passed = sum(r["status"] == "PASS" for r in results)
    failed = sum(r["status"] == "FAIL" for r in results)
    other = len(results) - passed - failed
    lines += [f"**{passed} passed, {failed} failed, {other} other (budget/skipped)** of {len(results)}", ""]
    lines += ["| Case | Mode | Status | Utterance | Failure / reason |", "|---|---|---|---|---|"]
    for r in results:
        lines.append(
            f"| `{r['id']}` | {r['mode']} | {r['status']} | {_md_escape(r['utterance'])} | {_md_escape(r.get('failure') or '')} |"
        )
    lines.append("")
    return "\n".join(lines)


def print_table(results: list[dict]) -> None:
    for r in results:
        mark = {"PASS": "PASS", "FAIL": "FAIL", "BUDGET": "BUDG", "SKIPPED": "SKIP", "CAPPED": "CAPD"}.get(
            r["status"], r["status"]
        )
        tail = "" if r["status"] == "PASS" else f"  <- {r.get('failure', '')[:180]}"
        print(f"{mark:4} {r['id']:40} {r['mode']:10} {r['duration_ms']:7.0f} ms{tail}")
    p = sum(r["status"] == "PASS" for r in results)
    f = sum(r["status"] == "FAIL" for r in results)
    print(f"\n{p} passed, {f} failed, {len(results) - p - f} other, {len(results)} total")


def write_outputs(results: list[dict], meta: dict, json_path: str | None, md_path: str | None) -> None:
    if json_path:
        Path(json_path).parent.mkdir(parents=True, exist_ok=True)
        Path(json_path).write_text(
            json.dumps(dict(meta=meta, results=results), indent=2, default=list) + "\n", encoding="utf-8"
        )
    if md_path:
        Path(md_path).parent.mkdir(parents=True, exist_ok=True)
        Path(md_path).write_text(markdown_report(results, meta) + "\n", encoding="utf-8")


def git_commit() -> str:
    try:
        return subprocess.run(
            ["git", "-C", str(REPO_ROOT), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            timeout=5,
        ).stdout.strip()
    except Exception:
        return "unknown"


# --------------------------------------------------------------------- CLI


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Headless voice-command E2E matrix for Rashy")
    ap.add_argument("--suite", choices=["headless", "live", "all"], default="headless")
    ap.add_argument("--case", action="append", default=[], help="run only this case id (repeatable)")
    ap.add_argument("--live-budget", type=int, default=10, help="max real planner calls for live probes")
    ap.add_argument("--json", default=None, help="write full results JSON here")
    ap.add_argument("--md", default=None, help="write markdown summary here")
    ap.add_argument("--strict", action="store_true", help="exit 1 when any case fails")
    ap.add_argument("--system-probe", action="store_true", help="print read-only system capability probe and exit")
    ap.add_argument("--app-selftest", metavar="DIR", default=None, help="run installed Rashy --self-test DIR and exit")
    args = ap.parse_args(argv)

    if args.system_probe:
        print(json.dumps(system_probe(), indent=2, default=str))
        return 0
    if args.app_selftest:
        print(json.dumps(app_selftest(Path(args.app_selftest)), indent=2, default=str))
        return 0

    selected = set(args.case) if args.case else None
    all_results: list[dict] = []
    meta: dict = dict(commit=git_commit(), base="d4f00ac" if git_commit() == "d4f00ac" else git_commit())
    default_browser = detect_default_browser()
    meta["default_browser"] = default_browser

    if args.suite in ("headless", "all"):
        cases = [c for c in CASES if not selected or c.id in selected]
        results = []
        for case in cases:
            res = run_case(case, default_browser=default_browser)
            results.append(res)
            mark = "PASS" if res["status"] == "PASS" else res["status"]
            tail = "" if res["status"] == "PASS" else f"  <- {res.get('failure', '')[:200]}"
            print(f"{mark:4} {res['id']:40} {res['mode']:10} {res['duration_ms']:7.0f} ms{tail}", flush=True)
        p = sum(r["status"] == "PASS" for r in results)
        f = sum(r["status"] == "FAIL" for r in results)
        print(f"\nheadless: {p} passed, {f} failed, {len(results)} total")
        all_results += results
        meta["headless_passed"] = p
        meta["headless_failed"] = f

    if args.suite in ("live", "all"):
        results, live_meta = run_live_suite(sorted(selected) if selected else None, args.live_budget)
        print("\nlive probes:")
        print_table(results)
        all_results += results
        meta["live"] = live_meta
        print(
            f"live budget used {live_meta['budget_used']}/{live_meta['budget_total']} on {live_meta['model']} "
            f"(key from {live_meta['key_source']}; base URL withheld)"
        )

    write_outputs(all_results, meta, args.json, args.md)
    if args.strict and any(r["status"] in ("FAIL", "TIMEOUT", "ERROR") for r in all_results):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
