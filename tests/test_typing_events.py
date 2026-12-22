"""Python event planner typing contract, matching Swift EventPlan.typeUnits:
chunks of at most 20 UTF-16 units on grapheme/scalar boundaries (never a
broken surrogate pair), Return key events for newlines and Tab for tabs."""

from rashy.act.events import TYPE_CHUNK, HeldState, plan_events, type_events
from rashy.act.keys import KEY_CODES
from rashy.act.mapping import Mapping
from rashy.commands import parse_line


def _units(text: str) -> int:
    return len(text.encode("utf-16-le")) // 2


def _type(text: str, flags: int = 0):
    return type_events(text, flags)


def test_plain_text_chunks_at_twenty_utf16_units():
    evs = _type("x" * 45)
    assert [e.kind for e in evs] == ["unicode"] * 3
    assert [e.text for e in evs] == ["x" * 20, "x" * 20, "x" * 5]
    assert all(_units(e.text) <= TYPE_CHUNK for e in evs)


def test_astral_characters_are_chunked_by_utf16_units_without_splitting_pairs():
    text = "a" * 18 + "😀" + "b"
    evs = _type(text)
    assert [e.text for e in evs] == ["a" * 18 + "😀", "b"]
    assert all(_units(e.text) <= TYPE_CHUNK for e in evs)
    # A chunk boundary before an astral character leaves the previous chunk
    # below the limit rather than splitting the surrogate pair.
    text = "a" * 19 + "😀" + "b"
    evs = _type(text)
    assert [e.text for e in evs] == ["a" * 19, "😀b"]
    assert "".join(e.text for e in evs) == text
    assert all(_units(e.text) <= TYPE_CHUNK for e in evs)


def test_emoji_graphemes_stay_whole_and_oversized_ones_split_by_scalar():
    family = "👨‍👩‍👧‍👦"  # one grapheme, 11 UTF-16 units
    assert _units(family) == 11
    evs = _type("a" * 15 + family)
    assert [e.text for e in evs] == ["a" * 15, family]
    thumb = "👍🏽"  # base + skin-tone modifier, 4 UTF-16 units
    evs = _type("a" * 19 + thumb + "b")
    assert [e.text for e in evs] == ["a" * 19, thumb + "b"]

    giant = "a" + "\u0301" * 25  # one grapheme of 26 UTF-16 units
    evs = _type(giant)
    assert len(evs) >= 2 and "".join(e.text for e in evs) == giant
    assert all(_units(e.text) <= TYPE_CHUNK for e in evs)
    assert all(e.text and not any(0xD800 <= ord(c) <= 0xDFFF for c in e.text) for e in evs)


def test_newlines_and_tabs_become_return_and_tab_key_events():
    evs = _type("hi\nthere\t!", flags=0x100)
    assert [(e.kind, e.key, e.text) for e in evs] == [
        ("unicode", None, "hi"),
        ("key_down", "return", None),
        ("key_up", "return", None),
        ("unicode", None, "there"),
        ("key_down", "tab", None),
        ("key_up", "tab", None),
        ("unicode", None, "!"),
    ]
    assert evs[1].keycode == KEY_CODES["return"] and evs[4].keycode == KEY_CODES["tab"]
    assert all(e.flags == 0x100 for e in evs)

    # CRLF and a lone CR are Return too; CRLF is one Return, as in Swift Character.
    for text, returns in [("a\r\nb", 1), ("a\rb", 1), ("a\n\nb", 2)]:
        events = _type(text)
        assert sum(1 for e in events if e.kind == "key_down" and e.key == "return") == returns, text


def test_plan_events_routes_type_through_the_same_pipeline():
    mapping = Mapping(shot_w=100, shot_h=100, origin_x=0, origin_y=0, width_pt=100, height_pt=100)
    evs = plan_events(parse_line('type "one\\ntwo"', width=100, height=100), mapping, HeldState())
    assert [(e.kind, e.key or e.text) for e in evs] == [
        ("unicode", "one"),
        ("key_down", "return"),
        ("key_up", "return"),
        ("unicode", "two"),
    ]
