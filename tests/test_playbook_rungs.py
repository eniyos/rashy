"""Deterministic rungs 1-4 from the operating manual (Wave 12): site search
URLs, social/profile/timestamp URLs, messaging and email deep links, system
media keys and browser tab chords.

Every fast path is one ordinary command line that still goes through the
safety gate and the session's mode; nothing here sends a message or email.
Offline: no TCP, no model, no key, no real input.
"""

import asyncio

import pytest

from brain_host import as_brain_host
from rashy import instant
from rashy.commands import GUIDE_VERBS, MEDIA_ACTIONS, MUTATING, Command, Rejected, parse_line
from rashy.open_links import link_error
from rashy.safety.gate import SafetyGate
from test_instant import NoNetwork, ack, client, send, until


@pytest.fixture(autouse=True)
def _mac_brain(monkeypatch):
    as_brain_host(monkeypatch, "macos")


def mac(text, **kw):
    return instant.match(text, platform="macos", **kw)


def line(text, **kw):
    intent = instant.match(text, platform="macos", **kw)
    assert intent is not None, text
    lines = instant.plan(intent, 1280, 800)
    assert len(lines) == 1, (text, lines)
    return lines[0]


# ------------------------------------------------------------ site searches
@pytest.mark.parametrize(
    "text, expected",
    [
        ("search google for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("Search Google for best dosa recipe.", "https://www.google.com/search?q=best+dosa+recipe"),
        ("Hey Rashy, search google for best dosa recipe?", "https://www.google.com/search?q=best+dosa+recipe"),
        ("please google best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("google best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("google for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("google search for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("search the web for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("search on google for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe"),
        ("search for best dosa recipe on google", "https://www.google.com/search?q=best+dosa+recipe"),
        ("look up best dosa recipe on the web", "https://www.google.com/search?q=best+dosa+recipe"),
        # Conjunctions inside a query are content, not a second step.
        ("search google for mac and cheese", "https://www.google.com/search?q=mac+and+cheese"),
        (
            "search google for best dosa recipe in chennai",
            "https://www.google.com/search?q=best+dosa+recipe+in+chennai",
        ),
        # Encoding: punctuation, symbols, unicode (Tamil) are percent-encoded.
        ("search google for a&b=c+d?", "https://www.google.com/search?q=a%26b%3Dc%2Bd"),
        ("search google for நன்றி", "https://www.google.com/search?q=%E0%AE%A8%E0%AE%A9%E0%AF%8D%E0%AE%B1%E0%AE%BF"),
        ("search google for café", "https://www.google.com/search?q=caf%C3%A9"),
        # YouTube search URL and "play <query> on youtube" open the results page.
        ("search youtube for Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("search on youtube for Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("youtube search for Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("search for Tamil songs on youtube", "https://www.youtube.com/results?search_query=Tamil+songs"),
        # Small curated table of stable site search URLs.
        ("search amazon for kindle", "https://www.amazon.com/s?k=kindle"),
        ("search reddit for mechanical keyboards", "https://www.reddit.com/search/?q=mechanical+keyboards"),
        ("search github for rashy", "https://github.com/search?q=rashy"),
        ("search wikipedia for Chennai", "https://en.wikipedia.org/w/index.php?search=Chennai"),
    ],
)
def test_site_search_urls(text, expected):
    assert line(text) == f'open "{expected}"'


@pytest.mark.parametrize(
    "text, expected, browser",
    [
        ("search google for best dosa recipe in brave", "https://www.google.com/search?q=best+dosa+recipe", "brave"),
        ("search google for best dosa recipe in safari", "https://www.google.com/search?q=best+dosa+recipe", "safari"),
        (
            "search youtube for Tamil songs on chrome",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "chrome",
        ),
        (
            "play Tamil songs on YouTube in brave browser",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
        ),
        (
            "search for Tamil songs on youtube using Firefox",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "firefox",
        ),
    ],
)
def test_site_search_can_name_a_browser(text, expected, browser):
    intent = mac(text)
    assert intent is not None
    assert (intent.kind, intent.text, intent.browser) == ("open", expected, browser)
    lines = instant.plan(intent, 1280, 800)
    assert lines[0] == f'open "{expected}" in {browser}'
    # "play <query> on YouTube" keeps RASH-50's honest "pick one to play" say line.
    if intent.say:
        assert lines == [f'open "{expected}" in {browser}', f'say "{intent.say}"']
    else:
        assert len(lines) == 1


@pytest.mark.parametrize(
    "text, expected",
    [
        ("play Tamil songs on YouTube", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("Play Tamil songs on YouTube.", "https://www.youtube.com/results?search_query=Tamil+songs"),
        (
            "play நன்றி on youtube",
            "https://www.youtube.com/results?search_query=%E0%AE%A8%E0%AE%A9%E0%AF%8D%E0%AE%B1%E0%AE%BF",
        ),
    ],
)
def test_play_on_youtube_urls_and_their_honest_say(text, expected):
    # Merged RASH-50 + RASH-56: "play <query> on YouTube" opens the results page
    # and says to pick one (it never claims playback).
    intent = mac(text)
    assert intent is not None and intent.kind == "open" and intent.text == expected
    assert intent.say.startswith("Opened YouTube search results for ")
    assert instant.plan(intent, 1280, 800) == [f'open "{expected}"', f'say "{intent.say}"']


@pytest.mark.parametrize(
    "text",
    [
        "search google for best dosa recipe and open the first result",
        "search google for best dosa recipe then click the first link",
        "search youtube for Tamil songs and play the first one",
        "search google for Tamil songs and play it",
        # RASH-50 makes single-site "open YouTube and search/play X" instant
        # and opens curated Google services ("google maps/drive/docs") directly;
        # the remaining multi-step and ambiguous forms stay with the planner.
        "google it",
        "search google for",
        "search google for ?",
        "search 'undo'",
        "play Tamil music",
        "play some Tamil songs",
        "play on YouTube",
        "play videos on youtube in tamil",
    ],
)
def test_search_stays_with_the_planner_when_multi_step_or_ambiguous(text):
    assert mac(text) is None, text


def test_search_query_is_url_encoded_and_fits_the_open_line_cap():
    # quote_plus encodes spaces as '+', keeps plain words, encodes '&', '=', '+'.
    assert "a%26b%3Dc%2Bd" in line("search google for a&b=c+d")
    # A query whose encoded URL would exceed the 200-char open cap is handed
    # to the planner instead of failing the wire check.
    long_query = "word " * 40
    assert mac(f"search google for {long_query}") is None


# ------------------------------------------- social, profile, video URLs
@pytest.mark.parametrize(
    "text, expected",
    [
        ("open eniyos's tweet 1234567890123456789", "https://x.com/eniyos/status/1234567890123456789"),
        ("Open @eniyos’s tweet 1234567890123456789.", "https://x.com/eniyos/status/1234567890123456789"),
        ("open eniyos's x post 189998887777", "https://x.com/eniyos/status/189998887777"),
        ("open eniyos's twitter post on x 42", "https://x.com/eniyos/status/42"),
        ("open eniyos's github profile", "https://github.com/eniyos"),
        ("open github profile eniyos", "https://github.com/eniyos"),
        ("open eniyos's instagram profile", "https://www.instagram.com/eniyos"),
        ("open eniyos's reddit profile", "https://www.reddit.com/user/eniyos"),
        ("open eniyos's linkedin profile", "https://www.linkedin.com/in/eniyos"),
        ("open rashy's youtube channel", "https://www.youtube.com/@rashy"),
        ("open youtube profile @rashy", "https://www.youtube.com/@rashy"),
        ("open youtube video dQw4w9WgXcQ", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
        ("open youtube video dQw4w9WgXcQ at 90 seconds", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        ("open youtube video dQw4w9WgXcQ at 90s", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        (
            "open youtube video dQw4w9WgXcQ at 1 minute 30 seconds",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s",
        ),
        ("open youtube video dQw4w9WgXcQ at 1:30", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        ("open youtube video dQw4w9WgXcQ at 1:02:03", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=3723s"),
        ("open youtu.be/dQw4w9WgXcQ at 1 min 30 sec", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        (
            "open youtube.com/watch?v=dQw4w9WgXcQ at 45 seconds",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=45s",
        ),
        # Full URLs spoken verbatim keep their canonical form when no time is given.
        ("open x.com/eniyos/status/1234567890123456789", "https://x.com/eniyos/status/1234567890123456789"),
        ("open youtube.com/watch?v=dQw4w9WgXcQ&t=90s", "https://youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        ("open https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s"),
        ("open instagram.com/p/AbC123/", "https://instagram.com/p/AbC123/"),
        ("open reddit.com/r/macapps/comments/abc123/", "https://reddit.com/r/macapps/comments/abc123/"),
        ("open linkedin.com/posts/eniyos_activity-123", "https://linkedin.com/posts/eniyos_activity-123"),
        ("open example.com/post/123", "https://example.com/post/123"),
    ],
)
def test_social_profile_and_video_urls(text, expected):
    assert line(text) == f'open "{expected}"'


@pytest.mark.parametrize(
    "text",
    [
        "open eniyos's tweet 0",
        "open eniyos's tweet abc",
        "open bad-handle! 's github profile",
        "open github profile this-is-not-a-valid-github-user-name-because-it-is-far-too-long-000000000",
        "open eniyos's tweet 123 and then open mail",
        "open youtube video short at 1:30",
        "open youtube video dQw4w9WgXcQ at some time",
    ],
)
def test_bad_social_links_go_to_the_planner(text):
    assert mac(text) is None, text


# ----------------------------------------- messaging and email deep links
@pytest.mark.parametrize(
    "text, expected",
    [
        (
            "message 919876543210 on whatsapp saying hello there",
            "https://wa.me/919876543210?text=hello+there",
        ),
        (
            "Hey Rashy, message +91 98765 43210 on whatsapp saying running late!",
            "https://wa.me/919876543210?text=running+late%21",
        ),
        (
            "send a message to 919876543210 on whatsapp saying see you at 5",
            "https://wa.me/919876543210?text=see+you+at+5",
        ),
        ("whatsapp 919876543210: running late", "https://wa.me/919876543210?text=running+late"),
        ("whatsapp +91 98765-43210 saying hello", "https://wa.me/919876543210?text=hello"),
        ("whatsapp 919876543210", "https://wa.me/919876543210"),
        ("whatsapp 919876543210.", "https://wa.me/919876543210"),
        ("message 919876543210 on whatsapp", "https://wa.me/919876543210"),
        (
            "message 919876543210 on whatsapp saying நன்றி",
            "https://wa.me/919876543210?text=%E0%AE%A8%E0%AE%A9%E0%AF%8D%E0%AE%B1%E0%AE%BF",
        ),
        ("telegram durov", "tg://resolve?domain=durov"),
        ("Telegram @durov.", "tg://resolve?domain=durov"),
        ("open telegram durov", "tg://resolve?domain=durov"),
        ("imessage +15551234567", "imessage://+15551234567"),
        ("imessage (555) 123-4567", "imessage://+5551234567"),
        ("imessage alice@example.com", "imessage://alice@example.com"),
        ("open imessage +15551234567", "imessage://+15551234567"),
        ("sms +15551234567", "sms:+15551234567"),
        ("sms 919876543210", "sms:+919876543210"),
        ("text message 919876543210", "sms:+919876543210"),
        ("email alice@example.com", "mailto:alice@example.com"),
        ("email alice@example.com" + ".", "mailto:alice@example.com"),
        ("email alice@example.com subject Lunch", "mailto:alice@example.com?subject=Lunch"),
        (
            "email alice@example.com subject Lunch body See you at noon",
            "mailto:alice@example.com?subject=Lunch&body=See%20you%20at%20noon",
        ),
        (
            "email alice@example.com subject Lunch menu body நன்றி",
            "mailto:alice@example.com?subject=Lunch%20menu&body=%E0%AE%A8%E0%AE%A9%E0%AF%8D%E0%AE%B1%E0%AE%BF",
        ),
        ("email alice@example.com saying I will be late", "mailto:alice@example.com?body=I%20will%20be%20late"),
        ("mail bob@example.org body hello", "mailto:bob@example.org?body=hello"),
        ("compose an email to bob@example.com", "mailto:bob@example.com"),
        (
            "compose an email to bob@example.com subject Hi there body How are you?",
            "mailto:bob@example.com?subject=Hi%20there&body=How%20are%20you%3F",
        ),
        ("write an email to bob@example.com subject Hello", "mailto:bob@example.com?subject=Hello"),
    ],
)
def test_messaging_and_email_drafts(text, expected):
    assert line(text) == f'open "{expected}"'
    # Drafts never send: the command is a plain open, and no send verb exists.
    cmd = parse_line(line(text))
    assert isinstance(cmd, Command) and cmd.verb == "open"
    assert link_error(expected) is None


def test_messaging_links_with_encoded_text_pass_validation():
    url = "https://wa.me/919876543210?text=hello+there"
    assert link_error(url) is None
    assert mac("whatsapp 919876543210: don't forget — «நன்றி» & 5=5") == instant.Intent(
        "open",
        text="https://wa.me/919876543210?text=don%27t+forget+%E2%80%94+%C2%AB%E0%AE%A8%E0%AE%A9%E0%AF%8D%E0%AE%B1%E0%AE%BF%C2%BB+%26+5%3D5",
    )


@pytest.mark.parametrize(
    "text",
    [
        "message mom on whatsapp saying hi",  # a name is ambiguous: planner resolves the contact
        "message 12345 on whatsapp saying hi",  # too few digits
        "message 1234567890123456 on whatsapp saying hi",  # over E.164
        "whatsapp 12345",
        "whatsapp 919876543210:",  # empty text
        "whatsapp 919876543210: " + "a " * 120,  # over the one-line open cap
        "telegram hi",  # usernames are 5-32 characters
        "open telegram bob",
        "imessage bob",
        "imessage 12345",
        "sms 12345",
        "email bob subject hi",  # no address: planner finds the contact
        "send an email to alice@example.com subject Hi",  # sending is planner + confirmation
        "email alice@example.com attach report.pdf",
        "email alice@example.com subject " + "a" * 180,  # over the open cap
        "compose an email to alice",
        "open email bob",
        "open mail drafts",
    ],
)
def test_ambiguous_or_over_cap_compose_requests_go_to_the_planner(text):
    assert mac(text) is None, text


@pytest.mark.parametrize(
    "text",
    ["telegram durov", "imessage +15551234567", "imessage alice@example.com", "sms +15551234567"],
)
def test_messaging_schemes_are_macos_only(text):
    assert instant.match(text, platform="windows", app="chrome.exe") is None
    assert instant.match(text, platform="linux", app="Firefox") is None


@pytest.mark.parametrize(
    "text, expected",
    [
        ("email alice@example.com subject Hi", "mailto:alice@example.com?subject=Hi"),
        ("whatsapp 919876543210: hello", "https://wa.me/919876543210?text=hello"),
        ("search google for dosa", "https://www.google.com/search?q=dosa"),
    ],
)
def test_https_and_mailto_drafts_work_on_every_platform(text, expected):
    for platform, app in (("windows", "chrome.exe"), ("linux", "Firefox")):
        got = instant.match(text, platform=platform, app=app)
        assert got is not None and got.text == expected


# --------------------------------------------------- scheme allow-list
@pytest.mark.parametrize(
    "url",
    [
        "tg://resolve?domain=durov",
        "tg://resolve?domain=RashyApp",
        "sms:+15551234567",
        "sms:15551234567",
        "imessage://+15551234567",
        "imessage://alice@example.com",
    ],
)
def test_new_deep_link_schemes_are_allowed(url):
    assert link_error(url) is None
    cmd = parse_line("open " + instant.quote(url))
    assert isinstance(cmd, Command) and cmd.args["text"] == url


@pytest.mark.parametrize(
    "url",
    [
        "tg://resolve?domain=abc",  # too short
        "tg://resolve?domain=bad-name",
        "tg://resolve?domain=durov&start=1",
        "tg://join?invite=abc",
        "TG://resolve?domain=durov",
        "sms:12345",
        "sms:+1234567890123456",
        "sms:+1 555 123 4567",
        "sms:+15551234567?body=hi",
        "imessage://",
        "imessage://12345",
        "imessage://+15551234567?body=hi",
        "imessage://bad address@example.com",
        "imessage://user@",
        "tel:+15555550100",
        "facetime:someone@example.org",
        "file:///tmp/x",
        "javascript:alert(1)",
        "data:text/plain,hi",
        "shortcuts://run-shortcut?name=x",
    ],
)
def test_malformed_or_other_schemes_are_refused(url):
    assert link_error(url) is not None, url
    assert isinstance(parse_line("open " + instant.quote(url)), Rejected)


def test_open_in_named_browser_still_requires_http_or_https():
    for url in ("tg://resolve?domain=durov", "sms:+15551234567", "imessage://+15551234567"):
        intent = instant.Intent("open", text=url, browser="brave")
        with pytest.raises(instant.InstantError, match="open_browser_requires_web_link"):
            instant.plan(intent, 640, 400)


# ------------------------------------------------------------ media keys
@pytest.mark.parametrize(
    "text, expected",
    [
        ("pause music", "media pause"),
        ("Pause the music.", "media pause"),
        ("pause the song", "media pause"),
        ("pause my music", "media pause"),
        ("play the music", "media play"),
        ("play the song", "media play"),
        ("resume playback", "media play"),
        ("resume music", "media play"),
        ("play/pause", "media playpause"),
        ("play pause music", "media playpause"),
        ("play or pause", "media playpause"),
        ("toggle play/pause", "media playpause"),
        ("next song", "media next"),
        ("next track", "media next"),
        ("skip this track", "media next"),
        ("skip song", "media next"),
        ("previous song", "media previous"),
        ("previous track", "media previous"),
        ("prev track", "media previous"),
        ("go back a song", "media previous"),
        ("Hey Rashy, next song please", "media next"),
    ],
)
def test_media_key_phrases(text, expected):
    intent = mac(text)
    assert intent is not None and intent.kind == "media", text
    assert instant.plan(intent, 1280, 800) == [expected]


@pytest.mark.parametrize(
    "text",
    [
        "pause",
        "pause the video",
        "play the video",
        "play music",
        "play Tamil music",
        "next",
        "skip",
        "previous",
        "skip ad",
        # RASH-50's shortcut grammar treats "mute music" as the mute key.
        "turn up the music",
    ],
)
def test_media_phrases_that_need_the_planner(text):
    assert mac(text) is None, text


def test_media_phrases_are_macos_only():
    for text in ("pause the music", "next song", "play/pause"):
        assert instant.match(text, platform="windows", app="chrome.exe") is None
        assert instant.match(text, platform="linux", app="Firefox") is None


def test_media_verb_grammar_and_gate():
    for action in MEDIA_ACTIONS:
        cmd = parse_line(f"media {action}")
        assert isinstance(cmd, Command) and cmd.verb == "media" and cmd.args == {"action": action}
        assert cmd.verb in MUTATING and cmd.verb not in GUIDE_VERBS
        assert cmd.raw == f"media {action}"
    assert Command("media", {"action": "next"}, "media next").as_written == "media next"
    for bad in ("media", "media jump", "media next song", "media play pause"):
        assert isinstance(parse_line(bad), Rejected), bad
    assert parse_line("Media controls are on the keyboard") is None  # prose
    gate = SafetyGate(platform="macos")
    cmd = parse_line("media next")
    assert not gate.needs_risk_check(cmd)  # system transport key: no decider call
    assert gate.rule_check(cmd) is None
    assert asyncio.run(gate.check(cmd)).action == "allow"


# -------------------------------------------------------- tab shortcuts
MAC_KEYS = {
    "close_tab": ("cmd", "w"),
    "reopen_tab": ("cmd", "shift", "t"),
    "reload": ("cmd", "r"),
    "back": ("cmd", "["),
    "forward": ("cmd", "]"),
    "new_tab": ("cmd", "t"),
}
OTHER_KEYS = {
    "close_tab": ("control", "w"),
    "reopen_tab": ("control", "shift", "t"),
    "reload": ("control", "r"),
    "back": ("alt", "left"),
    "forward": ("alt", "right"),
    "new_tab": ("control", "t"),
}


@pytest.mark.parametrize(
    "text, name",
    [
        ("close tab", "close_tab"),
        ("Close this tab.", "close_tab"),
        ("close the tab", "close_tab"),
        ("close current tab", "close_tab"),
        ("cerrar pestaña", "close_tab"),
        ("reopen closed tab", "reopen_tab"),
        ("reopen the closed tab", "reopen_tab"),
        ("reopen last closed tab", "reopen_tab"),
        ("reopen the tab", "reopen_tab"),
        ("restore closed tab", "reopen_tab"),
        ("reabrir pestaña", "reopen_tab"),
        ("reload page", "reload"),
        ("reload this page", "reload"),
        ("reload the page", "reload"),
        ("go back", "back"),
        ("go forward", "forward"),
        ("new tab", "new_tab"),
        ("open a new tab", "new_tab"),
    ],
)
def test_browser_tab_chords(text, name):
    m = instant.match(text, platform="macos", app="Safari")
    w = instant.match(text, platform="windows", app="chrome.exe")
    lx = instant.match(text, platform="linux", app="Firefox")
    assert m is not None and m.kind == "press" and m.keys == MAC_KEYS[name], text
    assert w is not None and w.kind == "press" and w.keys == OTHER_KEYS[name], text
    assert lx is not None and lx.kind == "press" and lx.keys == OTHER_KEYS[name], text


@pytest.mark.parametrize("app", ["Mail", "Xcode", "Finder", None])
def test_tab_chords_only_in_a_browser(app):
    for text in ("close tab", "close this tab", "reopen closed tab", "reload page"):
        assert instant.match(text, platform="macos", app=app) is None, (app, text)


def test_gate_decides_tab_chords_like_a_model_line(monkeypatch):
    calls = []

    class Decider:
        name = "test-decider"

        async def decide(self, questions, *, text="", images=()):
            calls.append(text)
            raise AssertionError("no decider call for a safe/rule-decided chord")

    gate = SafetyGate(platform="macos", decider=Decider())
    # cmd+w closes: the gate asks for confirmation before it can run.
    close = asyncio.run(gate.check(parse_line("press cmd+w")))
    assert close.action == "confirm" and "closes" in close.reason
    # Reopen, reload, back and forward are navigation: allowed, no decider call.
    for chord in ("press cmd+shift+t", "press cmd+r", "press cmd+[", "press cmd+]", "press cmd+t"):
        verdict = asyncio.run(gate.check(parse_line(chord)))
        assert verdict.action == "allow", chord
    assert calls == []


# ----------------------------------------------------------- wire proofs
def test_wire_instant_search_and_media_run_with_no_model(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("background", decider="local") as (ws, s):
            await send(ws, "input.text.append", text="search google for best dosa recipe")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "https://www.google.com/search?q=best+dosa+recipe"'
            await ack(ws, c)
            assert (await until(ws, "task.updated", state="done"))["title"] == "search google for best dosa recipe"
            await asyncio.wait_for(s.job, 2)

            await send(ws, "input.text.append", text="next song")
            safety = await until(ws, "computer.safety.finished")
            assert safety["outcome"] == "allow"
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "media next" and c["mode"] == "background"
            await ack(ws, c)
            assert (await until(ws, "task.updated", state="done"))["title"] == "next song"
            await asyncio.wait_for(s.job, 2)

            await send(ws, "input.text.append", text="whatsapp 919876543210: running late")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "https://wa.me/919876543210?text=running+late"'
            await ack(ws, c)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 2)

    asyncio.run(run())


def test_instant_close_tab_asks_for_confirmation_and_never_presses_on_deny(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("background", decider="local") as (ws, s):
            await send(ws, "client.state", held=[], frontmost_app="Safari")
            await send(ws, "input.text.append", text="close this tab")
            # The line is instant, but cmd+w is gated: the session asks first.
            request = await until(ws, "confirm.request")
            await send(ws, "confirm.reply", confirm_id=request["confirm_id"], approved=False)
            err = await until(ws, "error", code="instant")
            assert "did not run" in err["message"]
            await asyncio.wait_for(s.job, 2)
            assert s.stopped
            assert not any(verb == "press" for _, verb, _ in s.acted)

    asyncio.run(run())


def test_instant_close_tab_runs_only_after_approval(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client("background", decider="local") as (ws, s):
            await send(ws, "client.state", held=[], frontmost_app="Safari")
            await send(ws, "input.text.append", text="close this tab")
            request = await until(ws, "confirm.request")
            await send(ws, "confirm.reply", confirm_id=request["confirm_id"], approved=True)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "press cmd+w" and c["mode"] == "background"
            await ack(ws, c)
            assert (await until(ws, "task.updated", state="done"))["title"] == "close this tab"
            await asyncio.wait_for(s.job, 2)

    asyncio.run(run())
