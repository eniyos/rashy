"""scripts/ci/sbom.py: the release's SBOM is SPDX 2.3 JSON built from the
locks the installers carry, and release.yml attaches it as
`rashy-sbom.spdx.json` (release_files.py allows that exact name)."""

from __future__ import annotations

import importlib.util
import json
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("sbom", ROOT / "scripts" / "ci" / "sbom.py")
sbom = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sbom)


def test_the_document_is_spdx_23_with_the_product_and_its_dependencies():
    doc = sbom.document()
    assert doc["spdxVersion"] == "SPDX-2.3"
    assert doc["dataLicense"] == "CC0-1.0"
    assert doc["SPDXID"] == "SPDXRef-DOCUMENT"
    assert doc["documentNamespace"].startswith("https://github.com/eniyos/rashy/spdx/")
    assert doc["creationInfo"]["creators"] == ["Tool: rashy-ci-sbom"]
    version = tomllib.loads((ROOT / "pyproject.toml").read_text())["project"]["version"]
    root = doc["packages"][0]
    assert (root["name"], root["versionInfo"], root["primaryPackagePurpose"]) == ("rashy", version, "APPLICATION")
    assert doc["relationships"] == [
        {
            "spdxElementId": "SPDXRef-DOCUMENT",
            "relationshipType": "DESCRIBES",
            "relatedSpdxElement": root["SPDXID"],
        }
    ]


def test_every_package_is_identified_and_the_locks_are_in_it():
    doc = sbom.document()
    ids = [p["SPDXID"] for p in doc["packages"]]
    assert len(ids) == len(set(ids)), "SPDXID must be unique"
    for p in doc["packages"]:
        assert p["SPDXID"].startswith("SPDXRef-Package-")
        assert set(p) >= {"name", "versionInfo", "downloadLocation", "licenseConcluded", "licenseDeclared"}
        assert p["filesAnalyzed"] is False
        assert p["downloadLocation"]
    names = {p["name"] for p in doc["packages"]}
    # One Python pin from the brain lock the DMG installs, one Rust crate from
    # clients/Cargo.lock, and one workspace crate built from this repository.
    assert "cryptography" in names
    assert "serde" in names
    assert "rashy-lines" in names


def test_the_written_file_is_json_and_main_returns_zero(tmp_path, capsys):
    out = tmp_path / "rashy-sbom.spdx.json"
    assert sbom.main(["sbom.py", str(out)]) == 0
    assert json.loads(out.read_text())["spdxVersion"] == "SPDX-2.3"
    assert out.name in capsys.readouterr().out
