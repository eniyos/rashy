"""Wave 6 live-QA pass 3 planner findings (D2 and D3).

D2: in Drive mode "take a screenshot" got a standalone `done "The screenshot
is already visible above."` with zero actions on a fresh task; the offline
local checker answers step_done with its neutral 0.5, so nothing refused the
claim. No chord was pressed and nothing was captured.

D3: "open YouTube in Brave and search for Tamil songs" opened YouTube and
clicked the search box (suggestions dropdown open), then stopped with a
say-only handover asking the user to click and search. The nudge lets the
planner take the step it handed back once; a repeated handover still ends
asked (needs_input).
"""

from __future__ import annotations

import asyncio

import pytest

from rashy.brain.loop import (
    BACKGROUND_SCREENSHOT,
    NEEDS_YOU_SELF,
    NO_ACTION_DONE,
    asks_user_to_act,
    done_claims_action,
    done_claims_screenshot,
)
from rashy.brain.prompt import BACKGROUND_HINT, NO_ELEMENTS_NOTE, system_prompt
from rashy.decide.fake import FakeDecider
from rashy.server import dispatch as dispatch_mod

from brain_host import as_brain_host
from test_brain import make
from test_planner_playback import session_flow


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


D2_SUMMARY = "The screenshot is already visible above."
D3_SAY = (
    "The YouTube search box is open, but I can't confirm it received the query. "
    'Please click it and search for "Tamil songs".'
)
NEUTRAL = FakeDecider({"risk": 0, "step_done": 0.5})


# ------------------------------------------------------------------- D2 prompt


def test_prompt_gives_drive_screenshot_guidance_and_background_refusal():
    prompt = system_prompt(platform="macos", app_client=True)
    for needle in (
        "press cmd+shift+3",
        "cmd+shift+4",
        "cmd+shift+5",
        "clipboard",
        "configured save folder",
        "~/Documents",
        "~/Desktop",
        "Never write done for a screenshot without pressing a screenshot chord first",
        "If a screenshot chord is refused or fails, report that refusal honestly",
        "In Background mode screenshot chords are refused",
    ):
        assert needle in prompt, needle
    assert "screenshot" in BACKGROUND_HINT and "Drive mode" in BACKGROUND_HINT
    assert "never write done claiming a screenshot" in BACKGROUND_HINT
    windows = system_prompt(platform="windows", app_client=True)
    assert "cmd+shift+3" not in windows
    assert "Never write done for a screenshot" in windows


# ------------------------------------------------------------ D2 planner loop


def test_actionless_screenshot_done_is_refused_and_ends_unverified():
    brain, provider, backend, _ = make(
        [f'done "{D2_SUMMARY}"\n', f'done "{D2_SUMMARY}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=2,
    )
    result = asyncio.run(brain.run("take a screenshot"))
    assert result.status == "unverified"
    assert result.summary == D2_SUMMARY
    assert result.verified_p == 0.5
    assert "no action was run" in result.error
    assert "p=0.50; no turns left" in result.error
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert "You wrote done, but you have not run any action yet" in told
    assert "cmd+shift+3" in told
    assert backend.posted == []


def test_actionless_screenshot_done_is_refused_on_the_last_turn():
    brain, provider, backend, _ = make(
        [f'done "{D2_SUMMARY}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("take a screenshot"))
    assert result.status == "unverified"
    assert "no action was run in the task" in result.error
    assert "no turns left" in result.error
    assert result.summary == D2_SUMMARY
    assert len(provider.calls) == 1 and backend.posted == []


def test_actionless_screenshot_done_is_refused_then_the_chord_completes_it():
    brain, provider, backend, _ = make(
        [
            f'done "{D2_SUMMARY}"\n',
            'press cmd+shift+3\ndone "Screenshot taken; it went to the clipboard or the save folder."\n',
        ],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=2,
    )
    result = asyncio.run(brain.run("take a screenshot"))
    assert result.status == "done"
    assert result.summary == "Screenshot taken; it went to the clipboard or the save folder."
    assert result.verified_p == 0.5
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert NO_ACTION_DONE.format(p="0.50") in told
    commands = [t.command for t in result.timings]
    assert "press cmd+shift+3" in commands
    assert any(e.kind == "key_down" and e.key == "3" for e in backend.posted)


def test_actionless_screenshot_done_in_drive_flow_never_ends_completed(monkeypatch):
    script = [f'done "{D2_SUMMARY}"\n', f'done "{D2_SUMMARY}"\n']
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="drive",
            # A multi-step screenshot request stays with the planner; the bare
            # "take a screenshot" is handled by the instant chord (test_screenshot_planner.py).
            task="take a screenshot and open it",
            max_turns=2,
            initial_frame=True,
        )
    )
    assert len(planner.calls) == 2
    assert "You wrote done, but you have not run any action yet" in planner.calls[1]["messages"][1].content
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["code"] == "unverified"
    assert "no action was run" in errors[-1]["message"]
    assert "Task ended without verification:" in errors[-1]["message"]
    # no chord or action line reached the client; only the done display line
    assert all(line.startswith("done ") for line in flow.lines)


def test_actionless_screenshot_done_in_drive_flow_recovers_with_the_chord(monkeypatch):
    script = [
        f'done "{D2_SUMMARY}"\n',
        'press cmd+shift+3\ndone "Screenshot taken; it went to the clipboard or the save folder."\n',
    ]
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="drive",
            task="take a screenshot and open it",
            max_turns=2,
            initial_frame=True,
        )
    )
    assert len(planner.calls) == 2
    assert "You wrote done, but you have not run any action yet" in planner.calls[1]["messages"][1].content
    assert "press cmd+shift+3" in flow.lines
    assert final["state"] == "done"
    assert flow.of("error") == []


def test_confident_verifier_still_allows_a_no_action_done():
    brain, provider, _, _ = make(
        [f'done "{D2_SUMMARY}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.6}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("check the screenshot state"))
    assert result.status == "done" and result.verified_p == 0.6
    assert len(provider.calls) == 1


def test_no_action_done_after_an_answer_card_is_still_allowed():
    """A pure question in the planner is answered with an `answer` card; the
    neutral offline checker must not turn that legitimate done into a refusal."""
    brain, provider, _, _ = make(
        ['answer "The Save button saves the current file."\ndone "Answered the question."\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("what does the Save button do?"))
    assert result.status == "done"
    assert result.summary == "Answered the question."
    assert result.verified_p == 0.5
    assert len(provider.calls) == 1


@pytest.mark.parametrize("summary", ["ok", "new", "x", "The answer is 42", "Paris"])
def test_bare_or_pure_answer_no_action_done_without_an_action_claim_stays_allowed(summary):
    brain, provider, _, _ = make(
        [f'done "{summary}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("tell me"))
    assert result.status == "done" and result.summary == summary
    assert len(provider.calls) == 1


@pytest.mark.parametrize(
    ("summary", "shot"),
    [
        (D2_SUMMARY, True),
        ("Screenshot saved to the Desktop", True),
        ("Took a screenshot and copied it to the clipboard", True),
        ("Captured the screen for you", True),
        ("Captura de pantalla guardada", True),
        ("Opened Notes", False),
        ('Searched YouTube for "Tamil songs"', False),
        ("Playing Tamil songs on YouTube", False),
        ("Notes is open", False),
    ],
)
def test_action_and_screenshot_claims_are_recognized(summary, shot):
    assert done_claims_action(summary)
    assert done_claims_screenshot(summary) is shot


def test_background_direct_screenshot_claim_done_without_action_is_refused():
    brain, provider, _, _ = make(
        [f'done "{D2_SUMMARY}"\n', 'done "Screenshot taken"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        background=True,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=2,
    )
    result = asyncio.run(brain.run("take a screenshot"))
    assert result.status == "unverified"
    assert result.summary == "Screenshot taken"
    assert "no action was run" in result.error
    assert len(provider.calls) == 2
    assert NO_ACTION_DONE.format(p="0.50") in provider.calls[1]["messages"][1].content


def test_background_non_screenshot_summary_keeps_its_existing_done_behavior():
    brain, provider, _, _ = make(
        ['done "Opened 2048game.com; the score is 116"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        background=True,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=1,
    )
    result = asyncio.run(brain.run("play 2048 until the score passes 100"))
    assert result.status == "done"
    assert len(provider.calls) == 1


@pytest.mark.parametrize(
    "summary",
    ["ok", "new", "The answer is 42", "Paris", "I found the settings", "It is the blue button"],
)
def test_bare_acknowledgements_and_pure_answers_are_not_action_claims(summary):
    assert not done_claims_action(summary)


# ------------------------------------------------------------- D3 prompt/help


def test_prompt_tells_the_planner_to_finish_a_search_after_clicking_the_box():
    prompt = system_prompt(platform="macos", app_client=True)
    assert "on the next turn type the query" in prompt
    assert "suggestions dropdown means the box is focused" in prompt
    assert "submit it with press return or a click on the visible Search or Go button" in prompt
    assert "Do not ask the user to click the box or type the query for you" in prompt
    assert "Never use say to ask the user to click, type or search something you can locate and do yourself" in (prompt)
    assert "Only use say to ask the user when a step is truly blocked" in prompt
    assert "Do not ask the user to click or type for you" in NO_ELEMENTS_NOTE
    assert "suggestions dropdown means the field" in NO_ELEMENTS_NOTE
    assert "that is normal, not a failure" in prompt


@pytest.mark.parametrize(
    "said",
    [
        D3_SAY,
        "Please click the search box and type the query.",
        "You need to click the first result to open it.",
        "I can't confirm it received the query. Please click it and search.",
        "Please fill in the search field and submit it.",
    ],
)
def test_say_asking_the_user_to_do_a_step_is_recognized(said):
    assert asks_user_to_act(said)


@pytest.mark.parametrize(
    "said",
    [
        "Should I search YouTube or Google?",
        "Which of the two results do you want?",
        "Switch to Drive mode and ask again, or press cmd+shift+3 yourself.",
        "Brave is open behind your window; bring it forward or switch to Drive mode.",
        "I can't take screenshots in Background mode. Switch to Drive mode and ask again, or press it yourself.",
        "Background mode cannot click the hidden page, so I could not play Tamil songs.",
        "I could not confirm the text in the field.",
        "Please switch to Drive mode to continue.",
        "I need your password to sign in.",
        "",
    ],
)
def test_questions_and_platform_handovers_are_not_flagged_as_handbacks(said):
    assert not asks_user_to_act(said)


# ---------------------------------------------------------- D3 planner loop


def test_say_handover_asking_the_user_to_search_is_nudged_once_and_ends_asked():
    brain, provider, _, _ = make(
        [f'say "{D3_SAY}"\n', f'say "{D3_SAY}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=6,
    )
    result = asyncio.run(brain.run("open YouTube in Brave and search for Tamil songs"))
    assert result.status == "asked"
    assert result.summary == D3_SAY
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert NEEDS_YOU_SELF.format(said=D3_SAY[:200]) in told
    assert "type the query" in told and "Search or Go button" in told


def test_question_after_work_still_hands_over_without_a_nudge():
    for said in (
        "Should I search YouTube or Google?",
        "Which of the two results do you want?",
    ):
        brain, provider, _, _ = make(
            [f'say "{said}"\n', 'done "should not run"\n'],
            decider=FakeDecider({"risk": 0, "step_done": 0.5}),
            dry_run=False,
            platform="macos",
            app_response_timeout_s=0.01,
            early_done_threshold=None,
            max_turns=4,
        )
        result = asyncio.run(brain.run("search for news"))
        assert result.status == "asked" and result.summary == said
        assert len(provider.calls) == 1


def test_search_task_continues_after_the_nudged_say_and_completes(monkeypatch):
    script = [
        'open "https://www.youtube.com" in brave\n',
        "click 40 20\n",
        f'say "{D3_SAY}"\n',
        'type "Tamil songs"\nclick 90 20\n',
        'done "Searched YouTube for Tamil songs; results are showing."\n',
    ]
    monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_WAIT_S", 1.0)
    flow, final, planner = asyncio.run(
        session_flow(
            monkeypatch,
            script,
            mode="drive",
            task="open YouTube in Brave, search for Tamil songs and play the first result",
            max_turns=5,
            lag=0.01,
            initial_frame=True,
            focus_after={
                "click 40 20": {"role": "AXSearchField", "title": "Search"},
                "click 90 20": {"role": "AXButton", "title": "Search"},
            },
        )
    )
    assert len(planner.calls) == 5
    nudge = planner.calls[3]["messages"][1].content
    assert NEEDS_YOU_SELF.format(said=D3_SAY[:200]) in nudge
    assert "type the query" in nudge
    assert "Do not stop" in nudge
    assert flow.lines == [
        'open "https://www.youtube.com" in brave',
        "click 40 20",
        f'say "{D3_SAY}"',
        'type "Tamil songs"',
        "click 90 20",
        'done "Searched YouTube for Tamil songs; results are showing."',
    ]
    assert flow.confirmations == []
    assert flow.of("error") == []
    assert final["state"] == "done"
    says = flow.of("say")
    assert says and says[-1]["text"] == D3_SAY


def test_background_screenshot_refusal_then_manual_handover_is_not_nudged():
    """Existing Background screenshot behavior stays intact: the chord is
    refused with Drive guidance, the planner hands it to the user with say,
    and that handover ends the run as asked without a nudge."""
    said = "Screenshot chords do not work in Background mode; switch to Drive mode or take it yourself."
    brain, provider, backend, _ = make(
        ["press cmd+shift+3\n", f'say "{said}"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.5}),
        dry_run=False,
        platform="macos",
        background=True,
        app_response_timeout_s=0.01,
        early_done_threshold=None,
        max_turns=3,
    )
    result = asyncio.run(brain.run("take a screenshot"))
    assert result.status == "asked" and result.summary == said
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert BACKGROUND_SCREENSHOT.format(line="press cmd+shift+3") in told
    assert backend.posted == []
