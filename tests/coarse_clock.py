"""Run a test with a coarse clock, like a system timer tick.

time.monotonic and time.perf_counter on a coarse clock advance in steps of
about 15.6 ms, so two reads a few milliseconds apart are often equal. A test
that only passes when they differ can flake on any loaded host.
`as_coarse_clock` rounds both clocks down to 15.625 ms steps for the rest of
the test, so a coarse clock is always exercised.
"""

from __future__ import annotations

import math
import time

TICK_S = 0.015625  # 1/64 s


def as_coarse_clock(monkeypatch) -> None:
    """Make time.monotonic and time.perf_counter tick in 15.625 ms steps."""
    mono, perf = time.monotonic, time.perf_counter
    monkeypatch.setattr(time, "monotonic", lambda: math.floor(mono() / TICK_S) * TICK_S)
    monkeypatch.setattr(time, "perf_counter", lambda: math.floor(perf() / TICK_S) * TICK_S)
