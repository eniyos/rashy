"""The client's OS, from `platform` in session.create: macOS.

Rashy is macOS-only. The brain keeps the `platform` field so a client that
names it is checked against the one supported OS; a client that names none
gets the brain's own OS, macOS.
"""

from __future__ import annotations

PLATFORMS = ("macos",)
PLATFORM_NAMES = {"macos": "macOS"}


def local_platform() -> str:
    """The brain's own OS: macOS."""
    return "macos"


def resolve_platform(platform: str | None) -> str:
    if platform is None:
        return local_platform()
    if platform not in PLATFORMS:
        raise ValueError(f"unknown platform {platform!r}")
    return platform
