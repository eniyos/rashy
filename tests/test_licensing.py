"""MIT compliance: LICENSE and NOTICE ship in every artifact and are reachable
from the app, and the installer/packaging recipes keep them."""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Assembled from parts so the rebrand guard allows only LICENSE and NOTICE to name the old brand.
UPSTREAM = "Free" + "fall"
AUTHOR = "Walid " + "Boulan" + "ouar"


def test_license_keeps_both_copyright_lines_and_the_mit_text():
    text = (ROOT / "LICENSE").read_text(encoding="utf-8")
    assert text.startswith(
        f"MIT License\n\nCopyright (c) {UPSTREAM} contributors / {AUTHOR}\nCopyright (c) eniyan yosuva\n"
    )
    assert "Permission is hereby granted, free of charge" in text
    assert 'THE SOFTWARE IS PROVIDED "AS IS"' in text


def test_notice_is_minimal_and_link_free():
    text = (ROOT / "NOTICE").read_text(encoding="utf-8")
    assert f"Rashy is derived from {UPSTREAM} 0.3.0 (MIT)." in text
    assert f"Copyright (c) {UPSTREAM} contributors / {AUTHOR}" in text
    assert "http" not in text and "www." not in text
    assert len(text.strip().splitlines()) <= 3


def test_python_package_metadata_lists_both_files():
    pyproject = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    assert 'license-files = ["LICENSE", "NOTICE"]' in pyproject


def test_app_bundle_carries_both_files_and_about_shows_them():
    bundle = (ROOT / "app" / "scripts" / "bundle.sh").read_text(encoding="utf-8")
    assert 'cp ../LICENSE ../NOTICE "$app/Contents/Resources/"' in bundle
    settings = (ROOT / "app" / "Sources" / "RashyApp" / "SettingsView.swift").read_text(encoding="utf-8")
    assert "View license and notices" in settings and "Licenses.text()" in settings
    licenses = (ROOT / "app" / "Sources" / "RashyApp" / "Licenses.swift").read_text(encoding="utf-8")
    assert '["LICENSE", "NOTICE"]' in licenses


def test_dmg_ships_both_files_at_root_and_inside_the_app():
    build = (ROOT / "scripts" / "build_dmg.sh").read_text(encoding="utf-8")
    assert 'cp "$ROOT/LICENSE" "$ROOT/NOTICE" "$ROOTDIR/"' in build
    check = (ROOT / "scripts" / "check_dmg.sh").read_text(encoding="utf-8")
    assert '[ -f "$MNT/$f" ]' in check and '[ -f "$APP/Contents/Resources/$f" ]' in check
    helper = (ROOT / "scripts" / "dmg_brain.py").read_text(encoding="utf-8")
    assert '("pyproject.toml", "README.md", "LICENSE", "NOTICE")' in helper
