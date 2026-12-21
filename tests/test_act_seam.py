"""Client seam: live Unicode posting stays inside CGEvent's UTF-16 limit."""

from types import SimpleNamespace

from rashy.act.events import HeldState, plan_events
from rashy.act.mapping import Mapping
from rashy.act.quartz import QuartzBackend, split_utf16
from rashy.commands import parse_line

MAPPING = Mapping(shot_w=100, shot_h=100, origin_x=0, origin_y=0, width_pt=100, height_pt=100)


def plan(line):
    return plan_events(parse_line(line), MAPPING, HeldState())


def utf16_units(text: str) -> int:
    return len(text.encode("utf-16-le")) // 2


def test_split_utf16_keeps_pieces_within_the_cgevent_limit():
    text = "😀" * 11 + "tail"
    chunks = split_utf16(text)
    assert "".join(chunks) == text
    assert all(0 < utf16_units(chunk) <= 20 for chunk in chunks)
    assert chunks == ["😀" * 10, "😀tail"]
    assert split_utf16("x" * 45) == ["x" * 20, "x" * 20, "x" * 5]
    # ASCII plan chunks stay unchanged for the parser parity fixture.
    assert [len(e.text) for e in plan('type "' + "x" * 45 + '"')] == [20, 20, 5]


def test_quartz_backend_splits_long_unicode_events_before_posting():
    backend = QuartzBackend.__new__(QuartzBackend)
    backend.source = None
    backend.down_codes = {}
    backend.down_flags = {}
    backend._tag = lambda ev: None
    posted = []
    backend._post = lambda ev, flags: posted.append((ev, flags))
    written = []

    def set_unicode(ev, length, text):
        written.append((ev, length, text))

    backend.Q = SimpleNamespace(
        CGEventCreateKeyboardEvent=lambda source, code, down: (code, down),
        CGEventKeyboardSetUnicodeString=set_unicode,
    )
    text = "😀" * 11 + "tail"
    backend.post(plan_events(parse_line('type "' + text + '"'), MAPPING, HeldState())[0])
    assert "".join(w[2] for w in written[::2]) == text
    assert all(0 < w[1] <= 20 for w in written)
    assert [w[2] for w in written] == ["😀" * 10, "😀" * 10, "😀tail", "😀tail"]
    assert len(posted) == 4
