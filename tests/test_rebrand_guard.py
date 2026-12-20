"""CI guard: the old product brand may appear only in LICENSE and NOTICE."""

from __future__ import annotations

import importlib.util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_rebrand", ROOT / "scripts" / "ci" / "check_rebrand.py")
check_rebrand = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_rebrand)

OLD = "Free" + "fall"
AUTHOR = "Boulan" + "ouar"


def test_only_license_and_notice_are_allowlisted():
    assert check_rebrand.ALLOWED == {"LICENSE", "NOTICE"}


def test_the_tree_has_no_old_brand_outside_license_and_notice():
    assert check_rebrand.problems() == []


def test_the_pattern_catches_old_brand_variants():
    variants = [
        OLD,
        OLD.lower(),
        OLD.upper(),
        "free" + " " + "fall",
        "free" + "-" + "fall",
        "free" + "_" + "fall",
        AUTHOR,
        AUTHOR.lower(),
    ]
    for text in variants:
        assert check_rebrand.PATTERN.search(text.encode()) is not None, text
    assert check_rebrand.PATTERN.search(b"Rashy is a voice and screen agent") is None


def test_the_guard_catches_files_in_a_git_tree(tmp_path):
    import subprocess

    subprocess.run(["git", "init", "-q", str(tmp_path)], check=True)
    (tmp_path / "chat.txt").write_text("built from " + OLD + "\n", encoding="utf-8")
    subprocess.run(["git", "-C", str(tmp_path), "add", "-A"], check=True)
    found = check_rebrand.problems(tmp_path)
    assert len(found) == 1 and found[0].startswith("chat.txt:1:")
