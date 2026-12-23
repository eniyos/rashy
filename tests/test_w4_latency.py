"""W4 latency pruning: prompt/context sizes, window commands, bounded waits.

No TCP, model calls or OS input: scripted fakes and in-memory rings only.
"""

import asyncio
import json
import time

from PIL import Image

from rashy.brain.loop import _frame_has_geometry
from rashy.brain.prompt import MAX_CONTEXT_ELEMENTS, build_context, system_prompt
from rashy.capture import encode_jpeg
from rashy.commands import parse_line
from rashy.config import Config
from rashy.elements import ElementStore
from rashy.server.session import HEADER, Session
from rashy.types import DisplayGeometry, Frame
from test_brain import make

W, H = 1280, 831
EL = [{"n": 1, "role": "AXButton", "title": "Search", "x": 40, "y": 120, "w": 120, "h": 40}]


def test_prompt_offers_window_commands():
    prompt = system_prompt()
    for line in ("window move X Y", "window resize W H", "window maximize", "window close"):
        assert line in prompt, line
    assert "Use window move, resize, maximize or close to fit the target app's window" in prompt
    assert "close asks first" in prompt
    # The macOS-only prompt does not carry Windows/Linux command words.
    assert "setx " not in prompt and "Start menu" not in prompt


def test_context_keeps_only_the_newest_confirmed_feedback_and_elements():
    frame = Frame(b"", W, H, 1.0)
    confirmed = [f"click {i} {i} (ok, simulated)" for i in range(10)]
    feedback = [f"fb {i}" for i in range(8)]
    elements = [f'#{i} AXButton "b{i}" @ {i} {i}' for i in range(MAX_CONTEXT_ELEMENTS + 15)]
    ctx = build_context(
        task="find the button",
        frame=frame,
        turn=2,
        max_turns=4,
        held="none",
        confirmed=confirmed,
        feedback=feedback,
        elements=elements,
    )
    assert "click 0 0" not in ctx and "click 3 3" not in ctx
    assert all(f"click {i} {i}" in ctx for i in range(4, 10))
    assert "Feedback: fb 4 | fb 5 | fb 6 | fb 7" in ctx
    assert "fb 3" not in ctx
    assert elements[MAX_CONTEXT_ELEMENTS - 1] in ctx
    assert elements[MAX_CONTEXT_ELEMENTS] not in ctx
    assert "more not listed" in ctx
    assert "Turn 2 of 4" in ctx

    # A client that cut the table itself says so even below the cap.
    few = elements[:3]
    ctx2 = build_context(
        task="find the button",
        frame=frame,
        turn=1,
        max_turns=4,
        held="none",
        confirmed=[],
        feedback=[],
        elements=few,
        elements_truncated=True,
    )
    assert "more not listed" in ctx2 and "Confirmed commands: none" in ctx2


def test_a_fitting_table_is_reused_without_waiting_for_a_newer_frame():
    brain, _, _, _ = make('done "ok"\n')
    store = ElementStore()
    store.receive({"table": "e1", "frame_seq": 1, "frame": [W, H], "elements": EL})
    brain.elements = store
    first = Frame(b"", W, H, 1.0, seq=1, changed=False)
    started = time.monotonic()
    table = asyncio.run(brain._table_for(first))
    elapsed = time.monotonic() - started
    assert table is store.latest and table.table == "e1"
    assert elapsed < 0.05, "a table read for this frame must be used at once"


def test_a_changed_newer_frame_waits_only_the_short_bounded_time():
    brain, _, _, _ = make('done "ok"\n')
    store = ElementStore()
    store.receive({"table": "e1", "frame_seq": 1, "frame": [W, H], "elements": EL})
    brain.elements = store
    newer = Frame(b"", W, H, 2.0, seq=2, changed=True)
    started = time.monotonic()
    table = asyncio.run(brain._table_for(newer))
    elapsed = time.monotonic() - started
    assert table is store.latest
    assert 0.04 <= elapsed < 0.25, f"expected the 50 ms bound, waited {elapsed:.3f}s"


def test_an_unchanged_newer_frame_does_not_wait_for_the_table():
    brain, _, _, _ = make('done "ok"\n')
    store = ElementStore()
    store.receive({"table": "e1", "frame_seq": 1, "frame": [W, H], "elements": EL})
    brain.elements = store
    same = Frame(b"", W, H, 2.0, seq=2, changed=False)
    started = time.monotonic()
    table = asyncio.run(brain._table_for(same))
    elapsed = time.monotonic() - started
    assert table is store.latest and elapsed < 0.05


def test_a_newer_table_arriving_during_the_short_wait_is_used():
    brain, _, _, _ = make('done "ok"\n')
    store = ElementStore()
    store.receive({"table": "e1", "frame_seq": 1, "frame": [W, H], "elements": EL})
    brain.elements = store

    async def go():
        async def read_ax():
            await asyncio.sleep(0.01)
            store.receive({"table": "e2", "frame_seq": 2, "frame": [W, H], "elements": EL})

        reader = asyncio.create_task(read_ax())
        table = await brain._table_for(Frame(b"", W, H, 2.0, seq=2, changed=True))
        await reader
        return table

    table = asyncio.run(go())
    assert table is store.latest and table.table == "e2" and table.frame_seq == 2


class _QuietRing:
    changes = 0

    def __init__(self, changed=None):
        self.calls = []
        self.changed = changed

    async def wait_change_after(self, t, timeout, client_t=None):
        self.calls.append((t, timeout, client_t))
        return self.changed

    def latest(self, n=1):
        return []


def test_settle_without_a_mutating_command_returns_before_waiting():
    brain, _, _, _ = make('done "ok"\n')
    ring = _QuietRing()
    brain.ring = ring
    brain.cfg.dry_run = False
    brain._last_dispatch_t = brain.clock.now()
    brain._last_mutating_cmd = None
    assert asyncio.run(brain._settle()) is False
    assert ring.calls == []


def test_settle_waits_only_the_remaining_app_response_budget_and_clears_the_command():
    brain, _, _, _ = make('done "ok"\n')
    ring = _QuietRing()
    brain.ring = ring
    brain.cfg.dry_run = False
    brain.cfg.app_response_timeout_s = 0.30
    brain._last_dispatch_t = brain.clock.now() - 0.20
    brain._last_dispatch_client_t = None
    brain._last_posted_client_t = None
    brain._last_mutating_cmd = parse_line("click 10 10")
    brain._changes_at_mutation = 0
    no_change = asyncio.run(brain._settle())
    assert no_change is True
    assert len(ring.calls) == 1
    timeout = ring.calls[0][1]
    assert 0.08 <= timeout <= 0.11, f"expected ~0.10 s left of the 0.30 s budget, got {timeout:.3f}"
    assert brain._last_mutating_cmd is None
    assert any("No visible screen change after click 10 10" in f for f in brain.feedback)


def test_done_without_acting_does_not_run_settle():
    brain, _, _, _ = make('done "ok"\n', verify_done=False)
    brain.cfg.dry_run = False
    calls = []

    async def spy():
        calls.append(1)
        return False

    brain._settle = spy
    result = asyncio.run(brain.run("read the screen"))
    assert result.status == "done" and result.summary == "ok"
    assert calls == []


def test_an_already_interrupted_run_does_not_wait_for_user_idle():
    brain, provider, _, _ = make('done "ok"\n', verify_done=False, max_turns=2)
    idle_calls = []

    def user_idle():
        idle_calls.append(1)
        return 10.0

    brain.user_idle = user_idle
    brain.interrupted.set()
    started = time.monotonic()
    result = asyncio.run(brain.run("read the screen"))
    elapsed = time.monotonic() - started
    assert result.status == "done"
    assert idle_calls == []
    assert elapsed < 0.75, f"an interrupted run must resume without the old 1.5 s idle wait ({elapsed:.2f}s)"
    assert any("The user interrupted" in m.content for m in provider.calls[0]["messages"])


def test_a_refused_line_does_not_claim_the_user_interrupted():
    brain, provider, _, _ = make('done "ok"\n', verify_done=False, max_turns=2)
    brain.interrupt("command rejected")
    result = asyncio.run(brain.run("open SafeChat"))
    assert result.status == "done"
    text = "\n".join(m.content for m in provider.calls[0]["messages"])
    assert "The user interrupted" not in text
    assert "refused" in text and "act again" in text
    assert brain.interrupt_reason is None and not brain.interrupted.is_set()


def test_a_user_takeover_still_says_the_user_interrupted():
    brain, provider, _, _ = make('done "ok"\n', verify_done=False, max_turns=2)
    brain.interrupt("user key_down")
    asyncio.run(brain.run("open SafeChat"))
    assert any(
        "The user interrupted; re-check the screen before acting." in m.content for m in provider.calls[0]["messages"]
    )


def test_a_replan_interrupt_keeps_the_replan_note_without_claiming_a_user_takeover():
    brain, provider, _, _ = make('done "ok"\n', verify_done=False, max_turns=2)
    brain.feedback.append("The screen changed unexpectedly; re-plan from the new screenshot.")
    brain.interrupt("needs_replan")
    asyncio.run(brain.run("open SafeChat"))
    text = "\n".join(m.content for m in provider.calls[0]["messages"])
    assert "The user interrupted" not in text
    assert "The screen changed unexpectedly" in text


def test_frame_geometry_gate_accepts_wire_regions():
    assert not _frame_has_geometry(Frame(b"", 1280, 831, 1.0))
    assert _frame_has_geometry(Frame(b"", 1280, 831, 1.0, display=DisplayGeometry(1, 0, 0, 1512, 982, 2.0)))
    assert _frame_has_geometry(Frame(b"", 1280, 831, 1.0, meta={"region": [10, 20, 1512, 982]}))
    assert not _frame_has_geometry(Frame(b"", 1280, 831, 1.0, meta={"region": [10, 20, 0, 982]}))
    assert not _frame_has_geometry(Frame(b"", 1280, 831, 1.0, meta={"region": [10, 20, float("nan"), 982]}))


def test_a_wire_frame_maps_the_cursor_through_its_source_region():
    jpeg = encode_jpeg(Image.new("RGB", (1280, 831), "white"))
    session = Session(Config(log_sessions=False))
    try:
        session.display = 7
        session.displays = {7: {"id": 7, "origin": [10.0, 20.0], "width_pt": 1512.0, "height_pt": 982.0, "scale": 2.0}}
        session.media(HEADER.pack(1, 0.25, 1) + jpeg)
        meta = {"seq": 1, "display": 7, "scale": 2.0, "region": [10.0, 20.0, 1512.0, 982.0], "changed_rect": []}
        asyncio.run(session.receive(json.dumps({"type": "media.frame.meta", "data": meta})))
        frame = session.ring.newest()
        assert frame is not None
        assert frame.display == DisplayGeometry(7, 10.0, 20.0, 1512.0, 982.0, 2.0)
        brain, _, _, _ = make('done "ok"\n')
        brain.cursor = lambda: (10 + 640.5 * 1512 / 1280, 20 + 415.5 * 982 / 831)
        px = brain._cursor_px(frame)
        assert px is not None and abs(px[0] - 640) <= 1 and abs(px[1] - 415) <= 1
    finally:
        session.tasks.close()


def test_a_whole_display_wire_frame_uses_the_session_create_display():
    jpeg = encode_jpeg(Image.new("RGB", (1280, 831), "white"))
    session = Session(Config(log_sessions=False))
    try:
        session.display = 3
        session.displays = {
            3: {"id": 3, "origin": [-1920.0, 0.0], "width_pt": 1920.0, "height_pt": 1080.0, "scale": 1.0}
        }
        session.media(HEADER.pack(1, 0.25, 1) + jpeg)
        meta = {"seq": 1, "display": 3, "scale": 1.0, "changed_rect": []}
        asyncio.run(session.receive(json.dumps({"type": "media.frame.meta", "data": meta})))
        frame = session.ring.newest()
        assert frame is not None
        assert frame.display == DisplayGeometry(3, -1920.0, 0.0, 1920.0, 1080.0, 1.0)
        assert _frame_has_geometry(frame)
    finally:
        session.tasks.close()


def test_recovery_hints_cover_the_new_typing_refusals():
    from rashy.server.dispatch import RECOVERY_HINTS, recoverable

    assert recoverable("no_text_focus: no text field is focused", "background") == RECOVERY_HINTS["no_text_focus"]
    assert recoverable("type_unverified: only part typed", "background") == RECOVERY_HINTS["type_unverified"]
    assert "Click" in RECOVERY_HINTS["no_text_focus"] and "field" in RECOVERY_HINTS["type_unverified"]
