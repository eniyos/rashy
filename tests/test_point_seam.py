"""Pointer lane seam: cursor state follows only commands actually sent."""

from rashy.point.gestures import Gesture, Lane
from rashy.point.wire import Rect


def test_hold_does_not_update_cursor_so_next_small_move_is_measured_from_last_sent():
    cap = Rect(50, 40, 300, 200)
    lane = Lane(cap)
    assert lane.lines(Gesture("move", 0.5, 0.5)) == ["move 200 140"]
    assert lane.cursor == (200, 140)
    # A pending hold sends nothing: the pointer is still at the last move.
    assert lane.lines(Gesture("hold", 0.9, 0.9)) == []
    assert lane.cursor == (200, 140)
    # 1 px from the last sent point: under MOVE_MIN_PX, so it must be dropped.
    assert lane.lines(Gesture("move", 0.502, 0.5)) == []
    assert lane.cursor == (200, 140)


def test_hold_with_no_cursor_leaves_it_unset():
    lane = Lane(Rect(50, 40, 300, 200))
    assert lane.lines(Gesture("hold", 0.5, 0.5)) == []
    assert lane.cursor is None


def test_release_click_records_the_click_point_and_drag_records_the_drag_end():
    cap = Rect(50, 40, 300, 200)
    lane = Lane(cap)
    assert lane.lines(Gesture("hold", 0.2, 0.2)) == []
    assert lane.hold_from == (110, 80)
    # Release 1 px away -> click at the original press point (110, 80), not
    # at the rounded release point (111, 80).
    assert lane.lines(Gesture("release", 0.203, 0.2)) == ["click 110 80"]
    assert lane.cursor == (110, 80)

    assert lane.lines(Gesture("hold", 0.2, 0.2)) == []
    assert lane.lines(Gesture("release", 0.9, 0.9)) == ["drag 110 80 320 220"]
    assert lane.cursor == (320, 220)


def test_direct_gestures_update_cursor_to_their_point():
    cap = Rect(50, 40, 300, 200)
    lane = Lane(cap)
    assert lane.lines(Gesture("click", 0.0, 0.0)) == ["click 50 40"]
    assert lane.cursor == (50, 40)
    assert lane.lines(Gesture("double", 1.0, 1.0)) == ["double 349 239"]
    assert lane.cursor == (349, 239)
    assert lane.lines(Gesture("right", 0.5, 0.5)) == ["click 200 140 right"]
    assert lane.cursor == (200, 140)
    assert lane.lines(Gesture("scroll", 0.5, 0.5, ticks=1)) == ["scroll 200 140 0 -40"]
    assert lane.cursor == (200, 140)
