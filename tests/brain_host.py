"""Run the brain's host-dependent parts as on macOS.

Rashy is macOS-only: a client only talks to a brain on its own machine
(loopback), so the brain always reads macOS key names (act/keys.py) and its
own OS is macOS (platforms.py). Gate and hold tests pin both with
`as_brain_host`, so a test does not depend on the machine running it
(tests/conftest.py checks it).
"""

from __future__ import annotations

import sys
import types

# The host the running test pinned with as_brain_host; None: not pinned.
HOST: str | None = None


def as_brain_host(monkeypatch, platform: str = "macos") -> None:
    """Make the brain read key names and its own OS as on macOS."""
    if platform != "macos":
        raise ValueError(f"Rashy is macOS-only, not {platform!r}")
    import rashy.act.keys as keys
    import rashy.brain.prompt as prompt
    import rashy.platforms as platforms

    monkeypatch.setattr(sys.modules[__name__], "HOST", platform)
    monkeypatch.setattr(keys, "sys", types.SimpleNamespace(platform="darwin"))
    monkeypatch.setattr(platforms, "local_platform", lambda: "macos")
    monkeypatch.setattr(prompt, "local_platform", lambda: "macos")


def pinned() -> bool:
    """Does the brain read key names like a chosen OS rather than the one
    running the test (as_brain_host, or a test's own sys for act/keys.py)?"""
    import rashy.act.keys as keys

    return keys.sys is not sys
