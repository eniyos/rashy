"""_settle lets a mid-transition screen go quiet before the next turn looks.

The first changed frame after a click can be a transient (a press highlight or
the start of a transition). The next turn must get the settled frame, not the
transient; a screen that keeps changing is bounded by the app-response budget.
"""

import asyncio
import time

from rashy.capture.ring import FrameRing
from rashy.decide.fake import FakeDecider
from rashy.types import Frame
from test_brain import DISPLAY, make


def _recording_stream(provider):
    seen = []
    original = provider.stream

    async def stream(messages, *, images=(), **kw):
        seen.append(list(images))
        async for chunk in original(messages, images=images, **kw):
            yield chunk

    provider.stream = stream
    return seen


def test_a_transient_change_is_not_the_next_turns_frame():
    brain, provider, backend, _ = make(
        ["click 746 519\n", 'done "opened"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        dry_run=False,
        app_response_timeout_s=1.0,
        early_done_threshold=None,
    )
    seen = _recording_stream(provider)
    run = brain.executor.execute
    pending = []

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        if cmd.verb == "click":
            t0 = brain.clock.now()
            res.posted_t = t0
            brain.ring.push(Frame(b"\xff\xd8transient", 1280, 831, t0 + 0.001, display=DISPLAY, meta={"captured": 1.9}))
            brain.ring.push(
                Frame(b"\xff\xd8transient2", 1280, 831, t0 + 0.05, display=DISPLAY, meta={"captured": 1.95})
            )

            async def real_change():
                await asyncio.sleep(0.15)
                brain.ring.push(
                    Frame(b"\xff\xd8real", 1280, 831, brain.clock.now(), display=DISPLAY, meta={"captured": 2.1})
                )

            pending.append(asyncio.create_task(real_change()))
        return res

    brain.executor.execute = execute
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "done" and len(provider.calls) == 2
    assert seen[0][-1].jpeg == b"\xff\xd8jpeg"
    assert seen[1][-1].jpeg == b"\xff\xd8real"
    assert all(not f.jpeg.startswith(b"\xff\xd8transient") for f in seen[1])


def test_a_screen_that_keeps_changing_stops_at_the_cap():
    async def go():
        brain, provider, backend, _ = make(
            ["click 746 519\n", 'done "opened"\n'],
            decider=FakeDecider({"risk": 0, "step_done": 0.9}),
            dry_run=False,
            app_response_timeout_s=0.6,
            early_done_threshold=None,
        )
        seen = _recording_stream(provider)
        run = brain.executor.execute
        stop = asyncio.Event()
        pump_task = None

        async def execute(cmd, frame):
            nonlocal pump_task
            res = await run(cmd, frame)
            if cmd.verb == "click":
                t0 = brain.clock.now()
                res.posted_t = t0
                brain.ring.push(Frame(b"\xff\xd8first", 1280, 831, t0 + 0.001, display=DISPLAY))

                async def pump():
                    i = 0
                    while not stop.is_set():
                        await asyncio.sleep(0.05)
                        i += 1
                        brain.ring.push(
                            Frame(b"\xff\xd8churn" + str(i).encode(), 1280, 831, brain.clock.now(), display=DISPLAY)
                        )

                pump_task = asyncio.create_task(pump())
            return res

        brain.executor.execute = execute
        started = time.monotonic()
        result = await brain.run("open the video")
        elapsed = time.monotonic() - started
        stop.set()
        if pump_task is not None:
            await pump_task
        return result, provider, seen, elapsed

    result, provider, seen, elapsed = asyncio.run(go())
    assert result.status == "done" and len(provider.calls) == 2
    assert 0.45 <= elapsed < 1.5, f"settle should stop at the 0.6 s budget, took {elapsed:.2f}s"
    assert seen[1][-1].jpeg.startswith(b"\xff\xd8churn")


def test_no_changed_frame_still_gives_the_no_change_feedback():
    brain, provider, _, _ = make(
        ["click 746 519\n", 'done "already there"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.9}),
        dry_run=False,
        app_response_timeout_s=0.05,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("open the video"))
    assert result.status == "done" and len(provider.calls) == 2
    assert "No visible screen change after click 746 519" in provider.calls[1]["messages"][1].content


def test_ring_quiet_wait_is_bounded_by_its_timeout():
    async def go():
        ring = FrameRing(8)
        first = ring.push(Frame(b"\xff\xd8first", 1, 1, 10.0, changed=True))
        stop = asyncio.Event()
        latest = []

        async def pump():
            i = 0
            while not stop.is_set():
                await asyncio.sleep(0.03)
                i += 1
                latest.append(ring.push(Frame(b"churn" + str(i).encode(), 1, 1, 10.0 + i * 0.01, changed=True)))

        pump_task = asyncio.create_task(pump())
        started = time.monotonic()
        newest = await ring.wait_quiet_after(first, 0.1, 0.3)
        elapsed = time.monotonic() - started
        stop.set()
        await pump_task
        assert 0.25 <= elapsed < 0.6
        assert newest in latest and newest.jpeg.startswith(b"churn")

    asyncio.run(go())
