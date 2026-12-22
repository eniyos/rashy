"""Command -> list of OS input events. Pure, so dry-run and tests see exactly
what live mode would post."""

from __future__ import annotations

import unicodedata
from dataclasses import dataclass, field

from ..commands import Command
from .keys import KEY_CODES, MODIFIERS, flags_for
from .mapping import Mapping


@dataclass
class OSEvent:
    kind: str  # mouse_move | mouse_down | mouse_up | mouse_drag | key_down | key_up | scroll | unicode | sleep
    x: float | None = None
    y: float | None = None
    button: str = "left"
    click_state: int = 1
    keycode: int | None = None
    key: str | None = None
    flags: int = 0
    text: str | None = None
    dx: int = 0
    dy: int = 0
    ms: int = 0

    def describe(self) -> str:
        if self.kind in {"mouse_move", "mouse_down", "mouse_up", "mouse_drag"}:
            extra = f" {self.button}" if self.kind != "mouse_move" else ""
            cs = f" n={self.click_state}" if self.kind in {"mouse_down", "mouse_up"} and self.click_state > 1 else ""
            fl = f" flags=0x{self.flags:x}" if self.flags else ""
            where = "cursor" if self.x is None or self.y is None else f"{self.x:.1f},{self.y:.1f}"
            return f"{self.kind}({where}){extra}{cs}{fl}"
        if self.kind in {"key_down", "key_up"}:
            fl = f" flags=0x{self.flags:x}" if self.flags else ""
            return f"{self.kind}({self.key}=0x{self.keycode:02x}){fl}"
        if self.kind == "scroll":
            return f"scroll({self.x:.1f},{self.y:.1f} dx={self.dx} dy={self.dy})"
        if self.kind == "unicode":
            t = self.text or ""
            return f"unicode({t[:40]!r}{'...' if len(t) > 40 else ''})"
        if self.kind == "sleep":
            return f"sleep({self.ms}ms)"
        return self.kind


@dataclass
class HeldState:
    keys: list[str] = field(default_factory=list)  # in press order
    button: str | None = None

    @property
    def modifiers(self) -> list[str]:
        return [k for k in self.keys if k in MODIFIERS]

    @property
    def flags(self) -> int:
        return flags_for(self.modifiers)

    def describe(self) -> str:
        parts = list(self.keys)
        if self.button:
            parts.append(f"mouse:{self.button}")
        return ", ".join(parts) if parts else "none"


# Pixels per scroll "line" in the screenshot space the model sees.
SCROLL_PX_PER_LINE = 40
TYPE_CHUNK = 20  # CGEventKeyboardSetUnicodeString handles up to 20 UTF-16 units


def _utf16_units(text: str) -> int:
    return len(text.encode("utf-16-le")) // 2


def _graphemes(text: str):
    """Approximate the Swift Character segmentation: keep combining marks,
    variation selectors, emoji modifiers, ZWJ sequences, keycaps and flag
    pairs with their base, and CRLF as one cluster."""
    i, n = 0, len(text)
    while i < n:
        start = i
        ch = text[i]
        if ch == "\r" and i + 1 < n and text[i + 1] == "\n":
            yield "\r\n"
            i += 2
            continue
        i += 1
        if 0x1F1E6 <= ord(ch) <= 0x1F1FF and i < n and 0x1F1E6 <= ord(text[i]) <= 0x1F1FF:
            i += 1
        while i < n:
            c = text[i]
            o = ord(c)
            if (
                unicodedata.combining(c)
                or unicodedata.category(c) in ("Mn", "Me")
                or o in (0xFE0E, 0xFE0F, 0x20E3)
                or 0x1F3FB <= o <= 0x1F3FF
            ):
                i += 1
                continue
            if o == 0x200D:
                i += 2 if i + 1 < n else 1
                continue
            break
        yield text[start:i]


def type_events(text: str, flags: int = 0) -> list[OSEvent]:
    """The typing pipeline, matching Swift EventPlan.typeUnits: unicode
    chunks of at most TYPE_CHUNK UTF-16 units on grapheme (or scalar for an
    oversized grapheme) boundaries, Return key events for newlines, and Tab
    key events for tabs."""
    evs: list[OSEvent] = []
    chunk: list[str] = []
    units = 0

    def flush() -> None:
        nonlocal units
        if chunk:
            evs.append(OSEvent("unicode", text="".join(chunk), flags=flags))
            chunk.clear()
            units = 0

    def add(piece: str, piece_units: int) -> None:
        nonlocal units
        if units + piece_units > TYPE_CHUNK and chunk:
            flush()
        chunk.append(piece)
        units += piece_units

    def key(name: str) -> None:
        evs.append(OSEvent("key_down", keycode=KEY_CODES[name], key=name, flags=flags))
        evs.append(OSEvent("key_up", keycode=KEY_CODES[name], key=name, flags=flags))

    for ch in _graphemes(text):
        if ch in ("\n", "\r", "\r\n"):
            flush()
            key("return")
        elif ch == "\t":
            flush()
            key("tab")
        else:
            n = _utf16_units(ch)
            if n > TYPE_CHUNK:
                flush()
                for scalar in ch:
                    add(scalar, _utf16_units(scalar))
            else:
                add(ch, n)
    flush()
    return evs


def plan_events(cmd: Command, mapping: Mapping | None, held: HeldState) -> list[OSEvent]:
    """Translate one command. Mutates `held` for hold/release."""
    a = cmd.args
    f = held.flags
    v = cmd.verb
    if v in {"move", "click", "double", "scroll", "drag"} and mapping is None:
        raise ValueError("pointer command without a frame mapping")

    if v == "move":
        x, y = mapping.to_global(a["x"], a["y"])
        if held.button:  # moving with a held button is a drag
            return [OSEvent("mouse_drag", x, y, button=held.button, flags=f)]
        return [OSEvent("mouse_move", x, y, flags=f)]

    if v in {"click", "double"}:
        x, y = mapping.to_global(a["x"], a["y"])
        button = a.get("button", "left")
        count = 2 if v == "double" else a.get("count", 1)
        evs = [OSEvent("mouse_move", x, y, flags=f)]
        for n in range(1, count + 1):
            evs.append(OSEvent("mouse_down", x, y, button=button, click_state=n, flags=f))
            evs.append(OSEvent("mouse_up", x, y, button=button, click_state=n, flags=f))
        return evs

    if v == "drag":
        x1, y1 = mapping.to_global(a["x1"], a["y1"])
        x2, y2 = mapping.to_global(a["x2"], a["y2"])
        evs = [OSEvent("mouse_move", x1, y1, flags=f), OSEvent("mouse_down", x1, y1, flags=f), OSEvent("sleep", ms=50)]
        steps = 8
        for i in range(1, steps + 1):
            evs.append(OSEvent("mouse_drag", x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps, flags=f))
            evs.append(OSEvent("sleep", ms=12))
        evs.append(OSEvent("mouse_up", x2, y2, flags=f))
        return evs

    if v == "scroll":
        x, y = mapping.to_global(a["x"], a["y"])
        # Model gives pixel deltas in screenshot space (positive dy = content moves
        # down the page, i.e. scroll down). CGEvent line units: negative = down.
        lines_y = -round(a["dy"] / SCROLL_PX_PER_LINE) if a["dy"] else 0
        lines_x = -round(a["dx"] / SCROLL_PX_PER_LINE) if a["dx"] else 0
        if a["dy"] and lines_y == 0:
            lines_y = -1 if a["dy"] > 0 else 1
        if a["dx"] and lines_x == 0:
            lines_x = -1 if a["dx"] > 0 else 1
        return [OSEvent("mouse_move", x, y, flags=f), OSEvent("scroll", x, y, dx=lines_x, dy=lines_y, flags=f)]

    if v == "type":
        return type_events(a["text"], f)

    if v == "press":
        keys = a["keys"]
        mods = [k for k in keys if k in MODIFIERS]
        mains = [k for k in keys if k not in MODIFIERS] or []
        flags = f | flags_for(mods)
        evs = []
        acc = f
        for m in mods:
            acc |= flags_for([m])
            evs.append(OSEvent("key_down", keycode=KEY_CODES[m], key=m, flags=acc))
        for k in mains:
            evs.append(OSEvent("key_down", keycode=KEY_CODES[k], key=k, flags=flags))
            evs.append(OSEvent("key_up", keycode=KEY_CODES[k], key=k, flags=flags))
        for m in reversed(mods):
            acc &= ~flags_for([m]) | f
            evs.append(OSEvent("key_up", keycode=KEY_CODES[m], key=m, flags=acc))
        return evs

    if v == "hold" and a["key"] == "mouse":
        if held.button:
            return []
        held.button = a.get("button", "left")
        return [OSEvent("mouse_down", button=held.button, flags=f)]

    if v == "release" and a["key"] == "mouse":
        if not held.button:
            return []
        button, held.button = held.button, None
        return [OSEvent("mouse_up", button=button, flags=f)]

    if v == "hold":
        k = a["key"]
        if k in held.keys:
            return []
        held.keys.append(k)
        return [OSEvent("key_down", keycode=KEY_CODES[k], key=k, flags=held.flags)]

    if v == "release":
        k = a["key"]
        if k == "all":
            return release_all(held)
        if k not in held.keys:
            return []
        held.keys.remove(k)
        return [OSEvent("key_up", keycode=KEY_CODES[k], key=k, flags=held.flags)]

    if v == "wait":
        return [OSEvent("sleep", ms=a["ms"])]

    return []  # say, done, note, task, inspect: no OS input


def release_all(held: HeldState) -> list[OSEvent]:
    evs = []
    if held.button:
        evs.append(OSEvent("mouse_up", button=held.button))
        held.button = None
    while held.keys:
        k = held.keys.pop()
        evs.append(OSEvent("key_up", keycode=KEY_CODES[k], key=k, flags=held.flags))
    return evs
