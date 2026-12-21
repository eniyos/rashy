"""Link commands use the normal gate. No browser, mail app or provider is run."""

import asyncio

import pytest

from rashy import instant
from rashy.brain.prompt import system_prompt
from rashy.commands import Command, Rejected, parse_line, quote
from rashy.open_links import BROWSERS, BROWSER_OPEN_CAPABILITY, SITES, browser_link_error, instant_link
from rashy.safety.gate import SafetyGate
from test_brain import make
from test_instant import HEADER, NoNetwork, ack, client, send, until
from brain_host import as_brain_host


@pytest.fixture(autouse=True)
def _mac_brain(monkeypatch):
    # The gates in this file name macOS: the brain reads key names like a Mac
    # on every runner (tests/conftest.py).
    as_brain_host(monkeypatch, "macos")


@pytest.mark.parametrize(
    "request_text, address",
    [
        ("open example.com", "https://example.com"),
        ("Open Amazon.com.", "https://Amazon.com"),
        ("please open example.org:8443.", "https://example.org:8443"),
        ("Open github.com/trending", "https://github.com/trending"),
        ('please open "example.com/path?q=one&sort=two#top"', "https://example.com/path?q=one&sort=two#top"),
        ("open http://example.org:8080/a", "http://example.org:8080/a"),
        ("open https://example.org/a!", "https://example.org/a!"),
        ("open HTTPS://example.org", "HTTPS://example.org"),
        ("open example.org:8443/path", "https://example.org:8443/path"),
        (
            "open mailto:me@example.org?subject=Hi%20there&body=Hello",
            "mailto:me@example.org?subject=Hi%20there&body=Hello",
        ),
    ],
)
def test_instant_link_is_one_gated_command(request_text, address):
    lines = instant.plan(instant.match(request_text), 640, 400)
    assert lines == ["open " + quote(address)]
    command = parse_line(lines[0])
    assert isinstance(command, Command) and command.args["text"] == address
    assert SafetyGate(platform="macos").needs_risk_check(command)


@pytest.mark.parametrize("name, url", SITES.items())
def test_curated_site_opens_with_default_browser(name, url):
    assert instant_link(name.upper()) == url
    assert browser_link_error(url) is None
    assert instant.plan(instant.match(f"Open {name.upper()}."), 640, 400) == [f'open "{url}"']


@pytest.mark.parametrize(
    "request_text, url, browser",
    [
        ("open gmail in brave browser", "https://mail.google.com", "brave"),
        ("Can you open Gmail in my Brave browser, please?", "https://mail.google.com", "brave"),
        ('open "github.com/trending" with "Google Chrome".', "https://github.com/trending", "chrome"),
        ("open WhatsApp   Web using Chrome", "https://web.whatsapp.com", "chrome"),
        ("open https://example.com/a! in Safari", "https://example.com/a!", "safari"),
        ("open example.org:8443 with Mozilla Firefox", "https://example.org:8443", "firefox"),
        ("open reddit in the Microsoft Edge browser", "https://www.reddit.com", "edge"),
        *((f"open gmail in {browser}", "https://mail.google.com", browser) for browser in BROWSERS),
    ],
)
def test_browser_targeted_voice_request(request_text, url, browser):
    line = f'open "{url}" in {browser}'
    assert instant.plan(instant.match(request_text), 640, 400) == [line]
    cmd = parse_line(line)
    assert isinstance(cmd, Command)
    assert cmd.args == {"text": url, "browser": browser}
    assert SafetyGate(platform="macos").needs_risk_check(cmd)


def test_browser_targeted_command_validation_and_planner_prompt():
    cmd = parse_line("1. Open “Gmail” in BRAVE")
    assert isinstance(cmd, Command) and cmd.raw == 'open "https://mail.google.com" in brave'
    for line in [
        'open "gmail" in TextEdit',
        'open "gmail" in',
        'open "gmail" in brave then do something',
        'open "Notes" in chrome',
        'open "file:///tmp" in safari',
        'open "mailto:me@example.com" in edge',
        'open "https://user@example.com" in brave',
        'open "https://example.com/%00" in brave',
    ]:
        assert isinstance(parse_line(line), Rejected), line
    for request in [
        "open notes in brave",
        "open gmail in brave and check my inbox",
        "open gmail in brave using my work profile",
        'open "https://example.org" in "Unknown Browser"',
    ]:
        assert instant.match(request) is None, request
    for address, reason in [
        ("mailto:me@example.org", "open_browser_requires_web_link"),
        ("file:///tmp/test", "open_scheme_refused"),
        ("https:///missing", "open_invalid_url"),
    ]:
        with pytest.raises(instant.InstantError, match=reason):
            instant.plan(instant.match(f"open {address} in brave"), 640, 400)
    syntax = 'open "https://mail.google.com" in brave'
    assert syntax in system_prompt(platform="macos", app_client=True, open_browser=True)
    assert "google calendar = https://calendar.google.com" in system_prompt(platform="macos", app_client=True)
    assert "google maps = https://maps.google.com" in system_prompt(platform="macos", app_client=True)
    assert syntax not in system_prompt(platform="macos", app_client=True)
    assert syntax not in system_prompt(platform="macos", app_client=True, guide=True, open_browser=True)
    assert syntax not in system_prompt(platform="windows", app_client=True, open_browser=True)


@pytest.mark.parametrize("address", ["file:///tmp/test", "ftp://example.org", "custom:abc", "data:text/plain,hello"])
def test_unknown_scheme_never_falls_back_to_a_planner(address):
    cmd = parse_line("open " + quote(address))
    assert isinstance(cmd, Rejected) and "open_scheme_refused" in cmd.reason
    with pytest.raises(instant.InstantError, match="open_scheme_refused"):
        instant.plan(instant.match("open " + address), 640, 400)


@pytest.mark.parametrize(
    "address",
    [
        "https:///missing",
        "http://user@example.org",
        "https://example.org:99999",
        "https://example.org/%00",
        "https://example.org/%zz",
        "https://example.org/a b",
        "mailto://other@example.org",
        "mailto:a@example.org?attach=example",
        "mailto:a@example.org?subject=test%0D%0Aheader",
        "mailto:missing",
    ],
)
def test_malformed_link_is_rejected(address):
    assert isinstance(parse_line("open " + quote(address)), Rejected)


def test_app_folder_and_longer_tasks_keep_their_meaning():
    for name in ["Safari.app", "com.apple.Safari", "README.md", "Downloads", "~/example.com", "/tmp/example.org"]:
        assert instant.match("open " + name).text == name
    assert instant.match("open example.com and find the docs") is None


def test_sentence_punctuation_only_leaves_a_bare_domain():
    # Quoted addresses are exact, and a path may really end in punctuation.
    assert instant.match('open "example.com."') is None
    assert instant.match("open example.com/path.").text == "https://example.com/path."
    # Local names keep their meaning with a dictated full stop.
    assert instant.match("open Safari.app.").text == "Safari.app"
    assert instant.match("open Notes.").text == "Notes"


def test_open_with_a_full_stop_follows_the_lead_rule():
    # The release lead's rule for public #923: an app name always wins first;
    # the URL fallback needs a host with a real TLD after stripping one
    # trailing period, and opens https only.
    assert instant.match("Open Notes.").text == "Notes"
    assert instant.match("open Notes.app.").text == "Notes.app"
    assert instant.match("open com.apple.Notes.").text == "com.apple.Notes"
    assert instant.match("open Amazon.com.").text == "https://Amazon.com"
    assert instant.match("open news.bbc.co.uk.").text == "https://news.bbc.co.uk"
    # Only one period comes off, and only a period.
    assert not instant.match("open Amazon.com..").text.startswith("https://")
    assert not instant.match("open example.com!").text.startswith("https://")
    # A name without a real TLD stays a name for the client to resolve.
    for name in ["budget.csv", "notes.notatld", "photo.heic"]:
        assert instant.match(f"open {name}.").text == name
        assert instant.match(f"open {name}").text == name
    # An explicit http link is never upgraded or stripped.
    assert instant.match("open http://example.com.").text == "http://example.com."


def test_tld_list_is_the_iana_root_zone():
    from rashy.tlds import TLDS

    assert {"com", "org", "io", "uk", "de", "dev", "app"} <= TLDS
    assert not {"csv", "notatld", "heic", "local", "localhost"} & TLDS
    assert all(t.isascii() and t.isalpha() and t.islower() for t in TLDS)
    assert len(TLDS) > 1000


def test_url_is_not_compared_to_the_frontmost_app_name():
    brain, _, backend, _ = make('open "https://example.org"\ndone "opened"\n', dry_run=False, verify_done=False)
    brain.frontmost_app = lambda: "Safari"
    result = asyncio.run(brain.run("show the site"))
    assert result.timings[0].command == 'open "https://example.org"'
    assert result.timings[0].extra["verdict"] == "allow"
    assert brain._app_check() is None
    assert not backend.posted


def test_wire_opens_without_planner_and_refuses_unknown_scheme():
    async def run():
        async with client("dry-run", decider="local") as (ws, session):
            await send(ws, "input.text.append", text="open example.com")
            command = (await until(ws, "computer.commands"))["cmds"][0]
            assert command["line"] == 'open "https://example.com"' and command["mode"] == "dry-run"
            await ack(ws, command)
            await asyncio.wait_for(session.job, 2)
            await send(ws, "input.text.append", text="open custom:unknown")
            assert "open_scheme_refused" in (await until(ws, "error", code="instant"))["message"]
            await asyncio.wait_for(session.job, 2)

    asyncio.run(asyncio.wait_for(run(), 6))


def test_spoken_browser_open_never_builds_a_model(monkeypatch):
    network = NoNetwork(monkeypatch)

    async def run():
        text = "open gmail in brave browser"
        async with client("background", capabilities=[BROWSER_OPEN_CAPABILITY], stt=f"fake:{text}") as (ws, session):
            for seq in range(1, 21):
                await ws.send(HEADER.pack(2, 0, seq) + b"\x00\x10\x00\xf0" * 800)
            await send(ws, "input.audio.end")
            command = (await until(ws, "computer.commands"))["cmds"][0]
            assert command["line"] == 'open "https://mail.google.com" in brave'
            assert command["mode"] == "background"
            await ack(ws, command, ok=False, error="open_browser_not_found: Brave Browser isn't installed.")
            message = (await until(ws, "error", code="instant"))["message"]
            assert "Brave Browser isn't installed" in message
            await asyncio.wait_for(session.job, 2)

    asyncio.run(asyncio.wait_for(run(), 6))
    assert network.calls == []


def test_browser_open_is_not_sent_to_legacy_clients():
    async def run():
        async with client("dry-run") as (ws, session):
            await send(ws, "input.text.append", text="open gmail in brave browser")
            message = (await until(ws, "error", code="instant"))["message"]
            assert "requires an updated Rashy Mac app" in message
            await asyncio.wait_for(session.job, 2)
            assert session.sent_cmd_id is None

    asyncio.run(asyncio.wait_for(run(), 6))
