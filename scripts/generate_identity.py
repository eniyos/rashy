#!/usr/bin/env python3
"""Generate the language bindings for the bundle identifiers from identity.json.

    python3 scripts/generate_identity.py          write the generated files
    python3 scripts/generate_identity.py --check  fail when they are stale

identity.json is the only place the bundle identifier is written down.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / "identity.json"
TODO = "TODO(RASHY_DOMAIN): final bundle identifier; edit identity.json and regenerate."


def bindings(identity: dict[str, str]) -> dict[Path, str]:
    bundle = identity["bundle_id"]
    fixture = identity["fixture_bundle_id"]
    return {
        ROOT / "src" / "rashy" / "identity.py": (
            '"""Generated from identity.json by scripts/generate_identity.py; do not edit."""\n\n'
            f"# {TODO}\n"
            f'BUNDLE_ID = "{bundle}"\n'
            f'FIXTURE_BUNDLE_ID = "{fixture}"\n'
        ),
        ROOT / "app" / "Sources" / "RashyCore" / "Identity.swift": (
            "// Generated from identity.json by scripts/generate_identity.py; do not edit.\n\n"
            "/// Bundle identifiers, from identity.json.\n"
            "public enum Identity {\n"
            f"    // {TODO}\n"
            f'    public static let bundleID = "{bundle}"\n'
            f'    public static let fixtureBundleID = "{fixture}"\n'
            "}\n"
        ),
        ROOT / "clients" / "linux" / "src" / "identity.rs": (
            "// Generated from identity.json by scripts/generate_identity.py; do not edit.\n\n"
            f"// {TODO}\n"
            f'pub const DEFAULT_APP_ID: &str = "{bundle}";\n'
            f'pub const FIXTURE_BUNDLE_ID: &str = "{fixture}";\n'
        ),
    }


def expected() -> dict[Path, str]:
    identity = json.loads(CONFIG.read_text(encoding="utf-8"))
    return bindings(identity)


def main(argv: list[str]) -> int:
    check = "--check" in argv[1:]
    stale = []
    for path, text in expected().items():
        if check:
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                stale.append(str(path.relative_to(ROOT)))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
    if stale:
        print("identity bindings are stale: run python3 scripts/generate_identity.py", file=sys.stderr)
        for name in stale:
            print(f"  {name}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
