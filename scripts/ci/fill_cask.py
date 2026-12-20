#!/usr/bin/env python3
"""Fill a Homebrew cask's `version` and `sha256` for a release. Stdlib only.

    python3 scripts/ci/fill_cask.py <cask.rb> <version> <sha256> <out.rb> [--notarized]

Fails when the cask does not have exactly one `version "..."` and one
`sha256 "..."` line, or the values do not look like a version and a SHA-256,
so a cask is never published half filled.

With --notarized the "not notarized" caveat block (between the
__UNNOTARIZED_CAVEAT_START__ and __UNNOTARIZED_CAVEAT_END__ marker comments) is
removed; without it, the caveat stays and only the marker comments are removed.
--notarized fails when the cask has no such block, so a template change cannot
silently keep a stale Gatekeeper caveat on a notarized release.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

CAVEAT_START = "# __UNNOTARIZED_CAVEAT_START__"
CAVEAT_END = "# __UNNOTARIZED_CAVEAT_END__"
CAVEAT_BLOCK = re.compile(
    r"^[ \t]*" + re.escape(CAVEAT_START) + r"[ \t]*\n(.*?)^[ \t]*" + re.escape(CAVEAT_END) + r"[ \t]*\n?",
    re.M | re.S,
)


def bundle_id() -> str:
    """The bundle identifier from the repo's single identity config."""
    return json.loads((ROOT / "identity.json").read_text(encoding="utf-8"))["bundle_id"]


def version_from_tag(tag: str) -> str:
    """The cask version for a release tag: v1.2.3 -> 1.2.3."""
    if not re.fullmatch(r"v\d+\.\d+\.\d+(?:[-.][0-9A-Za-z.]+)?", tag):
        raise SystemExit(f"not a release tag: {tag!r}")
    return tag[1:]


def fill(text: str, version: str, sha256: str, bundle: str | None = None, notarized: bool = False) -> str:
    bundle = bundle or bundle_id()
    if "__BUNDLE_ID__" in text:
        text = text.replace("__BUNDLE_ID__", bundle)
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:[-.][0-9A-Za-z.]+)?", version):
        raise SystemExit(f"not a release version: {version!r}")
    if not re.fullmatch(r"[0-9a-f]{64}", sha256):
        raise SystemExit(f"not a SHA-256: {sha256!r}")
    text, n = CAVEAT_BLOCK.subn(lambda m: "" if notarized else m.group(1), text)
    if notarized and n != 1:
        raise SystemExit(f"expected one unnotarized caveat block in the cask, found {n}")
    if n > 1:
        raise SystemExit(f"expected one unnotarized caveat block in the cask, found {n}")
    for key, value in (("version", version), ("sha256", sha256)):
        text, n = re.subn(rf'^(\s*){key} "[^"]*"', rf'\g<1>{key} "{value}"', text, flags=re.M)
        if n != 1:
            raise SystemExit(f"expected one {key} line in the cask, found {n}")
    if "__BUNDLE_ID__" in text:
        raise SystemExit("unfilled __BUNDLE_ID__ in the cask")
    if CAVEAT_START in text or CAVEAT_END in text:
        raise SystemExit("unmatched unnotarized caveat marker in the cask")
    return text


def main(argv: list[str]) -> int:
    notarized = "--notarized" in argv
    args = [a for a in argv if a != "--notarized"]
    if len(args) != 4:
        raise SystemExit(__doc__)
    src, version, sha256, out = args
    Path(out).write_text(fill(Path(src).read_text(), version, sha256, notarized=notarized))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
