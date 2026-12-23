"""Exact screenshot-pixel <-> Quartz-point mapping across display modes and
window crops, plus the window command grammar (W3)."""

from __future__ import annotations

from PIL import Image

from rashy.act.mapping import Mapping
from rashy.capture.capturer import Capturer
from rashy.capture.gate import fit_size, frame_size
from rashy.clock import SessionClock
from rashy.commands import GUIDE_VERBS, MUTATING, Command, LineParser, NORM1000, Rejected, parse_line
from rashy.types import DisplayGeometry, Frame

# name, (origin_x, origin_y, width_pt, height_pt), pixel_scale, shot_w, shot_h
CASES = [
    ("retina 1512x982 capped at 1280", (0.0, 0.0, 1512.0, 982.0), 2.0, 1280, 831),
    ("retina 1470x956 native 2940", (0.0, 0.0, 1470.0, 956.0), 2.0, 2940, 1912),
    ("1x 1470x956 capped at 1280", (0.0, 0.0, 1470.0, 956.0), 1.0, 1280, 832),
    ("1x 1470x956 native", (0.0, 0.0, 1470.0, 956.0), 1.0, 1470, 956),
    ("private crop moved and resized", (1044.0, 662.0, 436.0, 288.0), 2.0, 872, 576),
    ("private crop on the left at 1x", (-120.0, 300.0, 640.0, 400.0), 1.0, 640, 400),
    ("second display negative origin", (-1920.0, -200.0, 1920.0, 1080.0), 1.0, 1280, 720),
    ("retina second display negative origin", (-2560.0, -360.0, 2560.0, 1440.0), 2.0, 1280, 720),
    ("changed resolution 1470x956@2", (0.0, 0.0, 1470.0, 956.0), 2.0, 1280, 832),
]


def fake_frame(w, h, *, display=None, meta=None):
    return Frame(b"", w, h, 1.0, display=display, meta=dict(meta or {}))


def test_for_frame_uses_the_frames_actual_region_and_size():
    for name, (ox, oy, w_pt, h_pt), scale, sw, sh in CASES:
        meta = {"display": 7, "scale": scale, "region": [ox, oy, w_pt, h_pt]}
        m = Mapping.for_frame(fake_frame(sw, sh, meta=meta))
        assert m.shot_w == sw and m.shot_h == sh, name
        assert m.source_rect == (ox, oy, w_pt, h_pt), name
        assert m.display_id == 7 and m.pixel_scale == scale, name
        # Downscale is frame pixels per backing pixel: 1 at native resolution.
        native = max(w_pt * scale, h_pt * scale)
        expected_downscale = max(sw, sh) / native
        assert abs(max(m.downscale) - expected_downscale) < 0.002, name
        px_pt_x, px_pt_y = w_pt / sw, h_pt / sh
        points = [(0, 0), (sw - 1, 0), (0, sh - 1), (sw // 2, sh // 2), (sw - 1, sh - 1)]
        points = [p for p in points if 0 <= p[0] < sw and 0 <= p[1] < sh]
        points += [(min(123, sw - 1), min(456, sh - 1))]
        for x, y in points:
            gx, gy = m.to_global(x, y)
            ex, ey = ox + (x + 0.5) * px_pt_x, oy + (y + 0.5) * px_pt_y
            # The global point lands within 2 screenshot pixels of the target.
            assert abs(gx - ex) <= 2 * px_pt_x, (name, x, y, gx, ex)
            assert abs(gy - ey) <= 2 * px_pt_y, (name, x, y, gy, ey)
            assert (ox <= gx < ox + w_pt) and (oy <= gy < oy + h_pt), name
            assert m.to_shot(gx, gy) == (x, y), (name, x, y, m.to_shot(gx, gy))
        # Clamped outside points stay on the frame; off-frame points do not map back.
        assert m.to_global(-100, -100) == m.to_global(0, 0), name
        assert m.to_global(sw + 100, sh + 100) == m.to_global(sw - 1, sh - 1), name
        assert m.to_shot(ox - 0.01, oy) is None and m.to_shot(ox, oy - 0.01) is None, name
        assert m.to_shot(ox + w_pt, oy) is None and m.to_shot(ox, oy + h_pt) is None, name


def test_global_corner_and_delta_are_exact_for_window_geometry():
    for name, (ox, oy, w_pt, h_pt), _scale, sw, sh in CASES:
        m = Mapping(sw, sh, ox, oy, w_pt, h_pt)
        assert m.to_global_corner(0, 0) == (round(ox, 1), round(oy, 1)), name
        gx, gy = m.to_global_corner(sw, sh)
        assert abs(gx - (ox + w_pt)) <= 0.051 and abs(gy - (oy + h_pt)) <= 0.051, name
        # window resize W H converts screenshot pixels to points by the same scale.
        dx, dy = m.scale_delta(sw, sh)
        assert abs(dx - w_pt) < 1e-9 and abs(dy - h_pt) < 1e-9, name
        half_x, half_y = m.scale_delta(100, 50)
        assert abs(half_x - 100 * w_pt / sw) < 1e-9 and abs(half_y - 50 * h_pt / sh) < 1e-9, name
        # Corners clamp to the frame.
        assert m.to_global_corner(-20, -20) == (round(ox, 1), round(oy, 1))
        assert m.to_global_corner(sw + 20, sh + 20) == m.to_global_corner(sw, sh)


def test_for_frame_prefers_meta_region_and_handles_local_and_stale_geometry():
    display = DisplayGeometry(3, -300.0, -50.0, 256.0, 192.0, 2.0)
    local = Mapping.for_frame(fake_frame(128, 96, display=display))
    assert local.source_rect == (-300.0, -50.0, 256.0, 192.0)
    assert local.to_global(0, 0) == (-299.0, -49.0)
    assert local.pixel_scale == 2.0
    # A wire frame (no frame.display) maps through meta region + scale.
    wire = Mapping.for_frame(
        fake_frame(128, 96, meta={"display": 3, "scale": 2.0, "region": [-300.0, -50.0, 256.0, 192.0]})
    )
    assert wire.to_global(0, 0) == (-299.0, -49.0)
    # Meta region is the frame's actual source rect even if a stale display object differs.
    cropped = Mapping.for_frame(
        fake_frame(
            872,
            576,
            display=DisplayGeometry(1, 0, 0, 1512, 982, 2),
            meta={"display": 1, "scale": 2.0, "region": [1044.0, 662.0, 436.0, 288.0]},
        )
    )
    assert cropped.source_rect == (1044.0, 662.0, 436.0, 288.0)
    gx, gy = cropped.to_global(436, 288)
    assert abs(gx - (1044 + 436.5 * 0.5)) < 0.11 and abs(gy - (662 + 288.5 * 0.5)) < 0.11
    # Malformed metadata falls back to the display, then to identity pixels.
    bad = Mapping.for_frame(fake_frame(64, 48, display=DisplayGeometry(4, 10, 20, 64, 48, 1), meta={"region": [1, 2]}))
    assert bad.source_rect == (10.0, 20.0, 64.0, 48.0)
    plain = Mapping.for_frame(fake_frame(64, 48, meta={"scale": 2.0}))
    assert plain.source_rect == (0.0, 0.0, 64.0, 48.0) and plain.to_global(10, 10) == (10.5, 10.5)
    assert plain.to_shot(float("nan"), 1) is None


def test_changed_resolution_maps_through_the_new_bounds():
    old = Mapping.for_frame(
        fake_frame(1280, 831, meta={"display": 1, "scale": 2.0, "region": [0.0, 0.0, 1512.0, 982.0]})
    )
    new = Mapping.for_frame(
        fake_frame(1280, 832, meta={"display": 1, "scale": 2.0, "region": [0.0, 0.0, 1470.0, 956.0]})
    )
    assert old.to_global(1279, 830) != new.to_global(1279, 830)
    gx, gy = new.to_global(640, 416)
    assert abs(gx - (640.5 * 1470 / 1280)) <= 2 * 1470 / 1280
    assert abs(gy - (416.5 * 956 / 832)) <= 2 * 956 / 832
    assert new.to_shot(gx, gy) == (640, 416)


def test_frame_size_matches_the_macos_client():
    assert frame_size(1512, 982, 2) == (1280, 831)
    assert frame_size(1470, 956, 1) == (1280, 832)
    assert frame_size(1470, 956, 2) == (1280, 832)
    assert frame_size(800, 600, 1) == (800, 600)
    assert frame_size(2940, 1912, 1, max_edge=1280) == (1280, 832)
    assert fit_size(3024, 1964, 1280) == (1280, 831)
    assert fit_size(800, 600, 1280) == (800, 600)


def test_capturer_frames_map_through_their_display():
    class Backend:
        name = "fake"

        def __init__(self, size):
            self.size = size
            self.images = []

        color = "white"

        def grab(self, display, max_edge):
            img = Image.new("RGB", self.size, self.color)
            self.images.append(img)
            return img

    display = DisplayGeometry(1, 100.0, 50.0, 1512.0, 982.0, 2.0)
    changed = DisplayGeometry(1, 100.0, 50.0, 1470.0, 956.0, 2.0)
    current = [display]
    backend = Backend((1280, 831))
    cap = Capturer(backend, display, SessionClock(), displays=lambda: list(current))
    frame = cap.capture_once()
    assert frame is not None and frame.display == display and (frame.width, frame.height) == (1280, 831)
    assert frame.meta["region"] == [100.0, 50.0, 1512.0, 982.0] and frame.meta["scale"] == 2.0
    m = Mapping.for_frame(frame)
    gx, gy = m.to_global(640, 415)
    assert abs(gx - (100 + 640.5 * 1512 / 1280)) <= 2 * 1512 / 1280
    assert abs(gy - (50 + 415.5 * 982 / 831)) <= 2 * 982 / 831
    # A changed display mode (new bounds/scale, new frame size) maps exactly too.
    current[:] = [changed]
    assert cap.refresh_display(force=True)
    assert cap.display == changed
    backend.size = (1280, 832)
    backend.color = "black"  # enough change for the gate to keep the next frame
    frame2 = cap.capture_once()
    m2 = Mapping.for_frame(frame2)
    assert m2.source_rect == (100.0, 50.0, 1470.0, 956.0)
    gx2, gy2 = m2.to_global(640, 416)
    assert abs(gx2 - (100 + 640.5 * 1470 / 1280)) <= 2 * 1470 / 1280
    assert abs(gy2 - (50 + 416.5 * 956 / 832)) <= 2 * 956 / 832


# ------------------------------------------------------------- window commands
def test_window_commands_parse_and_classify():
    move = parse_line("window move 10 20", width=1280, height=800)
    assert isinstance(move, Command) and move.verb == "window"
    assert move.args == {"op": "move", "x": 10, "y": 20} and move.raw == "window move 10 20"
    resize = parse_line("window resize 640 400", width=1280, height=800)
    assert isinstance(resize, Command) and resize.args == {"op": "resize", "w": 640, "h": 400}
    for line, op in [("window maximize", "maximize"), ("window close", "close")]:
        c = parse_line(line, width=1280, height=800)
        assert isinstance(c, Command) and c.verb == "window" and c.args == {"op": op}, line
    assert parse_line("- window move 10, 20").args == {"op": "move", "x": 10, "y": 20}
    assert parse_line("window move 10.6 20.4").args == {"op": "move", "x": 11, "y": 20}
    # Mutating (safety and action tracking), never guide-safe, never a pointer target.
    assert "window" in MUTATING
    assert "window" not in GUIDE_VERBS
    # Bounds checks.
    for line in [
        "window move 1280 10",
        "window move 10 800",
        "window move -1 10",
        "window resize 0 10",
        "window resize 10 0",
        "window resize -5 10",
        "window resize 1281 10",
        "window resize 10 801",
        "window move 10",
        "window move 10 20 30",
        "window resize 10",
        "window resize 10 20 30",
        "window maximize 3",
        "window close 3",
        "window",
        "window go",
    ]:
        assert isinstance(parse_line(line, width=1280, height=800), Rejected), line
    # Without dimensions only positivity is required.
    assert parse_line("window resize 5000 4000").args == {"op": "resize", "w": 5000, "h": 4000}
    assert parse_line("Window settings") is None
    assert parse_line("Window move the mouse to the corner") is None


def test_window_commands_convert_from_the_1000_grid():
    p = LineParser(width=1280, height=800, space=NORM1000)
    out = p.feed("window move 500 250\nwindow resize 500 250\nwindow maximize\nwindow close\n")
    assert [c.verb for c in out] == ["window"] * 4
    assert out[0].args == {"op": "move", "x": 640, "y": 200} and out[0].raw == "window move 640 200"
    assert out[1].args == {"op": "resize", "w": 640, "h": 200} and out[1].raw == "window resize 640 200"
    assert out[2].args == {"op": "maximize"} and out[2].raw == "window maximize"
    assert out[3].args == {"op": "close"} and out[3].raw == "window close"
    assert out[0].source and out[1].source
    assert out[2].source is None and out[3].source is None
