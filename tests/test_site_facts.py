"""The website states the current release facts: Rashy runs on Mac, Windows and Linux.

AI answers quote these pages, so a page that still reads "macOS only" or names an old
release as the newest gets repeated as fact.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# The site source; the public repo has no scripts/, it serves the same pages from docs/
# with {{REPO_URL}} filled in.
SITE = ROOT / "scripts" / "public" / "site"
if not SITE.is_dir():
    SITE = ROOT / "docs"
REPO_URL = r"(?:\{\{REPO_URL\}\}|https://github\.com/[\w.-]+/[\w.-]+)"

# The vendor app's name in page paths, split so the public export's renames leave it as is.
VENDOR = "sky" + "dive"

# Comparison pages retired with the rename: the site no longer compares Rashy with
# other products, and a reintroduced copy would be stale by the same rules.
RETIRED = [
    f"best-openai-{VENDOR}-alternatives/index.html",
    "rashy-vs-opensky/index.html",
    f"rashy-vs-openai-{VENDOR}/index.html",
    f"openai-{VENDOR}-alternative-windows/index.html",
    f"openai-{VENDOR}-alternative-linux/index.html",
    f"openai-{VENDOR}-alternative-france-eu/index.html",
]

# Phrases from before v0.3.0 that would tell a reader Rashy is Mac-only or out of date.
STALE = [
    "Rashy runs on macOS today",
    "Rashy runs on macOS 14 or later, and Windows",
    "in preview from v0.2.0",
    "v0.2.0 adds",
    "1,200+",
    "190+ forks",
    "Rashy is built from source today",
]


def pages():
    return sorted(SITE.rglob("*.html")) + [SITE / "llms.txt"]


def test_no_page_repeats_pre_release_platform_facts():
    found = [
        f"{p.relative_to(SITE)}: {phrase}"
        for p in pages()
        for phrase in STALE
        if phrase in p.read_text(encoding="utf-8")
    ]
    assert found == []


def test_retired_comparison_pages_stay_retired():
    assert [rel for rel in RETIRED if (SITE / rel).exists()] == []


def test_home_page_has_a_dated_this_build_linking_the_release():
    text = (SITE / "index.html").read_text(encoding="utf-8")
    assert "<h2>In this build</h2>" in text
    section = text.split("<h2>In this build</h2>", 1)[1].split("<h2>", 1)[0]
    assert "0.3.0" in section
    assert "17 Dec 2026" in section
    assert re.search(REPO_URL + r"/releases/tag/v0\.3\.0", section)


def test_llms_txt_names_all_three_platforms():
    text = (SITE / "llms.txt").read_text(encoding="utf-8")
    facts = text.split("## Facts", 1)[1].split("## About", 1)[0]
    assert "macOS 14 or later" in facts
    assert "Windows x64" in facts
    assert "Linux x86_64" in facts
