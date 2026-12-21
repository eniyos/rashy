"""Multi-step playback-style voice tasks with a scripted planner.

Reproduces the RASH-27 history offline: a planner opens a link, focuses a
search box, types a query, submits it, opens a result, waits and verifies
playback; a second script reissues the link twice and claims done while its
own summary says the page did not load. Uses the offline `local` decider
(the configuration the app runs with when no separate checker key is set),
where step_done is a constant 0.5.
"""

from __future__ import annotations

import asyncio
import json

import pytest

from rashy.brain.loop import (
    BACKGROUND_SCREENSHOT,
    NEUTRAL_STEP_DONE,
    STALE_FRAME_NOTE,
    done_admits_incomplete,
    screenshot_shortcut,
)
from rashy.brain.prompt import NO_ELEMENTS_NOTE, strip_wake, system_prompt
from rashy.commands import parse_line
from rashy.decide.fake import FakeDecider
from rashy.providers.fake import FakeProvider
from rashy.server import dispatch as dispatch_mod

from brain_host import as_brain_host
from test_brain import make
from test_server import client, frame, send


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


class Flow:
    """A fake app client that acks commands, pushes frames and reports focus."""

    def __init__(self, ws, session, *, focus_after=None, delay=0.0, frame_changes=True, reply=None):
        self.ws, self.s = ws, session
        self.focus_after = focus_after or {}
        self.delay = delay
        self.frame_changes = frame_changes
        self.reply = reply
        self.seq = 17
        self.lines: list[str] = []
        self.confirmations: list[str] = []
        self.events: list[dict] = []
        self.tasks: list[asyncio.Task] = []

    async def frame(self, color="white"):
        self.seq += 1
        await self.ws.send(frame(seq=self.seq, color=color))
        await send(self.ws, "media.frame.meta", seq=self.seq, display=7)

    async def report_focus(self, cmd_id, focus):
        if self.delay:
            await asyncio.sleep(self.delay)
        await send(
            self.ws,
            "client.state",
            held=[],
            frontmost_app="Brave",
            pointer={"x": 40, "y": 20},
            ax_focus=dict(focus, after_cmd=cmd_id),
        )

    async def run(self, task, done_states=("done", "stopped", "failed", "cancelled")):
        await send(self.ws, "input.text.append", text=task)
        colors = iter(["gray", "blue", "green", "yellow", "purple", "orange", "pink", "brown"])
        async with asyncio.timeout(15):
            while True:
                event = json.loads(await self.ws.recv())
                self.events.append(event)
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        self.lines.append(c["line"])
                        observed = (
                            {"via": "workspace", "open": "url"} if c["line"].startswith("open") else {"via": "noop"}
                        )
                        extra = self.reply(c["line"]) if self.reply is not None else None
                        result = dict(cmd_id=c["cmd_id"], at=float(self.seq), ok=True, observed=observed)
                        if extra:
                            result.update(extra)
                        await send(self.ws, "computer.command.results", results=[result])
                        await self.frame(next(colors, "white") if self.frame_changes else "white")
                        if c["line"] in self.focus_after:
                            # Like the Mac app: the focus read starts when the last command
                            # finishes and its report is published at once (no 0.5 s tick).
                            await self.report_focus(c["cmd_id"], self.focus_after[c["line"]])
                elif kind == "confirm.request":
                    self.confirmations.append(data["summary"])
                    await send(self.ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                elif kind == "task.updated" and data.get("state") in done_states:
                    return data

    def of(self, kind):
        return [e["data"] for e in self.events if e["type"] == kind]


async def session_flow(
    monkeypatch,
    script,
    *,
    mode="drive",
    task,
    focus_after=None,
    max_turns=None,
    lag=None,
    initial_frame=False,
    frame_changes=True,
    reply=None,
):
    monkeypatch.setenv("OPENROUTER_API_KEY", "test-key")
    planner = FakeProvider(script=script, chunk=7)
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: planner)
    if lag is not None:
        monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_LAG_S", lag)
    async with client(mode, platform="macos", drive_consent=True, capabilities=["open.browser"]) as (ws, s):
        # The app's real planner is a hosted endpoint with the offline checker.
        s.cfg.provider = "openrouter:test/planner"
        s.cfg.decider = "local"
        s.cfg.app_response_timeout_s = 0.05
        if max_turns is not None:
            s.cfg.max_turns = max_turns
        await send(ws, "client.state", held=[], frontmost_app="Finder", pointer={"x": 10, "y": 10})
        flow = Flow(ws, s, focus_after=focus_after, frame_changes=frame_changes, reply=reply)
        if initial_frame:
            await flow.frame("white")
        try:
            final = await flow.run(task)
        finally:
            for t in flow.tasks:
                t.cancel()
            await asyncio.gather(*flow.tasks, return_exceptions=True)
        return flow, final, planner


# ---------------------------------------------------- the real multi-step flow


def test_playback_flow_opens_searches_selects_and_verifies_without_confirmations(monkeypatch):
    """Open YouTube -> click search -> type + click Search -> click a result ->
    wait -> verify -> done, with the offline decider and no element table
    (full-screen Drive, as in the user's RASH-27 runs).

    The client reports the search field's focus as soon as the click's result
    and frame go out, like the Mac app's post-command focus read
    (ClientSession.finish -> startFocusRead -> publishState). The brain does
    not wait for it: the report is already there when the next turn starts."""
    script = [
        'open "https://www.youtube.com" in brave\n',
        "click 40 20\n",
        'type "Tamil songs"\nclick 90 20\n',
        "click 50 70\n",
        "wait 500\n",
        'done "Playing Tamil songs on YouTube"\n',
    ]
    flow = None
    try:
        flow, final, planner = asyncio.run(
            session_flow(
                monkeypatch,
                script,
                task="Open YouTube, search for Tamil songs and play the first result",
                lag=0.01,
                focus_after={
                    "click 40 20": {"role": "AXSearchField", "title": "Search"},
                    "click 90 20": {"role": "AXButton", "title": "Search"},
                    "click 50 70": {"role": "AXLink", "title": "Tamil song"},
                },
            )
        )
        actions = [line for line in flow.lines if not line.startswith(("done", "say"))]
        assert actions == [
            'open "https://www.youtube.com" in brave',
            "click 40 20",
            'type "Tamil songs"',
            "click 90 20",
            "click 50 70",
            "wait 500",
        ]
        assert flow.lines[-1] == 'done "Playing Tamil songs on YouTube"'
        assert flow.confirmations == []
        assert final["state"] == "done"
        assert flow.of("error") == []
        assert len(planner.calls) == 6
        # The search link is opened once; the second turn's prompt in the
        # background test below covers the duplicate case.
    finally:
        if flow is not None:
            for t in flow.tasks:
                t.cancel()


def test_unknown_focus_still_asks_and_never_types_a_spaced_query(monkeypatch):
    """Safety unchanged: with no fresh focus report, a multi-word query asks;
    the user declines, nothing is typed and the stop names the reason."""
    script = ["click 40 20\n", 'type "Tamil songs"\n']
    flow, final, _ = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            task="Open YouTube, search for Tamil songs and play the first result",
            lag=0.01,
            focus_after={},  # the client never reports focus
        )
    )
    assert flow.lines == ["click 40 20"]
    assert len(flow.confirmations) == 1
    assert "focused element is unknown" in flow.confirmations[0]
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["message"] == "Task stopped: type did not run: confirmation was not granted"
    for t in flow.tasks:
        t.cancel()


# ------------------------------------------- the RASH-27 04:30 failure


def test_background_repeated_url_open_is_skipped_and_failure_done_is_not_success(monkeypatch):
    """The 04:30 run opened the same YouTube URL twice in Background mode
    (where a link opens behind the front window), then wrote done admitting
    the page had not loaded and songs had not started. Now the first open
    explains Background mode, the duplicate open is skipped with feedback,
    and the self-admitted failure done is refused; the planner hands the
    partial result to the user with say instead."""
    script = [
        'open "https://www.youtube.com" in brave\n',
        'open "https://www.youtube.com" in brave\n',
        "done \"YouTube is open, but the page hasn't loaded yet, so I couldn't start Tamil songs.\"\n",
        'say "Brave is open behind your window, but I could not start Tamil songs until it is visible."\n',
    ]
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="Hey Rashy, open YouTube, search for Tamil songs and play the first result",
        )
    )
    # The URL line reached the client once, never twice. (done/say lines go
    # to the client as display lines; the open is the only action before say.)
    opens = [line for line in flow.lines if line.startswith("open ")]
    assert opens == ['open "https://www.youtube.com" in brave']
    assert flow.confirmations == []
    assert len(planner.calls) == 4
    second = planner.calls[1]["messages"][1].content
    third = planner.calls[2]["messages"][1].content
    fourth = planner.calls[3]["messages"][1].content
    assert "In Background mode a link opens without bringing the browser to the front" in second
    assert "was skipped: you already opened that link" in third
    assert "but that summary says the task is not complete" in fourth
    assert "couldn't start Tamil songs" in fourth
    # The closing say is the honest handover, not a done success.
    says = flow.of("say")
    assert says and says[-1]["text"].startswith("Brave is open behind your window")
    assert final["state"] == "done"


def test_self_admitted_failure_done_is_unverified_on_the_last_turn(monkeypatch):
    script = [
        "done \"YouTube is open, but the page hasn't loaded yet, so I couldn't start Tamil songs.\"\n",
    ]
    flow, final, _ = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="Open YouTube, search for Tamil songs and play the first result",
            max_turns=1,
        )
    )
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "unverified"
    assert errors[-1]["message"].startswith("Task ended without verification:")
    assert "own summary says the task is not complete" in errors[-1]["message"]
    assert [line for line in flow.lines if not line.startswith("done")] == []


# ---------------------------------------------------- direct Brain units


def test_done_that_admits_failure_pushes_the_planner_to_continue(monkeypatch):
    brain, provider, _, _ = make(
        [
            "done \"YouTube is open, but the page hasn't loaded yet, so I couldn't start Tamil songs.\"\n",
            'done "Playing Tamil songs on YouTube"\n',
        ],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Open YouTube and play Tamil songs"))
    assert result.status == "done" and result.summary == "Playing Tamil songs on YouTube"
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert "that summary says the task is not complete" in told
    assert "Do not write done for a partial or failed result" in told


def test_done_that_admits_failure_with_no_turns_left_is_unverified():
    brain, provider, _, _ = make(
        ["done \"YouTube is open, but the page hasn't loaded yet, so I couldn't start Tamil songs.\"\n"],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("Open YouTube and play Tamil songs"))
    assert result.status == "unverified" and result.verified_p is None
    assert "own summary says the task is not complete" in result.error
    assert "YouTube is open" in result.summary and len(provider.calls) == 1


@pytest.mark.parametrize(
    "summary",
    [
        "Playing Tamil songs on YouTube",
        "Opened YouTube and started the first Tamil song",
        "Safari is open.",
        "Opened Google Chrome.",
        "Searched for Tamil songs and clicked the first result; it is playing.",
        "تم تشغيل الأغنية",
        "nothing left",
        "never",
        # Words that name the thing worked on, not a failure admission.
        "Closed the error dialog",
        "Opened the 'Failed login attempts' help page",
        "Typed 'error' into the search box and clicked Search",
        "Set the timeout to 30 seconds",
        "Cleared the search box showing no results",
        "Opened the Failed login attempts help page",
        "Typed error into the search box and clicked Search",
        "Dismissed the error message and continued",
        "Increased the timeout setting to 60 seconds",
        "Cerré el cuadro de error",
        "J'ai fermé la boîte d'erreur",
        "Fermé le message d'échec",
        "Fehlerdialog geschlossen",
        "Die Fehlermeldung geschlossen",
        "Fechei a caixa de erro",
        "Закрыл окно ошибки",
    ],
)
def test_positive_done_summaries_are_not_flagged(summary):
    assert done_admits_incomplete(summary) is None


@pytest.mark.parametrize(
    "summary",
    [
        "YouTube is open, but the page hasn't loaded yet, so I couldn't start Tamil songs.",
        "The page is still loading.",
        "Could not start playback.",
        "I was unable to open the video.",
        "Failed to load the page.",
        "No results found.",
        "The video is not playing.",
        "No se pudo reproducir la canción.",
        "Die Seite konnte nicht geladen werden.",
        "Opened YouTube but nothing played",
        "Nothing is playing",
        "No songs played",
        "Playback didn't happen",
        "Searched YouTube but got no songs",
        "Searched but there were no results",
        "The search failed.",
        "The request timed out",
        "Got an error while loading",
        "There was an error opening the page",
        "No se reprodujo nada",
        "No sonó ninguna canción",
        "No pasó nada",
        "No conseguí canciones",
        "Rien n'a joué",
        "Aucune chanson n'a joué",
        "Rien ne s'est passé",
        "Nichts wurde abgespielt",
        "Nichts ist passiert",
        "Keine Lieder wurden abgespielt",
        "Nada tocou",
        "Nenhuma música tocou",
        "Não aconteceu nada",
        "Ничего не воспроизвелось",
        "Ничего не произошло",
        "Ошибка при загрузке",
        "कुछ नहीं चला",
        "முடியவில்லை",
    ],
)
def test_self_admitted_failure_summaries_are_flagged(summary):
    assert done_admits_incomplete(summary) is not None


def test_repeated_link_open_is_skipped_and_the_model_is_told():
    brain, provider, _, _ = make(
        [
            'open "https://www.youtube.com"\n',
            'open "https://www.youtube.com"\n',
            'done "Playing Tamil songs on YouTube"\n',
        ],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Open YouTube and play Tamil songs"))
    assert result.status == "done"
    assert len(provider.calls) == 3
    second = provider.calls[1]["messages"][1].content
    assert "No visible screen change yet after open" in second
    assert STALE_FRAME_NOTE in second
    third = provider.calls[2]["messages"][1].content
    assert "was skipped: you already opened that link" in third
    assert any("(skipped: this link was already opened)" in c for c in brain.confirmed)


def test_duplicate_link_open_in_the_same_reply_is_skipped():
    brain, provider, _, _ = make(
        ['open "https://www.youtube.com"\nopen "https://www.youtube.com/"\ndone "opened"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
    )
    result = asyncio.run(brain.run("Open YouTube"))
    assert result.status == "done"
    assert sum("(skipped: this link was already opened)" in c for c in brain.confirmed) == 1
    assert sum('"https://www.youtube.com"' in c and " (ok" in c for c in brain.confirmed) == 1
    assert len(provider.calls) == 1


def test_open_refusal_hints_and_stop_reasons_cover_link_errors():
    from rashy.server.dispatch import RECOVERY_HINTS, STOP_REASONS, recoverable

    for code in ("open_invalid_url", "open_browser_not_found", "open_browser_requires_web_link"):
        assert recoverable(f"{code}: detail", "background") == RECOVERY_HINTS[code]
        assert recoverable(f"{code}: detail", "drive") is None  # Drive still fails closed
    for code in (
        "open_timeout",
        "open_invalid_url",
        "open_scheme_refused",
        "open_browser_requires_web_link",
        "stale_target",
        "bad_command",
    ):
        assert STOP_REASONS[code]
    assert STOP_REASONS["bad_command"] == "the app refused that command as written"


def test_prompt_guides_search_playback_verification_and_no_element_focus(monkeypatch):
    prompt = system_prompt(platform="macos", app_client=True)
    assert "Never open the same link twice" in prompt
    assert "Search or Go button" in prompt
    assert "verified it on a later screenshot" in prompt
    assert 'say "..." naming the part that failed' in prompt
    assert "open its search URL directly" in prompt
    assert "https://www.youtube.com/results?search_query=..." in prompt
    assert "only write a wait line when the screenshot already shows a loading state" in prompt
    assert NO_ELEMENTS_NOTE in prompt
    assert NO_ELEMENTS_NOTE not in system_prompt(platform="macos", elements=True)
    windows = system_prompt(platform="windows", app_client=True)
    for mac in ("macOS", "cmd+"):
        assert mac not in windows


# ------------------------------------------- Wave 1 harness defects V1/V4/V6


def test_neutral_step_done_and_a_no_change_action_refuse_a_false_done(monkeypatch):
    """V1: Background clicks hit Finder, the frame did not change, and the
    offline local checker answers step_done with its neutral 0.5. A standalone
    `done "Playing..."` after that is not accepted as verified success."""
    script = [
        "click 10 10\n",
        'done "Playing Tamil songs on YouTube"\n',
        'done "Playing Tamil songs on YouTube"\n',
    ]
    assert NEUTRAL_STEP_DONE == 0.5
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="Open YouTube, search for Tamil songs and play the first result",
            max_turns=3,
            initial_frame=True,
            frame_changes=False,
        )
    )
    assert len(planner.calls) == 3
    second = planner.calls[1]["messages"][1].content
    assert "No visible screen change after click 10 10" in second
    third = planner.calls[2]["messages"][1].content
    assert "You wrote done, but your last action showed no visible screen change" in third
    assert "verifier did not confirm the result (p=0.50)" in third
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "unverified"
    assert "showed no visible screen change" in errors[-1]["message"]
    assert "p=0.50; no turns left" in errors[-1]["message"]


def test_background_screenshot_shortcut_is_refused_with_clear_feedback_and_no_false_done(monkeypatch):
    """V4: a screenshot chord never reaches the client in Background mode;
    the planner is told to ask the user to switch to Drive or take it, the
    same-turn done is skipped, and the run stops without a fake done."""
    script = ['press cmd+shift+3\ndone "Screenshot saved to the Desktop"\n']
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="take a screenshot and open it",
            max_turns=3,
        )
    )
    assert flow.lines == []
    assert flow.confirmations == []
    assert len(planner.calls) == 3
    second = planner.calls[1]["messages"][1].content
    assert "screenshot shortcuts do not work" in second
    assert "switch to Drive mode or take the screenshot themselves" in second
    assert "The rest of that turn was skipped" in second
    assert 'done "Screenshot saved to the Desktop" (skipped: an earlier line was refused)' in second
    assert BACKGROUND_SCREENSHOT.format(line="press cmd+shift+3") in second
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "stuck"
    assert "every planned line was refused" in errors[-1]["message"]
    assert final["state"] == "stopped"


def test_standalone_done_after_refused_background_screenshot_is_not_success(monkeypatch):
    """A refused screenshot line on one turn, then a standalone `done` on the
    next, still claims something that did not happen: with nothing visible
    since and a neutral verifier the done guard refuses it and the task ends
    stopped/unverified, never done."""
    script = ["press cmd+shift+3\n", 'done "Screenshot saved to the Desktop"\n']
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="take a screenshot and open it",
            max_turns=2,
            frame_changes=False,
        )
    )
    assert not any(line.startswith("press ") for line in flow.lines)
    assert len(planner.calls) == 2
    second = planner.calls[1]["messages"][1].content
    assert "screenshot shortcuts do not work" in second
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "unverified"
    assert "showed no visible screen change" in errors[-1]["message"]
    assert "could not complete the action" not in errors[-1]["message"]


def test_standalone_done_after_client_refused_background_click_is_not_success(monkeypatch):
    """V1 in Background: the client refuses a coordinate click on the hidden
    app with background_app_hidden; a later standalone done claiming playback
    is refused by the false-done guard even though nothing visibly changed."""
    hidden = (
        "background_app_hidden: the app opened in Background is not visible at that point because another "
        "window is in front; nothing was sent. Use Drive mode or bring the app forward first"
    )
    script = [
        'open "https://www.youtube.com"\n',
        "click 20 20\n",
        'done "Playing Tamil songs on YouTube"\n',
    ]
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="background",
            task="Open YouTube, search for Tamil songs and play the first result",
            max_turns=3,
            frame_changes=False,
            reply=lambda line: dict(ok=False, error=hidden) if line.startswith("click") else None,
        )
    )
    assert [line for line in flow.lines if not line.startswith("done")] == [
        'open "https://www.youtube.com"',
        "click 20 20",
    ]
    second = planner.calls[1]["messages"][1].content
    third = planner.calls[2]["messages"][1].content
    assert "In Background mode a link opens without bringing the browser to the front" in second
    assert "click 20 20 did not run (background_app_hidden)" in third
    assert flow.confirmations == []
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "unverified"
    assert "no visible screen change" in errors[-1]["message"]


@pytest.mark.parametrize(
    "keys",
    ["cmd+shift+3", "cmd+shift+4", "cmd+shift+5", "cmd+ctrl+shift+4", "rightcmd+shift+3"],
)
def test_screenshot_shortcut_detects_macos_chords(keys):
    cmd = parse_line(f"press {keys}", width=100, height=100)
    assert screenshot_shortcut(cmd, "macos")
    assert not screenshot_shortcut(cmd, "windows")


@pytest.mark.parametrize("keys", ["cmd+3", "cmd+shift+6", "cmd+shift+t", "cmd+v", "return"])
def test_ordinary_shortcuts_are_not_screenshot_chords(keys):
    cmd = parse_line(f"press {keys}", width=100, height=100)
    assert not screenshot_shortcut(cmd, "macos")


def test_typing_a_screenshot_chord_as_text_is_not_a_shortcut():
    assert not screenshot_shortcut(parse_line('type "cmd+shift+3"', width=100, height=100), "macos")


@pytest.mark.parametrize(
    ("raw", "cleaned"),
    [
        ("Hey Rashy, open YouTube and play Tamil songs", "open YouTube and play Tamil songs"),
        ("Rashy, open YouTube and play Tamil songs", "open YouTube and play Tamil songs"),
        ("Rashy: open YouTube", "open YouTube"),
        ("hey rashy open YouTube", "open YouTube"),
        ("OK Rashy — open YouTube", "open YouTube"),
        ("open YouTube and play Tamil songs", "open YouTube and play Tamil songs"),
        ("open Rashy's window", "open Rashy's window"),
        ("Rashy's window is open", "Rashy's window is open"),
        ("Rashy is ready", "Rashy is ready"),
        ("Rashy said open notes", "Rashy said open notes"),
        ("Rashy keeps closing Safari", "Rashy keeps closing Safari"),
        ("Rashy close Safari", "close Safari"),
        ("Hey Rashy", "Hey Rashy"),
        ("Rashy,", "Rashy,"),
    ],
)
def test_strip_wake_removes_only_a_leading_wake_phrase(raw, cleaned):
    assert strip_wake(raw) == cleaned


@pytest.mark.parametrize(
    "task",
    [
        "Rashy is ready",
        "Rashy said open notes",
        "Rashy keeps closing Safari",
    ],
)
def test_brain_task_text_keeps_rashy_when_it_is_not_a_wake_phrase(task):
    brain, provider, _, _ = make(
        ['done "ok"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    asyncio.run(brain.run(task))
    assert brain.task == task
    context = provider.calls[0]["messages"][1].content
    assert f"Task: {task}" in context


def test_brain_task_context_has_the_wake_word_stripped():
    brain, provider, _, _ = make(
        ['done "ok"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.95}),
        dry_run=False,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Hey Rashy, open YouTube and play Tamil songs"))
    assert result.status == "done"
    assert brain.task == "open YouTube and play Tamil songs"
    context = provider.calls[0]["messages"][1].content
    assert "Task: open YouTube and play Tamil songs" in context
    assert "Hey Rashy" not in context
