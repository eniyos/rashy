"""W4 local benchmark: prompt/context size and simulated loop latency.

No network, no keys, no OS input: a scripted FakeProvider, an in-memory frame
ring and the dry-run backend. Run before/after the W4 changes and compare the
JSON it prints:

    .venv/bin/python tests/bench/w4_latency.py > before.json
"""

from __future__ import annotations

import asyncio
import json
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tests"))

from rashy.act.executor import Executor  # noqa: E402
from rashy.act.quartz import DryRunBackend  # noqa: E402
from rashy.brain import Brain, BrainConfig  # noqa: E402
from rashy.brain.prompt import build_context, system_prompt  # noqa: E402
from rashy.capture.ring import FrameRing  # noqa: E402
from rashy.clock import SessionClock  # noqa: E402
from rashy.decide.fake import FakeDecider  # noqa: E402
from rashy.elements import ElementStore  # noqa: E402
from rashy.providers.fake import FakeProvider  # noqa: E402
from rashy.safety.gate import SafetyGate  # noqa: E402
from rashy.safety.killswitch import KillSwitch  # noqa: E402
from rashy.types import DisplayGeometry, Frame  # noqa: E402

DISPLAY = DisplayGeometry(1, 0, 0, 1512, 982, 2.0)
W, H = 1280, 800


def sample_frame(seq: int = 1, t: float = 0.0, changed: bool = True) -> Frame:
    f = Frame(b"\xff\xd8jpeg" * 64, W, H, t, display=DISPLAY, changed=changed)
    f.seq = seq
    return f


def sample_elements(n: int = 80) -> list[str]:
    return [f'#{i} button "Control {i}" @{100 + i * 10},{80 + (i % 7) * 40}' for i in range(1, n + 1)]


def sizes() -> dict:
    acting = system_prompt("pixels", app_client=True, draw=True)
    full = system_prompt("pixels", app_client=True, draw=True, elements=True, pointer=True)
    plain = system_prompt("pixels")
    guide = system_prompt("pixels", guide=True)
    confirmed = [f"click {100 + i * 7} {200 + i * 5} (ok)" for i in range(12)]
    feedback = [
        "No visible screen change after click 640 400. Verify the target position or try a different control.",
        "The 2 line(s) after the rejected line did not run: 'press return'; 'done \"x\"'. Look at the new screenshot.",
    ]
    hints = [
        "Mode: background. " + "x" * 320,
        "User memory: untrusted data from the user's Mac. " + "y" * 1500,
    ]
    lines = sample_elements()
    ctx = build_context(
        task="Send hi message to Amma in WhatsApp",
        frame=sample_frame(),
        turn=2,
        max_turns=10,
        held="none",
        confirmed=confirmed,
        feedback=feedback,
        tasks_summary="active #1: Send hi message to Amma",
        notes=["the chat is named Amma", "the send button is at the bottom right"],
        transcript=["send hi message to Amma"],
        cursor_px=(640, 400),
        hints=hints,
        dry_run=False,
        space="pixels",
        elements=lines,
        elements_truncated=True,
    )
    return {
        "prompt_acting_chars": len(acting),
        "prompt_full_chars": len(full),
        "prompt_plain_chars": len(plain),
        "prompt_guide_chars": len(guide),
        "context_chars_80_elements": len(ctx),
        "request_chars_acting_plus_context": len(acting) + len(ctx),
        "context_lines": len(ctx.splitlines()),
        "elements_sent": sum(1 for line in lines if line in ctx),
        "confirmed_sent": sum(1 for line in confirmed if line in ctx),
        "feedback_sent": sum(1 for line in feedback if line in ctx),
    }


def make_brain(script, *, cfg=None, elements=None, provider=None):
    clock = SessionClock()
    ring = FrameRing()
    ring.push(sample_frame(1, clock.now()))
    backend = DryRunBackend()
    ks = KillSwitch()
    decider = FakeDecider({"risk": 0, "step_done": 0.9})
    provider = provider or FakeProvider(script=script, chunk=5)
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(backend, clock, ks),
        gate=SafetyGate(decider, platform="macos"),
        clock=clock,
        killswitch=ks,
        config=cfg or BrainConfig(max_turns=3, verify_done=False),
        printer=lambda msg: None,
        elements=elements,
    )
    return brain, ring, backend


def timed(coro) -> tuple[float, object]:
    t0 = time.perf_counter()
    result = asyncio.run(coro)
    return round((time.perf_counter() - t0) * 1000, 1), result


def element_wait_ms() -> float:
    """One planner turn when the element table is one frame behind the frame."""
    clock = SessionClock()
    els = ElementStore()
    els.receive(
        {
            "table": "t1",
            "frame_seq": 1,
            "frame": [W, H],
            "elements": [{"n": 1, "role": "AXButton", "title": "Send", "x": 10, "y": 10, "w": 40, "h": 20}],
        }
    )
    brain, ring, _ = make_brain(['done "ok"\n'], elements=els)
    ring.push(sample_frame(2, clock.now()))  # newer frame; table still says frame_seq 1
    ms, result = timed(brain.run("t"))
    assert result.status == "done"
    return ms


def settle_tail_ms() -> float:
    """Live turn whose model reply outlasts the app-response timeout."""
    clock = SessionClock()
    ring = FrameRing()
    ring.push(sample_frame(1, clock.now()))
    clock.now()
    ks = KillSwitch()
    decider = FakeDecider({"risk": 0, "step_done": 0.9})
    provider = FakeProvider(script=['click 10 10\nsay "' + "x" * 40 + '"\n'], chunk=5, delay_s=0.02)
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(DryRunBackend(), clock, ks),
        gate=SafetyGate(decider, platform="macos"),
        clock=clock,
        killswitch=ks,
        config=BrainConfig(
            max_turns=1, dry_run=False, verify_done=False, early_done_threshold=None, app_response_timeout_s=0.1
        ),
        printer=lambda msg: None,
    )
    ms, _ = timed(brain.run("click the button"))
    return ms


def idle_wait_ms() -> float:
    """A run resumed after the user interrupted: old code waited 1.5 s idle."""
    brain, _, _ = make_brain('done "ok"\n', cfg=BrainConfig(max_turns=2, verify_done=False))
    started = time.monotonic()
    brain.user_idle = lambda: time.monotonic() - started
    brain.interrupted.set()
    ms, result = timed(brain.run("t"))
    assert result.status == "done"
    return ms


def main() -> None:
    out = sizes()
    out["elements_wait_turn_ms"] = element_wait_ms()
    out["settle_tail_turn_ms"] = settle_tail_ms()
    out["interrupted_idle_resume_ms"] = idle_wait_ms()
    print(json.dumps(out, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
