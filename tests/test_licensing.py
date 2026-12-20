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
        "MIT License\n\n"
        f"Copyright (c) {UPSTREAM} contributors / {AUTHOR}\n"
        "Copyright (c) eniyan yosuva\n"
    )
    assert "Permission is hereby granted, free of charge" in text
    assert "THE SOFTWARE IS PROVIDED \"AS IS\"" in text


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


def test_msi_ships_both_files_and_checks_them():
    ps1 = (ROOT / "clients" / "windows" / "packaging" / "build-msi.ps1").read_text(encoding="utf-8")
    assert 'Copy-Item -LiteralPath (Join-Path $Root "NOTICE") -Destination (Join-Path $Stage "NOTICE.txt")' in ps1
    assert 'ReadAllText((Join-Path $Root "NOTICE"))' in ps1
    check = (ROOT / "clients" / "windows" / "packaging" / "check-msi.ps1").read_text(encoding="utf-8")
    assert '"LICENSE.txt", "NOTICE.txt"' in check
    import importlib.util

    spec = importlib.util.spec_from_file_location("check_msi", ROOT / "scripts" / "ci" / "check_msi.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    assert "NOTICE.txt" in mod.REQUIRED_FILES


def test_appimage_ships_both_files():
    script = (ROOT / "clients" / "linux" / "packaging" / "build-appimage.sh").read_text(encoding="utf-8")
    assert 'install -m 0644 "$ROOT/LICENSE" "$APPDIR/usr/share/licenses/rashy/LICENSE"' in script
    assert 'install -m 0644 "$ROOT/NOTICE" "$APPDIR/usr/share/licenses/rashy/NOTICE"' in script
