"""Continuous change-gated capture loop on a background thread."""

from __future__ import annotations

import threading
import time
from typing import Callable

from PIL import Image

from ..clock import SessionClock
from ..types import DisplayGeometry, Frame
from .gate import ChangeGate, encode_jpeg
from .ring import FrameRing


class Capturer:
    """Grabs the chosen display at up to `fps`, keeps changed (or heartbeat)
    frames, encodes them to JPEG and pushes them into a FrameRing."""

    def __init__(
        self,
        backend,
        display: DisplayGeometry,
        clock: SessionClock,
        ring: FrameRing | None = None,
        *,
        fps: float = 4.0,
        max_edge: int = 1280,
        jpeg_quality: int = 70,
        gate: ChangeGate | None = None,
        on_frame: Callable[[Frame], None] | None = None,
        on_capture_lost: Callable[[], None] | None = None,
        displays: Callable[[], list[DisplayGeometry]] | None = None,
    ):
        self.backend = backend
        self.display = display
        self.clock = clock
        self.ring = ring or FrameRing()
        self.fps = fps
        self.max_edge = max_edge
        self.jpeg_quality = jpeg_quality
        self.gate = gate or ChangeGate()
        self.on_frame = on_frame
        self.on_capture_lost = on_capture_lost
        # Optional display enumerator: when given, pick up a changed display
        # resolution/scale at most once a second (pass capture.displays.list_displays).
        self.displays = displays
        self._display_checked = 0.0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self.stats = {"grabs": 0, "kept": 0, "errors": 0, "grab_ms": 0.0, "encode_ms": 0.0}
        self.last_error: str | None = None

    def refresh_display(self, force: bool = False) -> bool:
        """Follow the captured display's current bounds/scale when its
        resolution or mode changed. True when the geometry was updated."""
        now = time.monotonic()
        if not force and now - self._display_checked < 1.0:
            return False
        self._display_checked = now
        if self.displays is None:
            return False
        try:
            current = self.displays()
        except Exception:
            return False
        for d in current:
            if d.display_id != self.display.display_id:
                continue
            old = self.display
            if (d.x, d.y, d.width_pt, d.height_pt, d.scale) != (
                old.x,
                old.y,
                old.width_pt,
                old.height_pt,
                old.scale,
            ):
                self.display = d
                return True
            break
        return False

    def capture_once(self) -> Frame | None:
        t = self.clock.now()
        self.refresh_display()
        t0 = time.monotonic()
        img: Image.Image = self.backend.grab(self.display, self.max_edge)
        t1 = time.monotonic()
        self.stats["grabs"] += 1
        self.stats["grab_ms"] = round((t1 - t0) * 1000, 1)
        keep, changed, score = self.gate.check(img, t)
        if not keep:
            # The screen still matches the newest kept frame: record that so the
            # observation clock measures real staleness, not gate hold time.
            newest = self.ring.newest()
            if newest is not None:
                newest.meta["verified_t"] = t
            return None
        jpeg = encode_jpeg(img, self.jpeg_quality)
        self.stats["encode_ms"] = round((time.monotonic() - t1) * 1000, 1)
        self.stats["kept"] += 1
        d = self.display
        frame = Frame(
            jpeg=jpeg,
            width=img.width,
            height=img.height,
            t=t,
            display=d,
            changed=changed,
            diff=round(score, 2),
            meta={
                "grab_ms": self.stats["grab_ms"],
                "encode_ms": self.stats["encode_ms"],
                "backend": self.backend.name,
                "display": d.display_id,
                "scale": d.scale,
                "region": [d.x, d.y, d.width_pt, d.height_pt],
            },
        )
        self.ring.push(frame)
        if self.on_frame:
            self.on_frame(frame)
        return frame

    def _run(self) -> None:
        period = 1.0 / max(self.fps, 0.1)
        while not self._stop.is_set():
            start = time.monotonic()
            try:
                self.capture_once()
            except Exception as exc:
                self.stats["errors"] += 1
                self.last_error = str(exc)
                # Before the first frame there is no stale observation to act on.
                if self.on_capture_lost is not None and not self._stop.is_set() and self.ring.newest() is not None:
                    self.on_capture_lost()
                    break
            elapsed = time.monotonic() - start
            self._stop.wait(max(0.0, period - elapsed))

    def start(self) -> "Capturer":
        if self._thread is None:
            self._thread = threading.Thread(target=self._run, name="rashy-capture", daemon=True)
            self._thread.start()
        return self

    def stop(self) -> None:
        self._stop.set()
        if self._thread:
            self._thread.join(timeout=2.0)
            self._thread = None
