"""Instant web search, play-on-YouTube, clipboard, volume, tab and switch
fast paths: URL building, routing boundaries, plan lines, the safety gate and
the real websocket flow (no network, model or real input)."""

from __future__ import annotations

import asyncio
import json
from contextlib import asynccontextmanager
from io import BytesIO

import pytest
from PIL import Image

from brain_host import as_brain_host
from rashy import instant
from rashy.commands import parse_line
from rashy.config import Config
from rashy.open_links import SEARCH_URLS, search_site, search_url
from rashy.safety.gate import SafetyGate
from rashy.server import Hub
from rashy.server.session import HEADER
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

from test_instant import NoNetwork


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


def mac(text, **kw):
    return instant.match(text, platform="macos", mode="drive", **kw)


def lines(text, **kw):
    got = mac(text, **kw)
    assert got is not None, text
    return instant.plan(got, 1280, 800, pointer=(640, 400))


# ------------------------------------------------------------- search URLs
def test_search_sites_normalize_spoken_names_and_aliases():
    assert search_site("YouTube") == "youtube"
    assert search_site("you tube") == "youtube"
    assert search_site("YouTube Music") == "youtube music"
    assert search_site("you tube music") == "youtube music"
    assert search_site("google maps") == "google maps"
    assert search_site("twitter") == "x"
    assert search_site("Spotify") is None
    assert search_site("my notes") is None
    assert set(SEARCH_URLS) >= {"google", "youtube", "youtube music", "amazon", "github", "reddit", "netflix"}


def test_search_url_encodes_queries_and_bounds_length():
    assert search_url("google", "best dosa recipe") == "https://www.google.com/search?q=best+dosa+recipe"
    assert search_url("youtube", "Tamil songs") == "https://www.youtube.com/results?search_query=Tamil+songs"
    assert search_url("youtube music", "Tamil songs") == "https://music.youtube.com/search?q=Tamil+songs"
    tamil = search_url("youtube", "தமிழ் பாடல்கள்")
    assert tamil and tamil.startswith("https://www.youtube.com/results?search_query=%E0%AE")
    assert search_url("google", "mac & cheese?") == "https://www.google.com/search?q=mac+%26+cheese%3F"
    assert search_url("google", "   ") is None
    assert search_url("google", "a" * 121) is None
    assert search_url("unknown", "cats") is None


# ----------------------------------------------------------- search routing
@pytest.mark.parametrize(
    "text, url, browser",
    [
        ("search for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("Search for best dosa recipe.", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("search the web for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("search online for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("google best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("look up best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("search google for best dosa recipe", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("search youtube for tamil songs", "https://www.youtube.com/results?search_query=tamil+songs", None),
        ("search you tube for tamil songs", "https://www.youtube.com/results?search_query=tamil+songs", None),
        ("search YouTube Music for tamil songs", "https://music.youtube.com/search?q=tamil+songs", None),
        ("search amazon for usb cable", "https://www.amazon.com/s?k=usb+cable", None),
        ("search github for raycast", "https://github.com/search?q=raycast", None),
        ("search reddit for mechanical keyboards", "https://www.reddit.com/search/?q=mechanical+keyboards", None),
        ("search for tamil songs on YouTube", "https://www.youtube.com/results?search_query=tamil+songs", None),
        ("look up tamil songs on YouTube", "https://www.youtube.com/results?search_query=tamil+songs", None),
        ("search for best dosa recipe in brave", "https://www.google.com/search?q=best+dosa+recipe", "brave"),
        ("search for best dosa recipe in the browser", "https://www.google.com/search?q=best+dosa+recipe", None),
        ("search for movies in 2025", "https://www.google.com/search?q=movies+in+2025", None),
        ("google tamil songs on YouTube", "https://www.youtube.com/results?search_query=tamil+songs", None),
        ("google maps", "https://maps.google.com", None),
        ("google photos", "https://photos.google.com", None),
        ("google youtube", "https://www.youtube.com", None),
    ],
)
def test_search_commands_open_the_search_url(text, url, browser):
    got = mac(text)
    assert got is not None and got.kind == "open", text
    assert got.text == url, text
    assert got.browser == browser, text
    assert got.say == ""
    assert lines(text) == [f'open "{url}"' + (f" in {browser}" if browser else "")]


@pytest.mark.parametrize(
    "text",
    [
        "search",
        "search for",
        "search for cats and open the first result",
        "search for cats then click the first link",
        "search mail for invoice",
        "search my notes for groceries",
        "search for 'best dosa'",
        'search for "best dosa"',
        "search for cats from",
        "search for cats and",
        "search for " + "x" * 130,
        "google",
        "look up",
        "look up cats and open the first link",
        "find the cheapest flight to Lisbon",
    ],
)
def test_ambiguous_or_multi_step_searches_stay_with_the_planner(text):
    assert instant.match(text, platform="macos", app="Safari", mode="drive") is None


# ------------------------------------------------------ play on YouTube
@pytest.mark.parametrize(
    "text, url, browser, engine",
    [
        ("play Tamil songs on YouTube", "https://www.youtube.com/results?search_query=Tamil+songs", None, "YouTube"),
        (
            "play Tamil songs on youtube in brave",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
            "YouTube",
        ),
        (
            "play Tamil songs on YouTube Music",
            "https://music.youtube.com/search?q=Tamil+songs",
            None,
            "YouTube Music",
        ),
        (
            "play Tamil songs on you tube music in Chrome",
            "https://music.youtube.com/search?q=Tamil+songs",
            "chrome",
            "YouTube Music",
        ),
        (
            "play rock and roll on YouTube",
            "https://www.youtube.com/results?search_query=rock+and+roll",
            None,
            "YouTube",
        ),
    ],
)
def test_play_on_youtube_opens_results_and_says_to_pick_one(text, url, browser, engine):
    got = mac(text)
    assert got is not None and got.kind == "open" and got.text == url and got.browser == browser, text
    assert got.say.startswith(f"Opened {engine} search results for")
    assert got.say.endswith("Pick one to play.")
    planned = lines(text)
    assert planned[0] == f'open "{url}"' + (f" in {browser}" if browser else "")
    assert planned[1] == f'say "{got.say}"'
    say = parse_line(planned[1])
    assert say is not None and say.verb == "say" and say.args["text"] == got.say


@pytest.mark.parametrize(
    "text",
    [
        "play Tamil songs",
        "play some Tamil songs",
        "play on YouTube",
        "play Tamil songs on Spotify",
        "play Tamil songs on YouTube from",
        "play Tamil songs on YouTube and open the first result",
        "play the first song on YouTube",
        "play the first video on YouTube",
        "play top result on YouTube",
        "play Tamil songs on YouTube in the app",
        "pause",
        # "next song" moved to the deterministic media transport verb (RASH-56:
        # `media next`, tests/test_playbook_rungs.py).
    ],
)
def test_ambiguous_playback_stays_with_the_planner(text):
    assert instant.match(text, platform="macos", app="Brave Browser", mode="drive") is None


# ------------------------------------------------- open <site> and search/play
@pytest.mark.parametrize(
    "text, url, browser, spoken",
    [
        (
            "open YouTube and search for Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            None,
            False,
        ),
        (
            "open YouTube and play Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            None,
            True,
        ),
        (
            "open YouTube and play some Tamil songs",
            "https://www.youtube.com/results?search_query=some+Tamil+songs",
            None,
            True,
        ),
        (
            "open YouTube in Brave and search for Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
            False,
        ),
        (
            "open YouTube in brave browser and search for Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
            False,
        ),
        (
            "open YouTube in brave and play Tamil songs",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
            True,
        ),
        (
            "open YouTube and play Tamil songs in brave",
            "https://www.youtube.com/results?search_query=Tamil+songs",
            "brave",
            True,
        ),
        (
            "open you tube music and search for Tamil songs",
            "https://music.youtube.com/search?q=Tamil+songs",
            None,
            False,
        ),
        (
            "open google and search for best dosa recipe",
            "https://www.google.com/search?q=best+dosa+recipe",
            None,
            False,
        ),
        (
            "open google maps and search for coffee",
            "https://www.google.com/maps/search/?api=1&query=coffee",
            None,
            False,
        ),
        (
            "open youtube and find tamil songs",
            "https://www.youtube.com/results?search_query=tamil+songs",
            None,
            False,
        ),
    ],
)
def test_open_site_and_search_or_play_is_one_instant_open(text, url, browser, spoken):
    got = mac(text)
    assert got is not None and got.kind == "open" and got.text == url and got.browser == browser, text
    assert bool(got.say) is spoken, text
    planned = lines(text)
    assert planned[0] == f'open "{url}"' + (f" in {browser}" if browser else "")
    assert len(planned) == (2 if spoken else 1)


@pytest.mark.parametrize(
    "text",
    [
        "open YouTube, search for Tamil songs and play the top result",
        "open YouTube and play Tamil songs from",
        "open YouTube and play Tamil songs from the first result",
        "open YouTube and play the first song",
        "open YouTube and search for Tamil songs and play",
        "open YouTube in the app and search for Tamil songs",
        "open Safari and search for kites",
        "open Spotify and play Tamil songs",
        "open Apple Music and play some Tamil songs",
        "open notes and search for milk",
        "open YouTube and open Gmail",
    ],
)
def test_open_and_recipes_reject_unknown_sites_browsers_and_extra_steps(text):
    assert instant.match(text, platform="macos", app="Brave Browser", mode="drive") is None


# ----------------------------------------------------------- switch to app
@pytest.mark.parametrize(
    "text, app",
    [
        ("switch to Safari", "Safari"),
        ("switch to safari.", "Safari"),
        ("switch to the mail app", "Mail"),
        ("switch to chrome", "Google Chrome"),
        ("switch to brave", "Brave Browser"),
        ("switch to notes", "Notes"),
        ("switch to System Settings", "System Settings"),
    ],
)
def test_switch_to_app_is_instant_in_drive_mode(text, app):
    got = instant.match("Hi Rashy, " + text, platform="macos", mode="drive")
    assert got is not None and got.kind == "open" and got.text == app, text
    assert instant.plan(got, 1280, 800) == [f'open "{app}"']


@pytest.mark.parametrize("mode", ["background", "dry-run", None])
def test_switch_to_app_stays_with_the_planner_outside_drive(mode):
    # Background `open` does not bring the app forward, so claiming a switch
    # there would be false: the planner explains it instead.
    assert instant.match("switch to Safari", platform="macos", mode=mode) is None


def test_switch_to_app_needs_macos_and_a_known_app():
    assert instant.match("switch to Safari", platform="windows", mode="drive") is None
    for text in ("switch to dark mode", "switch to the app", "switch to Safari and open Mail"):
        assert instant.match(text, platform="macos", mode="drive") is None, text


# ---------------------------------------- clipboard, volume, close tab keys
MAC_KEYS = {
    "copy": ("cmd", "c"),
    "copy that": ("cmd", "c"),
    "copy the selection": ("cmd", "c"),
    "paste": ("cmd", "v"),
    "paste it here": ("cmd", "v"),
    "cut": ("cmd", "x"),
    "cut the selected text": ("cmd", "x"),
    "select all": ("cmd", "a"),
    "select everything": ("cmd", "a"),
    "redo": ("cmd", "shift", "z"),
    "undo": ("cmd", "z"),
    "close this tab": ("cmd", "w"),
    "close tab": ("cmd", "w"),
    "close the current tab": ("cmd", "w"),
    "volume up": ("volumeup",),
    "turn up the volume": ("volumeup",),
    "turn the volume up": ("volumeup",),
    "louder": ("volumeup",),
    "volume down": ("volumedown",),
    "turn down the volume": ("volumedown",),
    "quieter": ("volumedown",),
    "mute": ("mute",),
    "mute the sound": ("mute",),
    "unmute": ("mute",),
}
OTHER_KEYS = {
    "copy": ("control", "c"),
    "paste": ("control", "v"),
    "cut": ("control", "x"),
    "select all": ("control", "a"),
    "redo": ("control", "shift", "z"),
    "close this tab": ("control", "w"),
    "volume up": ("volumeup",),
    "mute": ("mute",),
}


@pytest.mark.parametrize("text, keys", list(MAC_KEYS.items()))
def test_editing_volume_and_close_tab_phrases_on_macos(text, keys):
    app = "Safari" if "tab" in text else "Notes"
    got = instant.match(text, platform="macos", app=app)
    assert got is not None and got.kind == "press" and got.keys == keys, text
    assert instant.plan(got, 1280, 800) == ["press " + "+".join(keys)]


@pytest.mark.parametrize("text, keys", list(OTHER_KEYS.items()))
def test_editing_volume_and_close_tab_phrases_use_control_off_macos(text, keys):
    app = "Google Chrome"
    got = instant.match(text, platform="windows", app=app)
    assert got is not None and got.kind == "press" and got.keys == keys, text


@pytest.mark.parametrize("text", ["close tab", "close this tab", "close the current tab"])
@pytest.mark.parametrize("app", ["Notes", "Finder", None])
def test_close_tab_is_browser_only(text, app):
    assert instant.match(text, platform="macos", app=app) is None


@pytest.mark.parametrize(
    "text",
    [
        "set the volume to 50",
        "volume 50",
        "close this tab and open a new one",
        "copy this file to Downloads",
        "paste the link into the email",
        "select all the text and delete it",
        "redo the last action twice",
    ],
)
def test_editing_and_volume_extra_steps_stay_with_the_planner(text):
    assert instant.match(text, platform="macos", app="Safari") is None, text


@pytest.mark.parametrize("platform", ["macos", "windows"])
def test_new_press_lines_pass_the_gate_like_model_lines(monkeypatch, platform):
    as_brain_host(monkeypatch, platform)
    gate = SafetyGate(platform=platform)
    for text, app in (
        ("copy", "Safari"),
        ("paste", "Safari"),
        ("cut", "Safari"),
        ("select all", "Safari"),
        ("redo", "Safari"),
        ("volume up", "Safari"),
        ("volume down", "Safari"),
        ("mute", "Safari"),
        ("undo", "Safari"),
    ):
        got = instant.match(text, platform=platform, app=app)
        line = instant.plan(got, 1280, 800)[0]
        cmd = parse_line(line, width=1280, height=800)
        verdict = asyncio.run(gate.check(cmd))
        assert verdict.action == "allow", (text, line, verdict)
    # Closing a tab is still always confirmed by the gate.
    close = parse_line(instant.plan(instant.match("close this tab", platform=platform, app="Safari"), 1280, 800)[0])
    assert asyncio.run(gate.check(close)).action == "confirm"


# --------------------------------------------------------------- wire flow
def frame(seq=17, color="white", ts=0.5):
    buf = BytesIO()
    Image.new("RGB", (128, 96), color).save(buf, "JPEG")
    return HEADER.pack(1, ts, seq) + buf.getvalue()


async def send(ws, kind, **data):
    await ws.send(json.dumps(dict(type=kind, data=data)))


async def until(ws, kind, **fields):
    async with asyncio.timeout(3):
        while True:
            event = json.loads(await ws.recv())
            data = event["data"]
            if event["type"] == kind and fields.items() <= data.items():
                return data


async def ack(ws, c, ok=True):
    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=ok)])


@asynccontextmanager
async def client(mode="drive", *, capabilities=("open.browser",)):
    config = Config(provider="openai:gpt-6-luna", decider="openai:gpt-6-luna", stt="fake:search")
    hub = Hub(config, owner_token=APP_OWNER_TOKEN)
    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(
                ws,
                "session.create",
                mode=mode,
                modes=["dry-run", "background", "drive"],
                drive_consent=True,
                capabilities=list(capabilities),
                platform="macos",
                **owner_fields(),
                displays=[dict(id=7, width_pt=1280, height_pt=800, scale=1, origin=[0, 0])],
            )
            await until(ws, "computer.label.updated", label="Listening")
            await send(ws, "client.state", held=[], frontmost_app="Safari", frontmost_bundle="com.apple.Safari")
            await ws.send(frame())
            await send(ws, "media.frame.meta", seq=17, display=7)
            s = next(iter(hub.sessions))
            await s.ring.wait_first()
            yield ws, s


def test_wire_youtube_search_is_instant_with_no_model_call(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="open YouTube in Brave and search for Tamil songs")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "https://www.youtube.com/results?search_query=Tamil+songs" in brave'
            assert c["mode"] == "drive"
            await ack(ws, c)
            done = await until(ws, "task.updated", state="done")
            assert done["title"] == "open YouTube in Brave and search for Tamil songs"
            await asyncio.wait_for(s.job, 1)
            assert not s.stopped

    asyncio.run(run())


def test_wire_play_on_youtube_opens_results_and_speaks_a_short_disclaimer(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="play Tamil songs on YouTube")
            first = (await until(ws, "computer.commands"))["cmds"][0]
            assert first["line"] == 'open "https://www.youtube.com/results?search_query=Tamil+songs"'
            await ack(ws, first)
            second = (await until(ws, "computer.commands"))["cmds"][0]
            assert second["line"].startswith('say "Opened YouTube search results for Tamil songs.')
            await ack(ws, second)
            done = await until(ws, "task.updated", state="done")
            assert "instant" in " ".join(done.get("notes") or [])
            await asyncio.wait_for(s.job, 1)
            assert not s.stopped

    asyncio.run(run())


def test_wire_close_tab_still_asks_and_a_denied_close_sends_nothing(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="close this tab")
            sent: list[str] = []
            async with asyncio.timeout(3):
                while True:
                    event = json.loads(await ws.recv())
                    kind, data = event["type"], event["data"]
                    if kind == "computer.commands":
                        sent.extend(c["line"] for c in data["cmds"])
                    elif kind == "confirm.request":
                        assert "press cmd+w" in data["summary"]
                        await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                    elif kind == "computer.safety.finished":
                        assert data["outcome"] in ("confirm", "block")
                        if data["outcome"] == "confirm":
                            assert "quits or closes" in data["reason"]
                    elif kind == "error" and data.get("code") == "instant":
                        assert "did not run: confirmation was not granted" in data["message"]
                        break
            await asyncio.wait_for(s.job, 1)
            assert sent == [] and not any(v == "press" for _, v, _ in s.acted)
            assert s.stopped

    asyncio.run(run())


def test_wire_close_tab_approved_runs_cmd_w(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="close tab")
            async with asyncio.timeout(3):
                while True:
                    event = json.loads(await ws.recv())
                    kind, data = event["type"], event["data"]
                    if kind == "confirm.request":
                        await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=True)
                    elif kind == "computer.commands":
                        c = data["cmds"][0]
                        assert c["line"] == "press cmd+w"
                        await ack(ws, c)
                        break
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 1)
            assert not s.stopped

    asyncio.run(run())


def test_wire_switch_to_and_volume_run_through_the_gate(monkeypatch):
    NoNetwork(monkeypatch)

    async def run():
        async with client() as (ws, s):
            await send(ws, "input.text.append", text="switch to Safari")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "Safari"'
            await ack(ws, c)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 1)

            await send(ws, "input.text.append", text="volume up")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "press volumeup"
            await ack(ws, c)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 1)
            assert not s.stopped

    asyncio.run(run())
