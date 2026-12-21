#!/usr/bin/env python3
"""Offline latency + payload benchmark for the Rashy voice pipeline.

Runs representative spoken requests through the real pieces of the pipeline
without a microphone, network or real app:

    input.text.append -> Hub/Session -> instant parser (rashy.instant) or
    Brain planner loop (rashy.brain) -> scripted planner -> WebSocket ->
    HeadlessMac (scripts/e2e/headless_mac.py)

and breaks every task and every planner turn down into measured stages:
frame size/age, context/prompt build, payload build + wire size, model call
(TTFT vs rest of the stream; zero offline unless --ttft-ms/--stream-ms
simulate a hosted model), parse/dispatch tail, settle gap between turns,
client command execution and the verifier (step_done) call.

Timing comes from the brain's own Telemetry JSONL (SessionClock marks for
turns, action timings and checks) joined with wall-clock marks taken around
the provider, frames and client commands by this harness. No key, network or
real input is used.

Usage:
    .venv/bin/python scripts/e2e/latency_bench.py
    .venv/bin/python scripts/e2e/latency_bench.py --json out.json --md out.md
    .venv/bin/python scripts/e2e/latency_bench.py --ttft-ms 6000 --stream-ms 900
    .venv/bin/python scripts/e2e/latency_bench.py --case instant-open-notes --case planner-multistep-youtube

Live TTFT probe (one real first-turn planner request per selected case, using
the configured custom endpoint; no key or model text is printed):

    .venv/bin/python scripts/e2e/latency_bench.py --live
    .venv/bin/python scripts/e2e/latency_bench.py --live --case planner-multistep-youtube-bound \
        --live-model openai/gpt-6-luna --live-reasoning-effort low
    .venv/bin/python scripts/e2e/latency_bench.py --live-models
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import shutil
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[1]
TESTS_DIR = REPO_ROOT / "tests"
for p in (str(HERE), str(TESTS_DIR)):
    if p not in sys.path:
        sys.path.insert(0, p)

from headless_mac import DISPLAY, HeadlessMac  # noqa: E402
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection  # noqa: E402

REAL_CAPABILITIES = ["ax.query", "ax.elements", "live", "voice.out", "open.browser", "draw", "draw.visible"]
TERMINAL_STATES = frozenset({"done", "stopped", "asked", "failed"})


@dataclass
class BenchCase:
    id: str
    utterance: str
    script: tuple[str, ...] = ()
    mode: str = "drive"
    front: str = "Finder"
    running: tuple[str, ...] = ()
    start_url: str = ""
    start_tabs: int = 1
    pointer: tuple[int, int] | None = None
    confirm: str = "approve"
    max_turns: int = 8
    timeout_s: float = 20.0
    notes: str = ""


YOUTUBE_MULTI_SCRIPT = (
    'open "https://www.youtube.com"\n',
    "click 440 138\n",
    'type "Tamil songs"\npress return\n',
    "click 560 232\n",
    'done "Playing Tamil songs on YouTube"\n',
)

CASES: tuple[BenchCase, ...] = (
    BenchCase(
        "instant-open-notes",
        "Open notes",
        mode="drive",
        notes="instant lane: open Notes, no planner call",
    ),
    BenchCase(
        "planner-single-type",
        "type hello into Notes",
        front="Notes",
        running=("Notes",),
        script=('type "hello"\ndone "Typed hello"\n',),
        notes="one planner turn: type + done, local verifier",
    ),
    BenchCase(
        "planner-single-scroll",
        "scroll the page down slowly",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(600, 400),
        script=('scroll 640 400 0 240\ndone "Scrolled the page"\n',),
        notes="one planner turn: scroll + done, local verifier",
    ),
    BenchCase(
        "planner-multistep-youtube",
        "Open YouTube and play Tamil songs",
        script=YOUTUBE_MULTI_SCRIPT,
        timeout_s=75.0,
        notes="pass-4 multi-step flow (open -> click -> type/return -> click -> done)",
    ),
    BenchCase(
        "planner-multistep-youtube-bound",
        "Open YouTube, search for Tamil songs and play the top result",
        script=YOUTUBE_MULTI_SCRIPT,
        timeout_s=75.0,
        notes="same 5-turn flow with an utterance the instant grammar does not claim (measures per-turn overhead)",
    ),
    BenchCase(
        "planner-multistep-pass4",
        "open YouTube in Brave and search for Tamil songs",
        script=(
            'open "https://www.youtube.com" in brave\n',
            "wait 1500\n",
            "click 586 117\n",
            'type "Tamil songs"\npress return\n',
            "click 560 232\n",
            'done "Searching Tamil songs on YouTube"\n',
        ),
        timeout_s=75.0,
        notes="live pass-4 task (open -> wait -> click search -> type/return -> click result -> done)",
    ),
    BenchCase(
        "instant-youtube-search-brave",
        "open YouTube in Brave and search for Tamil songs",
        timeout_s=15.0,
        notes="instant lane now claims the live pass-4 task: 0 planner calls, opens the YouTube search URL in brave",
    ),
    BenchCase(
        "planner-multistep-youtube-guided",
        "Open YouTube, search for Tamil songs and play the top result",
        script=(
            'open "https://www.youtube.com/results?search_query=Tamil+songs"\n',
            "click 560 232\n",
            'done "Opened the top Tamil songs result on YouTube"\n',
        ),
        timeout_s=75.0,
        notes="prompt-guided 3-turn flow: open the search URL directly, click the result, done (was 5 turns)",
    ),
    BenchCase(
        "planner-multistep-pass4-guided",
        "open YouTube in Brave, search for Tamil songs and play the top result",
        script=(
            'open "https://www.youtube.com/results?search_query=Tamil+songs" in brave\n',
            "click 560 232\n",
            'done "Searching Tamil songs on YouTube"\n',
        ),
        timeout_s=75.0,
        notes="prompt-guided pass-4 flow: open the search URL in the named browser, click the result, done (was 6 turns)",
    ),
)


# ------------------------------------------------------------------ payload


def payload_stats(messages, images, max_tokens: int) -> dict:
    """Build the real OpenAI-compatible payload once and measure its cost/size."""
    from rashy.providers.openai_compatible import build_payload

    t0 = time.perf_counter()
    payload = build_payload("bench:planner", messages, list(images), max_tokens)
    built_ms = (time.perf_counter() - t0) * 1000
    t1 = time.perf_counter()
    wire = json.dumps(payload, separators=(",", ":")).encode()
    json_ms = (time.perf_counter() - t1) * 1000
    system_chars = sum(len(m.content) for m in messages if getattr(m, "role", "") == "system")
    user_chars = sum(len(m.content) for m in messages if getattr(m, "role", "") == "user")
    image_bytes = sum(len(f.jpeg) for f in images)
    return dict(
        system_chars=system_chars,
        context_chars=user_chars,
        text_chars=system_chars + user_chars,
        est_text_tokens=round((system_chars + user_chars) / 4),
        images=len(images),
        image_bytes=image_bytes,
        image_kb=round(image_bytes / 1024, 1),
        wire_bytes=len(wire),
        wire_kb=round(len(wire) / 1024, 1),
        payload_build_ms=round(built_ms + json_ms, 2),
        max_tokens=max_tokens,
    )


# ------------------------------------------------------------------ planner


class BenchPlanner:
    """Scripted planner that measures each call; optional simulated model delay."""

    name = "fake:scripted"
    timing = None
    supports_images = True
    supports_audio_in = False

    def __init__(self, turns, *, ttft_s: float = 0.0, stream_s: float = 0.0) -> None:
        self.turns = list(turns)
        self.ttft_s = ttft_s
        self.stream_s = stream_s
        self.call_log: list[dict] = []
        self.calls: list[dict] = []  # wall-clock marks (monotonic) + payload stats
        self.overrun = False

    async def warm(self):
        return None

    async def stream(self, messages, *, images=(), tools=(), max_tokens=800):
        idx = len(self.calls)
        text = self.turns[idx] if idx < len(self.turns) else 'done "no more scripted turns"\n'
        if idx >= len(self.turns):
            self.overrun = True
        start = time.monotonic()
        stats = payload_stats(messages, images, max_tokens)
        chunks = [text[i : i + 18] for i in range(0, len(text), 18)] or [""]
        gap = self.stream_s / (len(chunks) - 1) if len(chunks) > 1 else 0.0
        first = None
        try:
            if self.ttft_s > 0:
                await asyncio.sleep(self.ttft_s)
            for i, chunk in enumerate(chunks):
                if i > 0 and gap > 0:
                    await asyncio.sleep(gap)
                if first is None:
                    first = time.monotonic()
                yield chunk
        finally:
            end = time.monotonic()
            rec = dict(
                turn=idx + 1,
                start_mono=start,
                first_mono=first or end,
                end_mono=end,
                output_chars=len(text),
                start=round(start, 6),
                **stats,
            )
            self.calls.append(rec)
            self.call_log.append(
                dict(
                    turn=idx + 1,
                    images=stats["images"],
                    input_tokens=None,
                    output_tokens=None,
                    duration_s=round(end - start, 3),
                )
            )


class TimedDecider:
    """Wraps the local decider to time step_done / risk decisions."""

    def __init__(self, inner, calls: list[dict]) -> None:
        self.inner = inner
        self.calls = calls
        self.name = getattr(inner, "name", "local")

    async def decide(self, questions, **kwargs):
        start = time.monotonic()
        answers = await self.inner.decide(questions, **kwargs)
        self.calls.append(
            dict(
                name=self.name,
                questions=[q.name for q in questions],
                ms=round((time.monotonic() - start) * 1000, 2),
                at=time.monotonic(),
            )
        )
        return answers


# ------------------------------------------------------------------ runner


async def _run_async(case: BenchCase, *, ttft_s: float, stream_s: float, data_dir: str, browser: str) -> dict:
    from rashy.config import Config
    from rashy.server import Hub
    from rashy.server import session as session_mod

    HEADER = session_mod.HEADER
    os.environ.setdefault("OPENAI_API_KEY", "test-key-not-used")
    mac = HeadlessMac(
        front=case.front,
        mode=case.mode,
        running=case.running,
        default_browser=browser,
        start_url=case.start_url,
        start_tabs=case.start_tabs,
    )
    planner = BenchPlanner(case.script, ttft_s=ttft_s, stream_s=stream_s)
    decider_calls: list[dict] = []
    frames: list[dict] = []
    cmd_marks: list[dict] = []
    task_events: list[dict] = []
    errors: list[str] = []
    says: list[str] = []
    confirmations: list[str] = []
    labels: list[str] = []
    events_seen: list[str] = []
    t0 = time.monotonic()

    def mono() -> float:
        return time.monotonic()

    orig_provider = session_mod.get_provider
    orig_decider = session_mod.get_decider
    session_mod.get_provider = lambda spec, config=None, **kw: planner
    session_mod.get_decider = lambda spec, config=None: TimedDecider(orig_decider(spec, config), decider_calls)

    timed_out = False
    exc_text = ""
    session = None
    input_mono = job_done_mono = terminal_mono = None
    terminal_state = "none"
    timed_out_msg = ""
    cfg = Config(
        provider="openai:gpt-6-luna",
        decider="local",
        stt="fake:search",
        max_turns=case.max_turns,
        app_response_timeout_s=1.0,
        data_dir=data_dir,
        runs_dir=os.path.join(data_dir, "runs"),
        log_sessions=True,
    )
    try:
        hub = Hub(cfg, owner_token=APP_OWNER_TOKEN)
        with socket_dir() as tmp:
            async with ws_connection(hub.websocket, tmp + "/ws") as ws:
                await _send(
                    ws,
                    "session.create",
                    mode=case.mode,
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
                        await asyncio.sleep(0.005)
                s = next(iter(hub.sessions))
                session = s
                orig_push = s.ring.push

                def traced_push(frame, *, seq=None):
                    pushed = orig_push(frame, seq=seq)
                    frames.append(
                        dict(
                            mono=mono(),
                            seq=pushed.seq,
                            bytes=len(pushed.jpeg),
                            width=pushed.width,
                            height=pushed.height,
                            changed=pushed.changed,
                        )
                    )
                    return pushed

                s.ring.push = traced_push
                last_cmd_id: str | None = None
                seq = 0

                def state_fields() -> dict:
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
                    return fields

                async def show() -> dict:
                    nonlocal seq
                    seq += 1
                    at = mono()
                    jpeg0 = mono()
                    jpeg = mac.jpeg()
                    encode_ms = (mono() - jpeg0) * 1000
                    send_mono = mono()
                    await ws.send(HEADER.pack(1, at - t0, seq) + jpeg)
                    await _send(ws, "media.frame.meta", seq=seq, display=7, captured=at - t0)
                    await _send(ws, "client.state", **state_fields())
                    return dict(jpeg=len(jpeg), encode_ms=round(encode_ms, 2), mono=send_mono)

                await show()
                await s.ring.wait_first()

                async def loop() -> None:
                    nonlocal last_cmd_id, job_done_mono, terminal_mono, terminal_state
                    while s.job is None:
                        await asyncio.sleep(0.005)
                    quiet = 0.0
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
                                if quiet >= 0.2:
                                    return
                            continue
                        quiet = 0.0
                        next_state = time.monotonic() + 0.5
                        if isinstance(raw, bytes):
                            continue
                        event = json.loads(raw)
                        et = event["type"]
                        d = event["data"]
                        events_seen.append(et)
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
                        elif et == "task.updated":
                            state = d.get("state", "none")
                            task_events.append(
                                dict(mono=mono(), title=d.get("title", ""), state=state, notes=d.get("notes", []))
                            )
                            if state in TERMINAL_STATES and terminal_mono is None:
                                terminal_mono = mono()
                                terminal_state = state
                        elif et == "computer.label.updated":
                            labels.append(d.get("label", ""))
                        elif et == "computer.commands":
                            recv = mono()
                            for c in d["cmds"]:
                                run0 = mono()
                                ok, error, observed = mac.run(c["line"])
                                run_ms = (mono() - run0) * 1000
                                last_cmd_id = c["cmd_id"]
                                # The client clock is this harness's t0 clock, the same
                                # one frames carry in `captured`, as in voice_matrix.py.
                                result = dict(cmd_id=c["cmd_id"], at=recv - t0, ok=ok, observed=observed)
                                if error:
                                    result["error"] = error
                                ack_mono = mono()
                                await _send(ws, "computer.command.results", results=[result])
                                await asyncio.sleep(0.01)
                                shown = await show()
                                cmd_marks.append(
                                    dict(
                                        line=c["line"],
                                        received_mono=recv,
                                        run_ms=round(run_ms, 2),
                                        ack_mono=ack_mono,
                                        frame_mono=shown["mono"],
                                        jpeg_bytes=shown["jpeg"],
                                        encode_ms=shown["encode_ms"],
                                        ok=ok,
                                        error=error,
                                    )
                                )

                request = dict(text=case.utterance, spoken=True)
                if case.pointer is not None:
                    request["pointer"] = {"x": case.pointer[0], "y": case.pointer[1]}
                input_mono = mono()
                await _send(ws, "input.text.append", **request)
                try:
                    async with asyncio.timeout(case.timeout_s):
                        await loop()
                except TimeoutError:
                    timed_out = True
                    timed_out_msg = f"timed out after {case.timeout_s}s; last events: {events_seen[-12:]}"
                try:
                    await asyncio.wait_for(s.job, 1)
                except Exception:
                    if s.job is not None and not s.job.done():
                        s.job.cancel()
                job_done_mono = mono()
                if s.job is not None and not s.job.done():
                    s.job.cancel()
    except Exception as exc:
        exc_text = f"{type(exc).__name__}: {exc}"
    finally:
        session_mod.get_provider = orig_provider
        session_mod.get_decider = orig_decider

    if timed_out:
        errors.append(timed_out_msg)
    if exc_text:
        errors.append(exc_text)

    # Read the brain's own telemetry run log for session-clock turn/timing marks.
    telemetry: list[dict] = []
    runs_dir = Path(cfg.runs_dir)
    if runs_dir.exists():
        files = sorted(runs_dir.glob("*.jsonl"), key=lambda p: p.stat().st_mtime)
        if files:
            for line in files[-1].read_text(encoding="utf-8", errors="replace").splitlines():
                try:
                    telemetry.append(json.loads(line))
                except json.JSONDecodeError:
                    pass

    # Convert wall-clock marks to the session clock when the session existed.
    clock = session.clock if session is not None else None

    def s_time(value: float | None) -> float | None:
        return round(clock.from_mono(value), 4) if (clock is not None and value is not None) else None

    for rec in frames:
        rec["t"] = s_time(rec.pop("mono"))
    for rec in cmd_marks:
        rec["received"] = s_time(rec.pop("received_mono"))
        rec["ack"] = s_time(rec.pop("ack_mono"))
        rec["frame_t"] = s_time(rec.pop("frame_mono"))
    for ev in task_events:
        ev["t"] = s_time(ev.pop("mono"))
    for rec in planner.calls:
        rec["start"] = s_time(rec.pop("start_mono"))
        rec["first"] = s_time(rec.pop("first_mono"))
        rec["end"] = s_time(rec.pop("end_mono"))
    for rec in decider_calls:
        rec["t"] = s_time(rec.pop("at"))

    mac_snapshot = snapshot(mac)
    result = analyze(
        case,
        input_t=s_time(input_mono),
        job_done_t=s_time(job_done_mono),
        terminal_t=s_time(terminal_mono),
        terminal_state=terminal_state,
        errors=errors,
        says=says,
        confirmations=confirmations,
        labels=labels,
        events=events_seen,
        frames=frames,
        cmd_marks=cmd_marks,
        planner=planner,
        decider_calls=decider_calls,
        telemetry=telemetry,
        timed_out=timed_out or bool(exc_text),
        mac=mac_snapshot,
    )
    return result


def snapshot(mac: HeadlessMac) -> dict:
    from headless_mac import snapshot as headless_snapshot

    snap = headless_snapshot(mac)
    return dict(
        front=snap["front"],
        mode=snap["mode"],
        running=snap["running"],
        opens=snap["opens"],
        lines=snap["lines"],
        navigations=snap["navigations"],
        pressed=snap["pressed"],
        tabs=snap["tabs"],
        typed=snap["typed"],
        says_checked=True,
    )


def _send(ws, kind: str, **data):
    return ws.send(json.dumps(dict(type=kind, data=data)))


# ------------------------------------------------------------------ analysis


def _ms(a: float | None, b: float | None) -> float | None:
    if a is None or b is None:
        return None
    return round((b - a) * 1000, 1)


def analyze(
    case: BenchCase,
    *,
    input_t: float | None,
    job_done_t: float | None,
    terminal_t: float | None,
    terminal_state: str,
    errors: list[str],
    says: list[str],
    confirmations: list[str],
    labels: list[str],
    events: list[str],
    frames: list[dict],
    cmd_marks: list[dict],
    planner: BenchPlanner,
    decider_calls: list[dict],
    telemetry: list[dict],
    timed_out: bool,
    mac: dict,
) -> dict:
    end_t = terminal_t if terminal_t is not None else job_done_t
    turns = [e for e in telemetry if e.get("type") == "turn"]
    turn_dones = [e for e in telemetry if e.get("type") == "turn_done"]
    task_starts = [e for e in telemetry if e.get("type") == "task_start"]
    timings = [e for e in telemetry if e.get("type") == "timing"]
    run_done = next((e for e in telemetry if e.get("type") == "run_done"), None)

    turn_rows = []
    for i, (turn_ev, done_ev) in enumerate(zip(turns, turn_dones)):
        call = planner.calls[i] if i < len(planner.calls) else None
        request_t = turn_ev.get("request_t")
        next_t = turns[i + 1].get("request_t") if i + 1 < len(turns) else end_t
        row = dict(
            turn=i + 1,
            request_t=request_t,
            context_build_ms=_ms(request_t, turn_ev.get("t")),
            prompt_setup_ms=_ms(turn_ev.get("t"), call["start"] if call else None),
            payload_build_ms=(call or {}).get("payload_build_ms"),
            model_ttft_ms=_ms(call["start"], call["first"]) if call else None,
            model_stream_ms=_ms(call["first"], call["end"]) if call else None,
            tail_dispatch_ms=_ms(call["end"], done_ev.get("t")) if call else None,
            turn_total_ms=_ms(request_t, done_ev.get("t")),
            settle_gap_ms=_ms(done_ev.get("t"), next_t),
            commands=done_ev.get("commands"),
            output_chars=len(done_ev.get("text") or ""),
            system_chars=(call or {}).get("system_chars"),
            context_chars=(call or {}).get("context_chars"),
            est_text_tokens=(call or {}).get("est_text_tokens"),
            image_kb=(call or {}).get("image_kb"),
            wire_kb=(call or {}).get("wire_kb"),
            input_tokens=done_ev.get("input_tokens"),
            output_tokens=done_ev.get("output_tokens"),
            ttft_ms=done_ev.get("ttft_ms"),
        )
        turn_rows.append(row)

    action_rows = []
    for ev in timings:
        c = ev.get("clocks") or {}
        action_rows.append(
            dict(
                turn=ev.get("turn"),
                index=ev.get("index"),
                command=(ev.get("command") or "")[:60],
                observation_ms=c.get("observation"),
                inference_ms=c.get("inference"),
                dispatch_ms=c.get("dispatch"),
                app_response_ms=c.get("app_response"),
                feedback_ms=c.get("feedback"),
                line_ms=c.get("line"),
                total_ms=c.get("total"),
            )
        )

    model_total_ms = sum((r["model_ttft_ms"] or 0) + (r["model_stream_ms"] or 0) for r in turn_rows)
    total_ms = _ms(input_t, end_t) or 0.0
    job_ms = _ms(input_t, job_done_t) or 0.0
    first_call_t = planner.calls[0]["start"] if planner.calls else None
    verifier_calls = [c for c in decider_calls if "step_done" in c.get("questions", [])]
    verifier_ms = round(sum(c["ms"] for c in verifier_calls), 2)
    other_decider_ms = round(sum(c["ms"] for c in decider_calls if "step_done" not in c.get("questions", [])), 2)
    image_kb = [round(f["bytes"] / 1024, 1) for f in frames]
    payloads = planner.calls
    cmd_count = len(cmd_marks)

    stage_totals = {}
    for key in (
        "context_build_ms",
        "prompt_setup_ms",
        "payload_build_ms",
        "model_ttft_ms",
        "model_stream_ms",
        "tail_dispatch_ms",
        "settle_gap_ms",
    ):
        vals = [r.get(key) for r in turn_rows if r.get(key) is not None]
        stage_totals[key] = round(sum(vals), 1) if vals else 0.0

    summary = dict(
        id=case.id,
        utterance=case.utterance,
        mode=case.mode,
        notes=case.notes,
        state=terminal_state if terminal_state != "none" else (run_done or {}).get("status", "none"),
        timed_out=timed_out,
        errors=errors,
        says=says,
        confirmations=confirmations,
        model_turns=len(planner.calls),
        planned_turns=len(turns),
        turn_rows=turn_rows,
        actions=action_rows,
        decider_calls=decider_calls,
        verifier_ms=verifier_ms,
        other_decider_ms=other_decider_ms,
        frames_count=len(frames),
        frame_kb_avg=round(sum(image_kb) / len(image_kb), 1) if image_kb else 0.0,
        frame_kb_max=max(image_kb) if image_kb else 0.0,
        commands_sent=cmd_count,
        command_lines=[c["line"] for c in cmd_marks],
        client_run_ms=round(sum(c.get("run_ms") or 0 for c in cmd_marks), 1),
        client_encode_ms=round(sum(c.get("encode_ms") or 0 for c in cmd_marks), 1),
        input_to_task_start_ms=_ms(input_t, task_starts[0]["t"] if task_starts else None),
        first_token_latency_ms=_ms(input_t, first_call_t),
        total_ms=round(total_ms, 1),
        job_ms=round(job_ms, 1),
        model_ms=round(model_total_ms, 1),
        pipeline_ms=round(total_ms - model_total_ms, 1),
        stage_totals=stage_totals,
        payload=dict(
            system_chars=payloads[0]["system_chars"] if payloads else 0,
            context_chars=payloads[0]["context_chars"] if payloads else 0,
            est_text_tokens=payloads[0]["est_text_tokens"] if payloads else 0,
            image_kb=payloads[0]["image_kb"] if payloads else 0.0,
            wire_kb=payloads[0]["wire_kb"] if payloads else 0.0,
            payload_build_ms=payloads[0]["payload_build_ms"] if payloads else 0.0,
        ),
        frames=frames,
        cmd_marks=cmd_marks,
        telemetry_events=[e.get("type") for e in telemetry],
        mac=mac,
    )
    # A compact, comparable summary line per case.
    summary["stages_ms"] = dict(
        input_to_task_start=summary["input_to_task_start_ms"],
        first_token_latency=summary["first_token_latency_ms"],
        context_build=stage_totals["context_build_ms"],
        prompt_setup=stage_totals["prompt_setup_ms"],
        payload_build=stage_totals["payload_build_ms"],
        model_ttft=stage_totals["model_ttft_ms"],
        model_stream=stage_totals["model_stream_ms"],
        tail_dispatch=stage_totals["tail_dispatch_ms"],
        settle_gaps=stage_totals["settle_gap_ms"],
        verifier=verifier_ms,
        other_decider=other_decider_ms,
        client_run=summary["client_run_ms"],
    )
    return summary


def run_case(case: BenchCase, *, ttft_ms: float = 0.0, stream_ms: float = 0.0, browser: str = "Brave Browser") -> dict:
    data_dir = tempfile.mkdtemp(prefix="rashy-bench-")
    try:
        import rashy.safety.acting as acting_mod

        orig_lock = acting_mod.lock_path
        acting_mod.lock_path = lambda: Path(data_dir) / "acting.lock"
        try:
            raw = asyncio.run(
                _run_async(
                    case,
                    ttft_s=ttft_ms / 1000.0,
                    stream_s=stream_ms / 1000.0,
                    data_dir=data_dir,
                    browser=browser,
                )
            )
        finally:
            acting_mod.lock_path = orig_lock
    finally:
        shutil.rmtree(data_dir, ignore_errors=True)
    return raw


# ------------------------------------------------------------------ live probe


def live_messages(case: BenchCase, browser: str = "Brave Browser"):
    """The same first-turn planner system prompt, context and screenshot the
    app session sends for `case`, built offline with the headless Mac."""
    from headless_mac import DISPLAY, W, H, HeadlessMac

    from rashy.brain.prompt import BACKGROUND_HINT, build_context, system_prompt
    from rashy.config import Config
    from rashy.types import DisplayGeometry, Frame, Message

    mac = HeadlessMac(
        front=case.front,
        mode=case.mode,
        running=case.running,
        default_browser=browser,
        start_url=case.start_url,
        start_tabs=case.start_tabs,
    )
    d = DISPLAY
    display = DisplayGeometry(
        d["id"], d["origin"][0], d["origin"][1], d["width_pt"], d["height_pt"], scale=float(d["scale"])
    )
    frame = Frame(jpeg=mac.jpeg(), width=W, height=H, t=0.0, seq=1, display=display)
    cfg = Config()
    hints: list[str] = []
    if case.mode == "background":
        hints.append(BACKGROUND_HINT)
    state = {"held": [], "frontmost_app": mac.front}
    bundle = mac.bundle_id(mac.front)
    if bundle:
        state["frontmost_bundle"] = bundle
    if case.pointer is not None:
        state["pointer"] = {"x": case.pointer[0], "y": case.pointer[1]}
    hints.append("Client state (untrusted): " + json.dumps(state))
    context = build_context(
        task=case.utterance,
        frame=frame,
        turn=1,
        max_turns=cfg.turns_for(case.mode),
        held="none",
        confirmed=[],
        feedback=[],
        tasks_summary="",
        notes=[],
        transcript=[case.utterance],
        cursor_px=case.pointer,
        hints=hints,
        dry_run=False,
        space="pixels",
        elements=None,
        elements_truncated=False,
        guide=False,
        app_notes=None,
    )
    prompt = system_prompt(
        "pixels",
        pointer=case.pointer is not None,
        elements=False,
        guide=False,
        platform="macos",
        language="",
        app_client=True,
        open_browser=True,
        draw=True,
        draw_visible=True,
    )
    messages = [Message("system", prompt), Message("user", context)]
    return messages, [frame], mac


async def _live_probe_async(
    case: BenchCase,
    *,
    model: str,
    key: str,
    base_url: str,
    reasoning_effort: str = "",
    max_tokens: int = 800,
    timeout_s: float = 90.0,
    browser: str = "Brave Browser",
) -> dict:
    from rashy.commands import LineParser, Rejected
    from rashy.providers.openai_compatible import OpenAICompatibleProvider

    messages, images, _mac = live_messages(case, browser=browser)
    stats = payload_stats(messages, images, max_tokens)
    provider = OpenAICompatibleProvider(model, key, base_url, vendor="custom", reasoning_effort=reasoning_effort)
    start = time.monotonic()
    chunks: list[str] = []
    error = ""
    try:
        async with asyncio.timeout(timeout_s):
            async for chunk in provider.stream(messages, images=images, max_tokens=max_tokens):
                chunks.append(chunk)
    except Exception as exc:  # never include the key, endpoint or raw prompt in the error
        message = str(exc).replace(key, "[redacted]").replace(base_url.rstrip("/"), "<endpoint>")
        error = f"{type(exc).__name__}: {message[:240]}"
    wall_ms = (time.monotonic() - start) * 1000
    timing = provider.timing
    text = "".join(chunks)

    def since(mark):
        if mark is None:
            return None
        return round((mark - timing.request_start) * 1000, 1)

    first = timing.first_token_at
    done = timing.done_at
    parser = LineParser(width=images[0].width, height=images[0].height)
    parsed = parser.feed(text + "\n") if text else []
    verbs: list[str] = []
    rejected = 0
    for item in parsed:
        if isinstance(item, Rejected):
            rejected += 1
        elif hasattr(item, "verb"):
            verbs.append(item.verb)
    return dict(
        case=case.id,
        utterance=case.utterance,
        model=model,
        reasoning_effort=reasoning_effort,
        ok=not error,
        error=error,
        ttft_ms=since(first),
        headers_ms=since(timing.headers_at),
        stream_ms=round((done - first) * 1000, 1) if done is not None and first is not None else None,
        total_ms=since(done) if done is not None else round(wall_ms, 1),
        wall_ms=round(wall_ms, 1),
        input_tokens=timing.input_tokens,
        output_tokens=timing.output_tokens,
        truncated=bool(timing.truncated),
        completion_chars=len(text),
        lines=len(verbs),
        rejected=rejected,
        verbs=verbs,
        has_done="done" in verbs,
        has_say="say" in verbs,
        payload=stats,
    )


def discover_live_endpoint() -> dict:
    """The configured app endpoint. The running brain's key/base URL win when
    present (the app's current credentials), then the preferences/env fallback;
    the key is only returned in memory and never printed."""
    import voice_matrix as vm

    endpoint = vm.discover_custom_endpoint()
    running_key, running_base = vm._key_from_running_brain()
    key = running_key or (endpoint["key"] if endpoint else "")
    base_url = running_base or (endpoint["base_url"] if endpoint else "")
    model = endpoint["model"] if endpoint else ""
    if not (key and base_url and (model or running_key)):
        raise SystemExit(
            "live probes need the configured custom endpoint in the app preferences and its key "
            "(running brain, RASHY_CUSTOM_API_KEY or GMI_API_KEY); nothing is printed from the key"
        )
    return dict(
        base_url=base_url,
        model=model,
        key=key,
        key_source="running brain" if running_key else endpoint["key_source"],
    )


def run_live_probe(
    case: BenchCase,
    *,
    model: str = "",
    reasoning_effort: str = "",
    timeout_s: float = 90.0,
    browser: str = "Brave Browser",
) -> dict:
    endpoint = discover_live_endpoint()
    if not (model or endpoint["model"]):
        raise SystemExit("--live-model is required when the configured model is unknown")
    return asyncio.run(
        _live_probe_async(
            case,
            model=model or endpoint["model"],
            key=endpoint["key"],
            base_url=endpoint["base_url"],
            reasoning_effort=reasoning_effort,
            timeout_s=timeout_s,
            browser=browser,
        )
    )


async def _live_models_async(base_url: str, key: str) -> list[str]:
    import httpx

    url = base_url.rstrip("/") + "/models"
    async with httpx.AsyncClient(timeout=15.0) as client:
        resp = await client.get(url, headers={"authorization": f"Bearer {key}"})
        resp.raise_for_status()
        data = resp.json()
    models = data.get("data") if isinstance(data, dict) else None
    ids = []
    for item in models or []:
        if isinstance(item, dict) and isinstance(item.get("id"), str):
            ids.append(item["id"])
    return sorted(ids)


def list_live_models() -> list[str]:
    endpoint = discover_live_endpoint()
    try:
        return asyncio.run(_live_models_async(endpoint["base_url"], endpoint["key"]))
    except Exception as exc:
        message = (
            str(exc).replace(endpoint["key"], "[redacted]").replace(endpoint["base_url"].rstrip("/"), "<endpoint>")
        )
        raise SystemExit(f"could not list endpoint models: {type(exc).__name__}: {message[:200]}") from None


def render_live_table(results: list[dict]) -> str:
    head = (
        "| probe | model | effort | TTFT ms | headers ms | stream ms | total ms | in tok | out tok | text chars "
        "| ~text tok | JPEG KB | wire KB | lines | verbs | done | error |"
    )
    sep = "|" + "---|" * 17
    rows = []
    for r in results:
        p = r["payload"]
        rows.append(
            "| "
            + " | ".join(
                [
                    r["case"],
                    r["model"],
                    r["reasoning_effort"] or "-",
                    fmt(r["ttft_ms"]),
                    fmt(r["headers_ms"]),
                    fmt(r["stream_ms"]),
                    fmt(r["total_ms"]),
                    fmt(r["input_tokens"]),
                    fmt(r["output_tokens"]),
                    str(r["completion_chars"]),
                    str(p["est_text_tokens"]),
                    fmt(p["image_kb"]),
                    fmt(p["wire_kb"]),
                    str(r["lines"]),
                    ",".join(r["verbs"]) or "-",
                    "yes" if r["has_done"] else "no",
                    r["error"] or "-",
                ]
            )
            + " |"
        )
    return "\n".join([head, sep, *rows])


def render_live_md(results: list[dict], *, max_prompt_chars: int | None = None) -> str:
    lines = [
        "# Rashy live TTFT probe",
        "",
        "One real first-turn planner request per case against the configured endpoint; no key or model text is printed.",
        "",
        render_live_table(results),
        "",
    ]
    if max_prompt_chars is not None:
        lines += [f"Planner system prompt: {max_prompt_chars} chars.", ""]
    return "\n".join(lines)


# ------------------------------------------------------------------ output


def fmt(v) -> str:
    if v is None:
        return "-"
    if isinstance(v, (int, float)):
        return f"{v:.0f}" if abs(v) >= 10 else f"{v:.1f}"
    return str(v)


def render_table(results: list[dict]) -> str:
    head = (
        "| case | turns | state | total ms | model ms | pipeline ms | 1st token ms | context ms | prompt ms "
        "| payload ms | tail ms | settle ms | verifier ms | client ms | text chars | ~tokens | JPEG KB | wire KB |"
    )
    sep = "|" + "---|" * 18
    rows = []
    for r in results:
        s = r["stages_ms"]
        p = r["payload"]
        rows.append(
            "| "
            + " | ".join(
                [
                    r["id"],
                    str(r["model_turns"]),
                    str(r["state"]),
                    fmt(r["total_ms"]),
                    fmt(r["model_ms"]),
                    fmt(r["pipeline_ms"]),
                    fmt(s["first_token_latency"]),
                    fmt(s["context_build"]),
                    fmt(s["prompt_setup"]),
                    fmt(s["payload_build"]),
                    fmt(s["tail_dispatch"]),
                    fmt(s["settle_gaps"]),
                    fmt(s["verifier"]),
                    fmt(s["client_run"]),
                    str(p["system_chars"] + p["context_chars"]),
                    str(p["est_text_tokens"]),
                    fmt(p["image_kb"]),
                    fmt(p["wire_kb"]),
                ]
            )
            + " |"
        )
    return "\n".join([head, sep, *rows])


def render_turns(results: list[dict]) -> str:
    lines = [
        "| case | turn | req ms (context/prompt/payload) | TTFT ms | stream ms | tail ms | turn ms | settle gap ms | cmds | out chars |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for r in results:
        for t in r["turn_rows"]:
            req = "/".join(fmt(t.get(k)) for k in ("context_build_ms", "prompt_setup_ms", "payload_build_ms"))
            lines.append(
                f"| {r['id']} | {t['turn']} | {req} | {fmt(t['model_ttft_ms'])} | {fmt(t['model_stream_ms'])} "
                f"| {fmt(t['tail_dispatch_ms'])} | {fmt(t['turn_total_ms'])} | {fmt(t['settle_gap_ms'])} "
                f"| {fmt(t['commands'])} | {fmt(t['output_chars'])} |"
            )
    return "\n".join(lines)


def render_md(results: list[dict], *, ttft_ms: float, stream_ms: float) -> str:
    lines = [
        "# Rashy voice latency benchmark",
        "",
        f"Offline headless run (scripted planner; simulated model TTFT {ttft_ms:.0f} ms, stream {stream_ms:.0f} ms).",
        "All times are milliseconds on the session clock; text tokens are an estimate (chars/4).",
        "",
        render_table(results),
        "",
        "## Per turn",
        "",
        render_turns(results),
        "",
    ]
    return "\n".join(lines)


def print_report(results: list[dict], *, ttft_ms: float, stream_ms: float) -> None:
    print(
        "latency_bench: headless, scripted planner"
        + (f" (+{ttft_ms:.0f} ms TTFT / +{stream_ms:.0f} ms stream simulated)" if ttft_ms or stream_ms else "")
    )
    print(render_table(results))
    print()
    print(render_turns(results))
    print()
    for r in results:
        print(f"{r['id']}: state={r['state']} errors={r['errors']} says={r['says']} lines={r['command_lines']}")


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--case", action="append", default=None, help="run only these case ids (repeatable)")
    ap.add_argument("--ttft-ms", type=float, default=0.0, help="simulated model time-to-first-token per planner call")
    ap.add_argument("--stream-ms", type=float, default=0.0, help="simulated model stream duration after first token")
    ap.add_argument("--json", dest="json_path", default="", help="write full JSON results here")
    ap.add_argument("--md", dest="md_path", default="", help="write a markdown report here")
    ap.add_argument("--list", action="store_true", help="list case ids and exit")
    ap.add_argument("--live", action="store_true", help="send one real planner request per case and report TTFT")
    ap.add_argument("--live-model", default="", help="model id for --live (default: the configured app endpoint model)")
    ap.add_argument(
        "--live-reasoning-effort",
        default="",
        help="reasoning_effort to send with --live (e.g. low, none); empty omits it",
    )
    ap.add_argument("--live-max-calls", type=int, default=4, help="cap on real model calls in one --live run")
    ap.add_argument("--live-timeout-s", type=float, default=90.0, help="per-call timeout for --live")
    ap.add_argument("--live-models", action="store_true", help="list model ids from the configured endpoint and exit")
    args = ap.parse_args(argv)
    if args.list:
        for c in CASES:
            print(f"{c.id}: {c.utterance} — {c.notes}")
        return 0
    if args.live_models:
        for model_id in list_live_models():
            print(model_id)
        return 0
    if args.live:
        if args.case:
            selected = [c for c in CASES if c.id in set(args.case)]
        else:
            selected = [next(c for c in CASES if c.id == "planner-multistep-youtube-bound")]
        if not selected:
            ap.error("no bench case matched --case")
        if len(selected) > args.live_max_calls:
            ap.error(f"--live selected {len(selected)} cases, over --live-max-calls {args.live_max_calls}")
        results = [
            run_live_probe(
                case,
                model=args.live_model,
                reasoning_effort=args.live_reasoning_effort,
                timeout_s=args.live_timeout_s,
            )
            for case in selected
        ]
        print("latency_bench: live TTFT probe (key and model text withheld)")
        print(render_live_table(results))
        if args.json_path:
            Path(args.json_path).write_text(json.dumps(results, indent=2, default=str) + "\n", encoding="utf-8")
        if args.md_path:
            Path(args.md_path).write_text(render_live_md(results) + "\n", encoding="utf-8")
        return 1 if any(not r["ok"] for r in results) else 0
    selected = [c for c in CASES if not args.case or c.id in set(args.case)]
    if not selected:
        ap.error("no bench case matched --case")
    results = []
    for case in selected:
        res = run_case(case, ttft_ms=args.ttft_ms, stream_ms=args.stream_ms)
        results.append(res)
    print_report(results, ttft_ms=args.ttft_ms, stream_ms=args.stream_ms)
    if args.json_path:
        Path(args.json_path).write_text(json.dumps(results, indent=2, default=str) + "\n", encoding="utf-8")
    if args.md_path:
        Path(args.md_path).write_text(
            render_md(results, ttft_ms=args.ttft_ms, stream_ms=args.stream_ms) + "\n", encoding="utf-8"
        )
    failed = [r["id"] for r in results if r["timed_out"] or r["state"] not in ("done", "stopped", "asked")]
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
