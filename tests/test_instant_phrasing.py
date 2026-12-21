"""Everyday spoken phrasing, wake words, app/site targeting and routing
decisions for the instant fast paths. Table-driven and offline: nothing here
touches the network, a model or the real desktop."""

import asyncio

import pytest

from brain_host import as_brain_host
from rashy import instant
from rashy.commands import Command, parse_line
from rashy.open_links import SITES, browser_name, instant_link, site_url
from rashy.safety.gate import SafetyGate


def mac(text, **kw):
    return instant.match(text, platform="macos", **kw)


def intent(text, **kw):
    got = mac(text, **kw)
    assert got is not None, text
    return got


# ------------------------------------------------- wake words and politeness
@pytest.mark.parametrize(
    "text",
    [
        "Hey Rashy, open YouTube",
        "hey rashy open youtube",
        "Hey, Rashy, open YouTube!",
        "Hey Rashi open YouTube",
        "He Rashi open YouTube",
        "Hey Rushy open YouTube.",
        "Hey Siri, open YouTube",
        "Hey Siri open YouTube",
        "Rashy, open YouTube",
        "rashy open youtube please",
        "Okay Rashy, open YouTube",
        "Please open YouTube",
        "Please, open YouTube",
        "pls open youtube",
        "Can you open YouTube?",
        "Could you open YouTube?",
        "Would you open YouTube please?",
        "Could you please, open YouTube",
        "Can u open YouTube",
        "Kindly open YouTube",
        "Just open YouTube",
        "Um, open YouTube",
        "So, can you open YouTube please?",
    ],
)
def test_wake_words_and_politeness_are_stripped(text):
    assert mac(text) == instant.Intent("open", text="https://www.youtube.com")


@pytest.mark.parametrize(
    "text, expected",
    [
        ("Hey Rashy, scroll down", instant.Intent("scroll", dy=360)),
        ("Can you scroll down?", instant.Intent("scroll", dy=360)),
        ("please, scroll up 2", instant.Intent("scroll", dy=-240)),
        ("Rashi, next tab please", instant.Intent("press", keys=("control", "tab"))),
        ("Hey Siri, reload", instant.Intent("press", keys=("cmd", "r"))),
        ("Please, zoom in?", instant.Intent("press", keys=("cmd", "="))),
        ("Hey Rashy, type hello world", instant.Intent("type", text="hello world")),
        ("Hey Rashy, click here", instant.Intent("click")),
        ("Hey Rashy, open the find bar", instant.Intent("press", keys=("cmd", "f"))),
    ],
)
def test_politeness_before_other_commands(text, expected):
    assert mac(text, app="Safari") == expected


@pytest.mark.parametrize(
    "text",
    [
        "Hey Siri open Gmail and brave browser",
        "Hey Siri open brave browser and open Mail in that",
        "Hey Rashy, open YouTube, search for Tamil songs and play the first result",
    ],
)
def test_wake_words_do_not_swallow_multi_step_requests(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text",
    [
        "Hey Rashy, open YouTube and play some Tamil songs",
        "Could you open YouTube and play Tamil songs?",
        "please open YouTube and play Tamil songs",
        "Rashi open YouTube and play Tamil songs",
    ],
)
def test_wake_words_strip_before_the_youtube_search_recipe(text):
    got = mac(text)
    assert got is not None
    assert got.kind == "open"
    assert got.text.startswith("https://www.youtube.com/results?search_query=")
    assert "tamil" in got.text.lower()


@pytest.mark.parametrize("text", ["", "   ", "please", "please please", "Hey Rashy", "Hey Rashy, please", "rashy"])
def test_empty_after_wake_or_politeness_is_not_a_command(text):
    assert mac(text) is None


# ----------------------------------------------- trailing punctuation / STT
@pytest.mark.parametrize(
    "text, expected",
    [
        ("Open YouTube.", "https://www.youtube.com"),
        ("Open YouTube!", "https://www.youtube.com"),
        ("Open YouTube...", "https://www.youtube.com"),
        ("Open YouTube?", "https://www.youtube.com"),
        ("Open YouTube,", "https://www.youtube.com"),
        ("Open YouTube…", "https://www.youtube.com"),
        ("open the youtube", "https://www.youtube.com"),
        ("open my gmail", "https://mail.google.com"),
        ("open you tube", "https://www.youtube.com"),
        ("open You Tube music", "https://music.youtube.com"),
        ("open git hub", "https://github.com"),
        ("open g mail", "https://mail.google.com"),
        ("open chat gpt", "https://chatgpt.com"),
        ("open linked in", "https://www.linkedin.com"),
        ("open whats app web", "https://web.whatsapp.com"),
        ("open calendar", "Calendar"),
        ("open Calendar?", "Calendar"),
        ("open maps", "Maps.app"),
        ("open maps.", "Maps.app"),
        ("open Notes.", "Notes"),
        ("open Notes?", "Notes"),
        ("open notes,", "notes"),
        ("open notes…", "notes"),
        ("open the Google Drive", "https://drive.google.com"),
    ],
)
def test_trailing_dictation_punctuation_and_spoken_site_names(text, expected):
    assert intent(text).text == expected


@pytest.mark.parametrize(
    "text, expected",
    [
        ("scroll down?", instant.Intent("scroll", dy=360)),
        ("scroll down…", instant.Intent("scroll", dy=360)),
        ("click here?", instant.Intent("click")),
        ("click…", instant.Intent("click")),
        ("double click?", instant.Intent("click", count=2)),
        ("press return?", instant.Intent("press", keys=("return",))),
        ("wait 2 seconds?", instant.Intent("wait", ms=2000)),
        ("next tab.", instant.Intent("press", keys=("control", "tab"))),
    ],
)
def test_trailing_question_mark_and_ellipsis_on_commands(text, expected):
    assert mac(text) == expected


def test_trailing_question_mark_in_typed_text():
    # Unquoted punctuation still reads as a task (as before); quoted text keeps it.
    assert mac("type hello?") is None
    assert mac('type "hello?"') == instant.Intent("type", text="hello?")
    assert mac('type "see you at 5, ok"') == instant.Intent("type", text="see you at 5, ok")


# ------------------------------------------------- app vs site / app aliases
@pytest.mark.parametrize(
    "text, expected",
    [
        ("open Apple Music", "Music.app"),
        ("open apple music.", "Music.app"),
        ("open the Apple Music app", "Music.app"),
        ("open Apple Music from the dock", "Music.app"),
        ("open Apple Music from my dock", "Music.app"),
        ("open my email", "Mail"),
        ("open email", "Mail"),
        ("open e mail", "Mail"),
        ("open my files", "Finder"),
        ("open the file manager", "Finder"),
        ("open music", "Music.app"),
        ("open Music.", "Music.app"),
        ("open the music folder", "music folder"),
        ("open Music folder", "Music folder"),
        ("open the Music folder", "Music folder"),
        ("open Desktop folder", "Desktop folder"),
        ("open the Desktop folder", "Desktop folder"),
        ("open the home folder", "home folder"),
        ("open the Documents folder", "Documents folder"),
        ("open my Downloads folder", "Downloads folder"),
        ("open the Home app", "Home.app"),
        ("open Home app", "Home.app"),
        ("open home", "home"),
        ("open the Downloads folder", "Downloads folder"),
        ("open System Settings", "System Settings"),
        ("open app store", "app store"),
        ("open Safari.app", "Safari.app"),
        ("open com.apple.Notes.", "com.apple.Notes"),
        ("open ~/Projects", "~/Projects"),
    ],
)
def test_app_names_folders_and_aliases_on_macos(text, expected):
    assert intent(text).text == expected


@pytest.mark.parametrize(
    "text, expected",
    [
        ("open chrome", "Google Chrome"),
        ("open Chrome", "Google Chrome"),
        ("open google chrome browser", "Google Chrome"),
        ("open chrome browser", "Google Chrome"),
        ("open Google Chrome Canary", "Google Chrome Canary"),
        ("open brave", "Brave Browser"),
        ("open brave browser", "Brave Browser"),
        ("open Brave from dock", "Brave Browser"),
        ("open Brave from the dock", "Brave Browser"),
        ("open Apple Music from dock", "Music.app"),
        ("open Chrome from dock", "Google Chrome"),
        ("open Brave Browser app", "Brave Browser"),
        ("open edge", "Microsoft Edge"),
        ("open word", "Microsoft Word"),
        ("open excel", "Microsoft Excel"),
        ("open powerpoint", "Microsoft PowerPoint"),
        ("open power point", "Microsoft PowerPoint"),
        ("open outlook", "Microsoft Outlook"),
        ("open teams", "Microsoft Teams"),
        ("open one note", "Microsoft OneNote"),
        ("open vs code", "Visual Studio Code"),
        ("open vscode", "Visual Studio Code"),
        ("open anti gravity", "Antigravity"),
        ("open antigravity", "Antigravity"),
        ("open settings", "System Settings"),
        ("open system preferences", "System Settings"),
        ("open apple calendar", "Calendar"),
        ("open apple tv", "TV.app"),
        ("open apple maps", "Maps.app"),
        ("open imessage", "Messages"),
        ("open zoom", "zoom.us"),
        ("open what's app", "WhatsApp"),
    ],
)
def test_spoken_macos_app_aliases(text, expected):
    assert intent(text).text == expected


@pytest.mark.parametrize("platform", ["windows", "linux"])
def test_mac_app_aliases_do_not_rewrite_names_on_other_platforms(platform):
    # Other clients have their own app names; the macOS alias table stays off.
    assert instant.match("open Chrome", platform=platform).text == "Chrome"
    assert instant.match("open Apple Music", platform=platform).text == "Apple Music"


@pytest.mark.parametrize("platform", ["windows", "linux"])
@pytest.mark.parametrize("name", ["Google Chrome", "Google Chrome Canary"])
def test_site_head_app_names_are_not_content_requests(platform, name):
    # A full app/browser name opens instantly on every platform; only extra
    # words after the site head ("Google Chrome beta") go to the planner.
    got = instant.match(f"open {name}", platform=platform)
    assert got is not None and got.kind == "open" and got.text == name
    assert instant.match("open Google Chrome beta", platform=platform) is None
    assert instant.match("open YouTube tamil songs", platform=platform) is None


@pytest.mark.parametrize(
    "text",
    [
        "open browser",
        "open the browser",
        "open a browser",
        "open app",
    ],
)
def test_generic_open_of_a_browser_or_app_goes_to_the_planner(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text",
    [
        "open Apple Music and play some Tamil songs",
        "open Apple Music from the dock and play Tamil songs in it",
        "open YouTube and play Tamil songs from",
        "open youtube tamil songs",
        "open youtube music tamil songs",
        "open gmail inbox",
        "open calendar week",
        "open apple music tamil songs",
        "open google chrome beta",
        "open System Settings display",
        "open Antigravity and type a prompt",
        "open anti gravity and type build a file",
        "open notes and type some random names",
        "open notes in brave",
        "open the file in Preview",
        "open Safari in Chrome",
        "open Notes using Spotlight",
        "open Notes via Spotlight",
        "open Notes through Spotlight",
        "use Spotlight to open Notes",
        "Open YouTube. Play Tamil songs.",
        "Open Notes. Type hello.",
        "open youtube.play tamil songs",
        "open Safari. And then click the first result",
    ],
)
def test_content_and_multi_intent_requests_go_to_the_planner(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text, expected",
    [
        ("open Tor Browser", "Tor Browser"),
        ("open Mullvad Browser", "Mullvad Browser"),
        ("open Brave Browser", "Brave Browser"),
        ("open Firefox Developer Edition", "Firefox Developer Edition"),
        ("open Safari Technology Preview", "Safari Technology Preview"),
        ("open Arc Browser", "Arc"),
    ],
)
def test_full_browser_app_names_are_kept_not_truncated(text, expected):
    assert intent(text).text == expected


def test_site_list_no_longer_shadows_mac_apps():
    # The Calendar and Maps apps win; the web services answer to "google ...".
    assert "calendar" not in SITES and "maps" not in SITES
    assert SITES["google calendar"] == "https://calendar.google.com"
    assert SITES["google maps"] == "https://maps.google.com"
    assert site_url("you tube") == "https://www.youtube.com"
    assert instant_link("you tube") == "https://www.youtube.com"
    assert instant_link("Calendar") is None
    assert instant_link("Maps") is None
    for name in (
        "youtube music",
        "google drive",
        "google docs",
        "google sheets",
        "google slides",
        "google photos",
        "instagram",
        "facebook",
        "flipkart",
        "prime video",
        "hotstar",
        "jiohotstar",
        "chatgpt",
        "gemini",
    ):
        assert name in SITES and SITES[name].startswith("https://")


def test_every_curated_site_still_opens_instantly():
    for name, url in SITES.items():
        assert mac(f"open {name}") == instant.Intent("open", text=url)
        assert mac(f"Please, open the {name}?") == instant.Intent("open", text=url)


# ----------------------------------------------------- browser name parsing
@pytest.mark.parametrize(
    "text, browser",
    [
        ("open youtube in brave", "brave"),
        ("open youtube in brave browser", "brave"),
        ("open youtube in the brave browser", "brave"),
        ("open youtube in my brave browser app", "brave"),
        ("open gmail in chromium", "chromium"),
        ("open gmail on Brave", "brave"),
        ("open gmail on the chrome browser", "chrome"),
        ("open gmail in google chrome", "chrome"),
        ("open gmail with Mozilla Firefox", "firefox"),
        ("open gmail using the Microsoft Edge browser", "edge"),
        ("open reddit in Safari.", "safari"),
        ("open Instagram in Opera", "opera"),
        ("open x in Vivaldi", "vivaldi"),
        ("open GitHub in Arc Browser", "arc"),
    ],
)
def test_open_site_in_browser_phrasings(text, browser):
    got = intent(text)
    assert got.kind == "open" and got.browser == browser
    assert got.text.startswith("https://")


@pytest.mark.parametrize(
    "name, expected",
    [
        ("brave", "brave"),
        ("Brave Browser", "brave"),
        ("brave browser app", "brave"),
        ("the brave browser", "brave"),
        ("my Google Chrome browser", "chrome"),
        ("chrome browser", "chrome"),
        ("Microsoft Edge", "edge"),
        ("edge browser", "edge"),
        ("Safari Browser", "safari"),
        ("Mozilla Firefox", "firefox"),
        ("firefox browser app", "firefox"),
        ("operating system", None),
        ("Arc Browser", "arc"),
        ("TextEdit", None),
        ("chrome canary", None),
        ("", None),
    ],
)
def test_browser_name_aliases_and_suffixes(name, expected):
    assert browser_name(name) == expected


@pytest.mark.parametrize(
    "text",
    [
        "open gmail in brave and check my inbox",
        "open gmail in brave or chrome",
        "open gmail in TextEdit",
        "open notes on brave",
        "open gmail in brave using my work profile",
    ],
)
def test_ambiguous_or_multi_step_browser_requests_go_to_the_planner(text):
    assert mac(text) is None


# ---------------------------------------------------------- go to / navigate
@pytest.mark.parametrize(
    "text, url, browser",
    [
        ("go to youtube", "https://www.youtube.com", None),
        ("Go to YouTube.", "https://www.youtube.com", None),
        ("take me to gmail", "https://mail.google.com", None),
        ("navigate to google calendar", "https://calendar.google.com", None),
        ("go to example.com", "https://example.com", None),
        ("go to google.com?", "https://google.com", None),
        ("go to https://example.com.", "https://example.com", None),
        ("go to https://example.com/page?", "https://example.com/page", None),
        ("navigate to google.com!", "https://google.com", None),
        ("take me to https://example.com/Path?q=1.", "https://example.com/Path?q=1", None),
        ("go to you tube in brave browser", "https://www.youtube.com", "brave"),
        ("take me to reddit on Firefox", "https://www.reddit.com", "firefox"),
        ("go to https://example.com/Path?q=1 in Safari", "https://example.com/Path?q=1", "safari"),
    ],
)
def test_go_to_and_take_me_to_links(text, url, browser):
    assert mac(text) == instant.Intent("open", text=url, browser=browser)


@pytest.mark.parametrize(
    "text",
    [
        "go to youtube and play Tamil songs",
        "go to settings",
        "take me to the airport",
        "go to the previous tab",  # tab command, not a link
        "go down a page",  # page scroll, not a link
        "go to top",  # page_top only in a browser
    ],
)
def test_go_to_without_a_link_target_is_not_an_instant_open(text):
    if text in {"go to the previous tab", "go down a page"}:
        assert mac(text, app="Safari") is not None
    else:
        assert mac(text) is None


def test_go_to_top_and_bottom_are_browser_only():
    # In a browser they are the top/bottom page keys.
    assert mac("go to top", app="Safari") == instant.Intent("press", keys=("cmd", "up"))
    assert mac("scroll to the bottom", app="Chrome") == instant.Intent("press", keys=("cmd", "down"))
    # Outside a browser (or when the app is unknown) the planner decides:
    # cmd+up in Finder opens the enclosing folder.
    for app in ("Mail", "Xcode", "Finder", None):
        for text in ("scroll to top", "go to top", "go to bottom of the page", "scroll to the bottom"):
            assert mac(text, app=app) is None, (app, text)


@pytest.mark.parametrize(
    "text, kind, expected",
    [
        ("scroll to the top", "page_top", ("cmd", "up")),
        ("scroll up to the top of the page", "page_top", ("cmd", "up")),
        ("scroll all the way up", "page_top", ("cmd", "up")),
        ("go to top", "page_top", ("cmd", "up")),
        ("jump to the top of this page", "page_top", ("cmd", "up")),
        ("top of the page", "page_top", ("cmd", "up")),
        ("scroll to bottom", "page_bottom", ("cmd", "down")),
        ("scroll down to the bottom of the page", "page_bottom", ("cmd", "down")),
        ("go all the way down", "page_bottom", ("cmd", "down")),
        ("bottom of the page", "page_bottom", ("cmd", "down")),
        ("jump to bottom", "page_bottom", ("cmd", "down")),
    ],
)
def test_page_top_and_bottom_phrases(text, kind, expected):
    assert instant.match(text, platform="macos", app="Safari") == instant.Intent("press", keys=expected)


@pytest.mark.parametrize(
    "platform, top, bottom",
    [
        ("macos", ("cmd", "up"), ("cmd", "down")),
        ("windows", ("control", "home"), ("control", "end")),
        ("linux", ("control", "home"), ("control", "end")),
    ],
)
def test_page_top_and_bottom_keys_per_platform(platform, top, bottom):
    app = "chrome.exe" if platform == "windows" else "Firefox"
    assert instant.match("scroll to top", platform=platform, app=app).keys == top
    assert instant.match("scroll to bottom", platform=platform, app=app).keys == bottom


# -------------------------------------------------------------- scroll / wait
@pytest.mark.parametrize(
    "text, expected",
    [
        ("scroll down two lines", instant.Intent("scroll", dy=240)),
        ("scroll up three notches", instant.Intent("scroll", dy=-360)),
        ("scroll down one step", instant.Intent("scroll", dy=120)),
        ("scroll down ten lines", instant.Intent("scroll", dy=1200)),
        ("scroll down by a bit", instant.Intent("scroll", dy=120)),
        ("scroll down a little", instant.Intent("scroll", dy=120)),
        ("scroll up a lot", instant.Intent("scroll", dy=-960)),
        ("scroll down a page", instant.Intent("scroll", pages=1.0)),
        ("scroll up an entire page", instant.Intent("scroll", pages=-1.0)),
        ("scroll down ten pages", instant.Intent("scroll", pages=10.0)),
        ("go down two screens", instant.Intent("scroll", pages=2.0)),
        ("scroll down half a page", instant.Intent("scroll", pages=0.5)),
        ("scroll down by half a page", instant.Intent("scroll", pages=0.5)),
        ("scroll down a whole page", instant.Intent("scroll", pages=1.0)),
    ],
)
def test_scroll_phrases_in_words(text, expected):
    assert mac(text) == expected


@pytest.mark.parametrize(
    "text",
    [
        "scroll down eleven pages",
        "scroll down 40 pages",
        "scroll down 0",
        "scroll down 31",
        "scroll to top",
        "scroll up the page and click",
    ],
)
def test_scroll_limits_and_extra_words_go_to_planner(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text, ms",
    [
        ("wait 2 seconds", 2000),
        ("wait for 2 seconds", 2000),
        ("Wait 2 secs.", 2000),
        ("wait 2s", 2000),
        ("wait 500ms", 500),
        ("wait two seconds", 2000),
        ("wait ten seconds", 10000),
        ("wait a second", 1000),
        ("wait a sec", 1000),
        ("wait a moment", 1000),
        ("wait one second", 1000),
        ("wait half a second", 500),
        ("wait 500 ms", 500),
        ("wait 500 milliseconds", 500),
        ("wait 1 msec", 1),
        ("wait 0 ms", 0),
    ],
)
def test_wait_phrases(text, ms):
    assert intent(text) == instant.Intent("wait", ms=ms)


@pytest.mark.parametrize(
    "text",
    [
        "wait",
        "wait 2",
        "wait 2.5 seconds",
        "wait 15 seconds",
        "wait a minute",
        "wait a few seconds",
        "wait and see",
    ],
)
def test_ambiguous_or_too_long_waits_go_to_planner(text):
    assert mac(text) is None


def test_wait_plan_and_gate_accept_the_line():
    for text, line in [("wait 2 seconds", "wait 2000"), ("wait a second", "wait 1000"), ("wait 500 ms", "wait 500")]:
        lines = instant.plan(instant.match(text, platform="macos"), 640, 400)
        assert lines == [line]
        cmd = parse_line(lines[0])
        assert isinstance(cmd, Command) and cmd.verb == "wait" and cmd.args == {"ms": int(line.split()[1])}
    with pytest.raises(instant.InstantError):
        instant.plan(instant.Intent("wait", ms=20000), 640, 400)


@pytest.mark.parametrize(
    "text, expected",
    [
        ("click on it", instant.Intent("click")),
        ("click this", instant.Intent("click")),
        ("click there please", instant.Intent("click")),
        ("double click on that", instant.Intent("click", count=2)),
        ("double-click here", instant.Intent("click", count=2)),
        ("right click on it", instant.Intent("click", button="right")),
    ],
)
def test_click_pointer_phrases(text, expected):
    assert mac(text) == expected


# ---------------------------------- media, volume, screenshot routing choices
@pytest.mark.parametrize(
    "text",
    [
        "play some Tamil songs",
        "play Tamil music",
        "put on some Tamil songs",
        "put on Spotify",
        "play on YouTube",
        "pause",
        "play some Tamil songs",
        "play Tamil music",
        "put on some Tamil songs",
        "put on Spotify",
        "play on YouTube",
        "pause",
        "pause the video",
        "play the video",
        "play Tamil songs on Spotify",
        "play Tamil songs on YouTube from",
        "play the first song on YouTube",
        "search YouTube for Tamil songs and play the first one",
        "open Apple Music and play some Tamil songs",
        "open music and play some Tamil songs",
        "open Spotify and play Tamil songs",
        "open YouTube, search for Tamil songs and play the top result",
        "search google for dosa and open the first result",
    ],
)
def test_ambiguous_playback_or_multi_step_search_requests_stay_with_the_planner(text):
    # Ambiguous playback (which app/song?), a dangling phrase, a targeted
    # pick ("play the first song"), or a request with more steps than a
    # search URL can do: never claimed by instant. Media transport keys and
    # single-intent site searches are instant now (tests/test_playbook_rungs.py).
    assert mac(text) is None


@pytest.mark.parametrize(
    "text, url",
    [
        ("play Tamil songs on YouTube", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("play some Tamil songs on YouTube", "https://www.youtube.com/results?search_query=some+Tamil+songs"),
        ("play Tamil songs on YouTube Music", "https://music.youtube.com/search?q=Tamil+songs"),
        ("search YouTube for Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("search google for Tamil songs", "https://www.google.com/search?q=Tamil+songs"),
        ("search for Tamil songs", "https://www.google.com/search?q=Tamil+songs"),
        ("open YouTube and play Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("open YouTube and play some Tamil songs", "https://www.youtube.com/results?search_query=some+Tamil+songs"),
        ("open YouTube and search for Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        ("open YouTube in brave and play Tamil songs", "https://www.youtube.com/results?search_query=Tamil+songs"),
        (
            "open YouTube in Brave and search for Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
        ),
    ],
)
def test_unambiguous_search_and_play_on_youtube_are_instant(text, url):
    got = mac(text)
    assert got is not None and got.kind == "open" and got.text == url, text
    if text.startswith("play ") or "play" in text:
        assert got.say.startswith("Opened YouTube") and "Pick one to play" in got.say, text
    else:
        assert got.say == ""
    lines = instant.plan(got, 1280, 800)
    assert lines[0].startswith(f'open "{url}"')
    assert len(lines) == (2 if got.say else 1)


@pytest.mark.parametrize(
    "text, keys",
    [
        ("turn up the volume", ("volumeup",)),
        ("turn the volume up", ("volumeup",)),
        ("volume up", ("volumeup",)),
        ("volume down", ("volumedown",)),
        ("mute", ("mute",)),
        ("unmute", ("mute",)),
        ("mute the sound", ("mute",)),
        ("mute music", ("mute",)),
    ],
)
def test_volume_and_mute_keys_are_instant(text, keys):
    got = mac(text)
    assert got is not None and got.kind == "press" and got.keys == keys, text


@pytest.mark.parametrize(
    "text",
    [
        "set the volume to 50",
        "volume 50",
        "turn the volume to maximum",
    ],
)
def test_volume_levels_stay_with_the_planner(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text",
    [
        # Explicit whole-screen screenshot requests are instant now (one
        # `press cmd+shift+3`, see test_screenshot_planner.py); multi-step or
        # non-whole-screen screenshot tasks stay with the planner.
        "take a screenshot and open it",
        "take a screenshot then tell me where it went",
        "take a screenshot of this window",
        "screenshot this window",
        "take a screenshot of the top left corner",
        "take a screenshot in 5 seconds",
    ],
)
def test_multi_step_and_partial_screenshot_requests_stay_with_the_planner(text):
    assert mac(text) is None


@pytest.mark.parametrize(
    "text",
    [
        "take a screenshot",
        "take screenshot",
        "screenshot",
        "screenshot this",
        "take a screenshot of the screen",
        "capture the screen",
    ],
)
def test_explicit_screenshot_requests_are_instant(text):
    assert mac(text) == instant.Intent("press", keys=("cmd", "shift", "3"))


# ---------------------------------------------------------- plan / gate wiring
def test_wire_wake_word_open_and_wait_run_as_instant_tasks(monkeypatch):
    from test_instant import NoNetwork, ack, client, send, until

    NoNetwork(monkeypatch)

    async def run():
        async with client("dry-run") as (ws, session):
            await send(ws, "input.text.append", text="Hey Rashy, open YouTube.")
            cmd = (await until(ws, "computer.commands"))["cmds"][0]
            assert cmd["line"] == 'open "https://www.youtube.com"'
            await ack(ws, cmd)
            done = await until(ws, "task.updated", state="done")
            # The wake phrase is addressed to Rashy, not part of the stored task title.
            assert done["title"] == "open YouTube."
            await asyncio.wait_for(session.job, 1)

            await send(ws, "input.text.append", text="wait 2 seconds")
            cmd = (await until(ws, "computer.commands"))["cmds"][0]
            assert cmd["line"] == "wait 2000"
            await ack(ws, cmd)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(session.job, 1)

            # A multi-step request the search recipe cannot finish is still planned.
            assert (
                instant.match("open YouTube, search for Tamil songs and play the first result", platform="macos")
                is None
            )

    asyncio.run(run())


def test_new_lines_parse_and_pass_through_the_gate(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    gate = SafetyGate(platform="macos")
    cases = [
        ("wait 2 seconds", "wait 2000"),
        ("scroll to top", "press cmd+up"),
        ("scroll to bottom", "press cmd+down"),
        ("open Apple Music", 'open "Music.app"'),
        ("open Music folder", 'open "Music folder"'),
        ("open the Downloads folder", 'open "Downloads folder"'),
        ("go to youtube in brave", 'open "https://www.youtube.com" in brave'),
        ("go to google.com?", 'open "https://google.com"'),
    ]
    for text, line in cases:
        lines = instant.plan(instant.match(text, platform="macos", app="Safari"), 640, 400)
        assert lines == [line], text
        cmd = parse_line(line)
        assert isinstance(cmd, Command), text
        verdict = asyncio.run(gate.check(cmd))
        assert verdict.action == "allow", (line, verdict)
