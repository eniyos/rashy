"""Write the release's SBOM as SPDX 2.3 JSON. Stdlib only.

    python3 scripts/ci/sbom.py <out.json>

The release uploads `rashy-sbom.spdx.json` next to the installers. GitHub's
dependency-graph export (`repos/<owner>/<repo>/dependency-graph/sbom`) is not
available on this private repository (the API answers 404), so the document is
built from what the release actually ships:

- the brain, from the hashed lock the DMG and the AppImage install
  (`scripts/brain-lock.txt`, `scripts/brain-lock-windows.txt` for the MSI);
- the Rust client crates, from `clients/Cargo.lock`;
- the `rashy` product itself, with the version in pyproject.toml.

Licenses are not in either lock, so every package says NOASSERTION; the
license gate is `make ci-deps` (cargo-deny and pip-audit), not this file.
"""

from __future__ import annotations

import datetime as dt
import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PIN = re.compile(r"^([A-Za-z0-9][A-Za-z0-9._-]*)==([A-Za-z0-9][A-Za-z0-9.+!-]*)")
LOCKS = (ROOT / "scripts" / "brain-lock.txt", ROOT / "scripts" / "brain-lock-windows.txt")


def version() -> str:
    return tomllib.loads((ROOT / "pyproject.toml").read_text())["project"]["version"]


def id_for(name: str) -> str:
    """SPDX ids allow letters, digits, '.', '-' and '+'. One per package."""
    return "SPDXRef-Package-" + re.sub(r"[^A-Za-z0-9.+-]", "-", name)


def python_packages() -> list[dict]:
    seen: dict[tuple[str, str], dict] = {}
    for lock in LOCKS:
        if not lock.is_file():
            continue
        for line in lock.read_text().splitlines():
            m = PIN.match(line)
            if not m:
                continue
            name, ver = m.group(1), m.group(2)
            # Name and version normalise the same way pip normalises them.
            key = (name.lower().replace("_", "-"), ver)
            if key in seen:
                continue
            seen[key] = {
                "name": name,
                "versionInfo": ver,
                "downloadLocation": f"https://pypi.org/project/{name}/{ver}/",
                "supplier": "NOASSERTION",
            }
    return sorted(seen.values(), key=lambda p: (p["name"].lower(), p["versionInfo"]))


def rust_packages() -> list[dict]:
    lock = ROOT / "clients" / "Cargo.lock"
    data = tomllib.loads(lock.read_text())
    out = []
    for pkg in data.get("package", []):
        name, ver = pkg.get("name"), pkg.get("version")
        if not name or not ver:
            continue
        source = pkg.get("source") or ""
        if source.startswith("registry+https://github.com/rust-lang/crates.io-index"):
            where = f"https://crates.io/api/v1/crates/{name}/{ver}/download"
        elif source:
            where = source.split("+", 1)[1]
        else:
            where = "NOASSERTION"  # a workspace crate, built from this repository
        out.append({"name": name, "versionInfo": ver, "downloadLocation": where, "supplier": "NOASSERTION"})
    return sorted(out, key=lambda p: (p["name"].lower(), p["versionInfo"]))


def document() -> dict:
    ver = version()
    root = {
        "name": "rashy",
        "versionInfo": ver,
        "downloadLocation": "NOASSERTION",
        "supplier": "Organization: Rashy",
        "primaryPackagePurpose": "APPLICATION",
    }
    packages = [root, *python_packages(), *rust_packages()]
    seen: set[str] = set()
    listed = []
    for p in packages:
        sid = id_for(p["name"] + "-" + p["versionInfo"])
        if sid in seen:
            continue
        seen.add(sid)
        listed.append(
            {
                "SPDXID": sid,
                **p,
                "licenseConcluded": "NOASSERTION",
                "licenseDeclared": "NOASSERTION",
                "filesAnalyzed": False,
                "copyrightText": "NOASSERTION",
            }
        )
    return {
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": f"rashy-{ver}",
        # TODO(RASHY_DOMAIN): confirm the final SBOM namespace domain.
        "documentNamespace": f"https://github.com/eniyos/rashy/spdx/rashy-{ver}",
        "creationInfo": {
            "created": dt.datetime.now(dt.UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "creators": ["Tool: rashy-ci-sbom"],
            "comment": "Built from scripts/brain-lock*.txt and clients/Cargo.lock; licenses are gated by make ci-deps.",
        },
        "packages": listed,
        "relationships": [
            {
                "spdxElementId": "SPDXRef-DOCUMENT",
                "relationshipType": "DESCRIBES",
                "relatedSpdxElement": listed[0]["SPDXID"],
            }
        ],
    }


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("usage: sbom.py <out.json>", file=sys.stderr)
        return 2
    doc = document()
    Path(argv[1]).write_text(json.dumps(doc, indent=2, sort_keys=False) + "\n")
    print(f"{argv[1]}: SPDX 2.3, {len(doc['packages'])} packages")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
