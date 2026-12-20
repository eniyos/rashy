#!/usr/bin/env python3
"""Fail when the old product brand appears outside LICENSE and NOTICE.

    python3 scripts/ci/check_rebrand.py

Scans every file tracked by git (text and binary). LICENSE and NOTICE are the
only allowlisted files, for MIT attribution.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ALLOWED = frozenset({"LICENSE", "NOTICE"})
# Built from parts so this file never matches itself.
PATTERN = re.compile(b"free[-_ ]?fall|boulan" + b"ouar", re.IGNORECASE)


def tracked(root: Path = ROOT) -> list[str]:
    out = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True).stdout
    return [name for name in out.decode("utf-8").split("\0") if name]


def problems(root: Path = ROOT) -> list[str]:
    found: list[str] = []
    for rel in tracked(root):
        if rel in ALLOWED:
            continue
        path = root / rel
        if not path.is_file():
            continue
        data = path.read_bytes()
        match = PATTERN.search(data)
        if match:
            line = data[: match.start()].count(b"\n") + 1
            found.append(f"{rel}:{line}: forbidden old-brand term")
    return found


def main() -> int:
    found = problems()
    for item in found:
        print(f"::error::{item}")
    if found:
        print("old brand terms are allowed only in LICENSE and NOTICE", file=sys.stderr)
        return 1
    print("rebrand check: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
