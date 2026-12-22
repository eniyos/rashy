"""Screenshot pixels <-> global display points. Pure math, unit tested.

The model sees a downscaled screenshot of one frame: a whole display, or a
cropped region around the target app's windows (Private mode). CGEvent wants
Quartz global points: origin at the main display's top-left, Y down,
secondary displays offset by their bounds origin (which can be negative).
Retina is handled by mapping to points, never backing pixels. No Y flip is
needed because Quartz global space is already top-left based (AppKit's
NSScreen space is the bottom-left one).

The geometry comes from the frame itself: the actual pixel dimensions
(`frame.width` x `frame.height`) and the Quartz source rect the pixels cover
— `frame.meta["region"]` from the macOS client (always sent, whole display or
window crop), or `frame.display` for local capture. That keeps mapping exact
for 1x/2x displays, downscaled frames, moved or resized windows, changed
display resolutions and negative multi-display origins.
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from ..types import Frame


def _valid_region(meta) -> tuple[float, float, float, float] | None:
    if not isinstance(meta, dict):
        return None
    region = meta.get("region")
    if not isinstance(region, (list, tuple)) or len(region) != 4:
        return None
    vals: list[float] = []
    for v in region:
        if isinstance(v, bool) or not isinstance(v, (int, float)):
            return None
        f = float(v)
        if not math.isfinite(f):
            return None
        vals.append(f)
    if vals[2] <= 0 or vals[3] <= 0:
        return None
    return vals[0], vals[1], vals[2], vals[3]


def _positive_scale(value) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    f = float(value)
    return f if math.isfinite(f) and f > 0 else None


@dataclass(frozen=True)
class Mapping:
    shot_w: int
    shot_h: int
    origin_x: float
    origin_y: float
    width_pt: float
    height_pt: float
    display_id: int = 0
    pixel_scale: float = 1.0  # backing pixels per point at capture (1x/2x)

    @classmethod
    def for_frame(cls, frame: Frame) -> "Mapping":
        """Mapping derived from the frame's actual pixel size and source rect."""
        meta = frame.meta if isinstance(frame.meta, dict) else {}
        region = _valid_region(meta)
        d = frame.display
        meta_scale = _positive_scale(meta.get("scale"))
        meta_id = meta.get("display")
        display_id = (
            meta_id if isinstance(meta_id, int) and not isinstance(meta_id, bool) else (d.display_id if d else 0)
        )
        if region is not None:
            ox, oy, w_pt, h_pt = region
            scale = meta_scale or (d.scale if d is not None and d.scale > 0 else 1.0)
            return cls(frame.width, frame.height, ox, oy, w_pt, h_pt, display_id, scale)
        if d is not None:
            scale = d.scale if d.scale > 0 else (meta_scale or 1.0)
            return cls(frame.width, frame.height, d.x, d.y, d.width_pt, d.height_pt, d.display_id, scale)
        return cls(
            frame.width,
            frame.height,
            0.0,
            0.0,
            float(frame.width),
            float(frame.height),
            display_id,
            meta_scale or 1.0,
        )

    @property
    def source_rect(self) -> tuple[float, float, float, float]:
        """Quartz global rect (x, y, w, h) the frame's pixels cover."""
        return (self.origin_x, self.origin_y, self.width_pt, self.height_pt)

    @property
    def frame_scale(self) -> tuple[float, float]:
        """Frame pixels per point, per axis (pixel_scale * downscale)."""
        return (self.shot_w / max(self.width_pt, 1e-4), self.shot_h / max(self.height_pt, 1e-4))

    @property
    def downscale(self) -> tuple[float, float]:
        """Frame pixels per backing pixel, per axis (1 at native resolution)."""
        ps = self.pixel_scale if self.pixel_scale and self.pixel_scale > 0 else 1.0
        fx, fy = self.frame_scale
        return (fx / ps, fy / ps)

    def to_global(self, x: float, y: float) -> tuple[float, float]:
        x = min(max(x, 0), self.shot_w - 1)
        y = min(max(y, 0), self.shot_h - 1)
        gx = self.origin_x + (x + 0.5) * self.width_pt / self.shot_w
        gy = self.origin_y + (y + 0.5) * self.height_pt / self.shot_h
        return round(gx, 1), round(gy, 1)

    def to_global_corner(self, x: float, y: float) -> tuple[float, float]:
        """Screenshot grid point (a pixel edge) in global points: 0 is the
        source rect's left/top edge, shot_w/shot_h its right/bottom edge."""
        cx = min(max(float(x), 0.0), float(self.shot_w))
        cy = min(max(float(y), 0.0), float(self.shot_h))
        gx = self.origin_x + cx * self.width_pt / self.shot_w
        gy = self.origin_y + cy * self.height_pt / self.shot_h
        return round(gx, 1), round(gy, 1)

    def to_shot(self, gx: float, gy: float) -> tuple[int, int] | None:
        """Global point -> screenshot pixel, or None if not on this frame."""
        if not (math.isfinite(gx) and math.isfinite(gy)):
            return None
        lx, ly = gx - self.origin_x, gy - self.origin_y
        if not (0 <= lx < self.width_pt and 0 <= ly < self.height_pt):
            return None
        return int(lx * self.shot_w / self.width_pt), int(ly * self.shot_h / self.height_pt)

    def scale_delta(self, dx: float, dy: float) -> tuple[float, float]:
        return dx * self.width_pt / self.shot_w, dy * self.height_pt / self.shot_h
