"""The acting playbook: Rashy's operating manual reaches the planner every turn.

Source manual: docs/playbook.md (user-supplied 2026-12-21). The compact encoding
lives in src/rashy/brain/doctrine.py and is composed into system_prompt().
"""

import pytest

from rashy.brain import prompt as prompt_module
from rashy.brain.doctrine import (
    FAILURE_CLASSES,
    FINAL_REPORT_FIELDS,
    ROLES,
    doctrine,
)
from rashy.brain.prompt import DRAW_IN_APP, NO_ELEMENTS_NOTE, system_prompt

# The whole acting prompt (macOS app client, the configuration RASH-51 measured
# at 10,056 chars) must stay under this hard cap until RASH-50 trims further.
PROMPT_HARD_CAP = 10_000


def _acting(**kw):
    return system_prompt(platform=kw.pop("platform", "macos"), app_client=True, **kw)


# --------------------------------------------------------------- module data


def test_playbook_constants_match_the_manual():
    assert FAILURE_CLASSES == (
        "WRONG_TARGET",
        "STALE_SCREENSHOT",
        "SCALE_MISMATCH",
        "FOCUS_LOST",
        "NOT_LOADED",
        "WRONG_RECIPIENT",
        "AMBIGUOUS_INPUT",
        "POPUP_BLOCKED",
        "LOOP",
    )
    assert ROLES == ("LAUNCHER", "LOCATOR", "NAVIGATOR", "MEDIA", "MESSENGER", "MAILER", "SOCIAL", "VERIFIER")
    assert FINAL_REPORT_FIELDS == ("RESULT", "STEPS", "EVIDENCE", "UNVERIFIED / ISSUES")


def test_doctrine_is_composed_into_the_acting_prompt():
    mac_app = _acting()
    block = doctrine("macos", app_client=True)
    assert block in mac_app
    assert len(block) < 7_500
    assert doctrine("macos", app_client=True) != doctrine("macos", app_client=False)
    # The acting doctrine is not teaching material (Guide mode never acts).
    assert "VISION LOCATE" not in system_prompt(guide=True, platform="macos")
    assert 'open "Name"' not in system_prompt(guide=True, platform="macos")
    # Optional sections still carry the doctrine.
    for prompt in (
        system_prompt("norm1000", platform="macos", elements=True),
        _acting(draw=False),
        _acting(open_browser=True, draw_visible=True),
        system_prompt(platform="macos", language="hi"),
    ):
        assert "VISION LOCATE" in prompt and "Final report:" in prompt


# -------------------------------------------------------------------- prompt


def test_prompt_size_stays_under_the_hard_cap():
    for label, prompt in (
        ("macos app client", _acting()),
        ("macos terminal", system_prompt(platform="macos")),
        ("windows", system_prompt(platform="windows")),
        ("windows app client", _acting(platform="windows")),
        ("linux", system_prompt(platform="linux")),
    ):
        assert len(prompt) <= PROMPT_HARD_CAP, f"{label}: {len(prompt)} chars"


def test_role_and_action_ladder():
    prompt = _acting()
    assert "Never click blindly; deterministic, verify evidence." in prompt
    rungs = ("DIRECT", "SCRIPTING", "KEYBOARD", "ACCESSIBILITY TREE", "VISION LOCATE", "RAW COORDINATES")
    indexes = [prompt.index(f"{i + 1} {rung}") for i, rung in enumerate(rungs)]
    assert indexes == sorted(indexes)
    assert "AppleScript/JXA/Shortcuts" in prompt and "n/a" in prompt
    assert "Fails twice -> down a rung; never repeat a failing action a 3rd time." in prompt
    assert "inspect zoom -> centre" in prompt


def test_universal_action_loop():
    prompt = _acting()
    steps = ("OBSERVE", "TARGET", "PRECONDITION", "ACT once", "SETTLE", "VERIFY", "LOG")
    indexes = [prompt.index(step) for step in steps]
    assert indexes == sorted(indexes)
    for needle in (
        "fresh screenshot (never stale)",
        "frontmost/focused/not animating",
        "no blind sleep proof",
        "Never chain 2 unverified actions.",
        "speed matters",
    ):
        assert needle in prompt, needle


def test_click_accuracy_rules():
    prompt = _acting()
    for needle in (
        "scale px<->pt = shot_px/display_pt",
        "re-check on display change",
        "box centre, never edge/off-screen",
        "inspect zoom 2-3x small/crowded",
        "focus app first",
        "no click during spinners/transitions",
        "scroll into view + re-locate",
        "re-observe after window/display moves",
        'after-click proof: screen changed ("I clicked" not success)',
        "wrong click -> undo (Escape/back), re-observe",
        "retry 1 re-locate+re-click, 2 switch rung, 3 forbidden -> stop, say failed+evidence.",
    ):
        assert needle in prompt, needle
    # The client posts move, down and up back to back (EventPlan): no hover pause.
    assert "move-then-click" not in prompt


def test_app_launching_order_and_verification():
    prompt = _acting()
    for needle in (
        'open "Name" opens/switches app/folder',
        "never Spotlight (cmd+space)/cmd+tab",
        "running -> front; no window -> cmd+n",
        "verify top result",
        "Dock AX title via element line",
        "Dock pixel click last resort",
        "Open = frontmost + visible window + matching title/content.",
        "first-run/permission prompts",
        "credentials/payments/permissions -> stop & ask",
    ):
        assert needle in prompt, needle
    # Launch order: open "Name" -> Spotlight (terminal runner) -> Dock AX -> Dock pixel.
    ordered = (
        'Order: 1 open "Name"',
        "Spotlight cmd+space",
        "Dock AX title via element line",
        "Dock pixel click last resort",
    )
    positions = [prompt.index(part) for part in ordered]
    assert positions == sorted(positions)
    terminal = system_prompt(platform="macos")
    assert 'open "Name"' not in terminal
    assert "1 Spotlight cmd+space" in terminal


def test_media_keyboard_rules():
    prompt = _acting()
    for needle in (
        "Media keys: player focused (not search/comment/address; never type k in a search box)",
        "k play/pause",
        "j/l ±10s",
        "Left/Right ±5s",
        "0-9 jump N0%",
        "Home/End",
        ", . frame step",
        "Shift+,. speed",
        "f fullscreen",
        "m mute",
        "c captions",
        "URL &t=<seconds>s, no scrub",
        "Verify play/pause icon/timestamp/progress.",
        "visible Skip only, confirmed",
        "play/pause, next, previous via app shortcuts/controls",
        "read title+artist, first match only if right; ambiguous -> ask",
    ):
        assert needle in prompt, needle


def test_messaging_rules_and_deep_links():
    prompt = _acting()
    for needle in (
        "recipient exact; ambiguous -> ask, never closest",
        "https://wa.me/<number>?text=<urlencoded>",
        "whatsapp://send?phone=<number>",
        "imessage://<number|email>",
        "sms:<number>",
        "tg://resolve?domain=<username>",
        "Verify header; mismatch -> back out, no typing.",
        "Composer (not search bar)",
        "paste long/non-ASCII",
        "screenshot exact text (no truncation/autocorrect/dupe)",
        "Send only when explicitly asked",
        '"draft"/"write" -> stop, show draft',
        "Confirm sent/delivered bubble.",
        "In-chat message: search/link, scroll, confirm text.",
    ):
        assert needle in prompt, needle


def test_email_rules():
    prompt = _acting()
    for needle in (
        'open "mailto:addr?subject=...&body=..." (URL-encoded draft, never sends)',
        "Verify To, Cc, Subject, Body; address char by char, never guess.",
        "Clear subject/greeting/body/sign-off; user's tone; no invented facts/dates.",
        "Send only if explicit; else leave verified draft & say so.",
        "After send verify in Sent or compose closed.",
    ):
        assert needle in prompt, needle


def test_browser_and_search_url_rules():
    prompt = _acting()
    for needle in (
        "by URL, not clicks: cmd+l, paste full URL, return.",
        "Normalize: https://, encode query, strip tracking.",
        "YouTube https://www.youtube.com/results?search_query=<q>",
        "Google https://www.google.com/search?q=<q>",
        "Verify title+URL; redirect/login/consent/CAPTCHA -> handle or escalate.",
        "Wait for load before clicking.",
        "Feeds: measured scroll steps, re-observe, stop, cap.",
    ):
        assert needle in prompt, needle


def test_social_and_post_navigation_rules():
    prompt = _acting()
    for needle in (
        "https://x.com/<user>/status/<id>",
        "profile https://x.com/<user>",
        "https://x.com/search?q=<urlencoded>&f=live (confirm author/text)",
        "https://www.youtube.com/watch?v=<id> &t=<seconds>s",
        "Instagram/LinkedIn/Reddit: canonical URL or site search",
        "verify author/text/date before like/reply/repost",
        "Engaging public/hard-to-undo: verify identity, confirm first.",
    ):
        assert needle in prompt, needle


def test_delegation_roles_and_verifier():
    prompt = _acting()
    for role in ROLES:
        assert role in prompt, role
    for needle in (
        "Delegation (no subagents)",
        "LOCATOR screenshot+target -> box centre+confidence, never clicks",
        "VERIFIER fresh PASS/FAIL+evidence on new screenshot",
        "= Rashy's step_done",
        "actor never approves own result",
        "re-check high stakes",
        "GOAL, EXPECTED OUTCOME, INPUTS, LIMITS (max 8 actions, max 2 retries/step), BLOCKED+reason.",
        "Return ACTIONS (rung), EVIDENCE, STATUS, UNVERIFIED.",
    ):
        assert needle in prompt, needle


def test_failure_handling_caps_and_cause_classes():
    prompt = _acting()
    for needle in (
        "LOOP GUARD: same action + same target twice in a row = loop -> change method (down a rung) or escalate.",
        "HARD CAPS: max 8 actions/sub-task, max 2 retries/step -> stop, report; never spin.",
        "Popups/dialogs: handle if safe & dismissible",
        "credentials/payments/permissions -> stop & ask",
        "never type passwords/codes/payment unprompted",
        "Capture failures (note): task/app/rung/expected vs actual/cause class",
        'Playbooks: remember app+method that worked (note "app: method OK"), try first.',
    ):
        assert needle in prompt, needle
    for cause in FAILURE_CLASSES:
        assert cause in prompt, cause
    assert prompt.index("WRONG_TARGET") < prompt.index("LOOP.")


def test_safety_gates_and_explicit_send_rule():
    prompt = _acting()
    for needle in (
        "confirm before money, deleting, public post when not asked, unverified recipient, or unrecoverable acts.",
        "Explicitly requested message/email send needs no extra confirmation, "
        "but recipient + content verification is mandatory.",
        "Never send, delete, buy, post or submit anything the user did not clearly ask for.",
    ):
        assert needle in prompt, needle


def test_final_report_format_is_requested_in_done():
    prompt = _acting()
    assert '- Final report: done "RESULT:' in prompt
    report = prompt[prompt.index("- Final report:") :]
    positions = [report.index(field) for field in FINAL_REPORT_FIELDS]
    assert positions == sorted(positions)
    for needle in (
        "RESULT: <one line>",
        "STEPS: <actions+rung>",
        "title/header/timestamp/sent indicator",
        "unconfirmed",
    ):
        assert needle in prompt, needle


def test_platform_variant_uses_only_available_commands_and_keys():
    for platform in ("windows", "linux"):
        prompt = system_prompt(platform=platform)
        for need in (
            "Ladder: 1 DIRECT",
            "VISION LOCATE",
            "press win",
            "taskbar AX title via element line",
            "ctrl+l",
            "some ctrl+return",
            "Final report",
        ):
            assert need in prompt, (platform, need)
        for banned in ("Spotlight", "macOS", "cmd+", "Dock"):
            assert banned not in prompt, (platform, banned)
    # The prompt only names verbs and keys that exist in the command grammar.
    mac = _acting()
    for command in (
        'open "Name"',
        'type "text"',
        "press KEY[+KEY]",
        "click X Y",
        "scroll X Y DX DY",
        'say "reply"',
        'note "text"',
        'done "summary"',
        "wait MS",
        "inspect X Y W H",
    ):
        assert command in mac, command
    assert "osascript" not in mac.lower() and "open -a" not in mac


def test_existing_guidance_is_preserved_alongside_the_doctrine():
    prompt = _acting()
    for needle in (
        "To type text for the user",
        "Never type into empty space or guess where the cursor is",
        "If no text box is visible to type into",
        "never translated, reworded, summarised or answered",
        "Tamil, Hindi",
        "split longer text into several type lines",
        "press return, then type the next line",
        'escape a backslash as \\\\ and a double quote as \\"',
        "on the next turn type the query",
        "suggestions dropdown means the box is focused",
        "submit it with press return or a click on the visible Search or Go button",
        "Do not ask the user to click the box or type the query for you",
        "that is normal, not a failure",
        "Never open the same link twice",
        "verified it on a later screenshot",
        'say "..." naming the part that failed',
        "Never write done for a screenshot without pressing a screenshot chord first",
        "If a screenshot chord is refused or fails, report that refusal honestly",
        "In Background mode screenshot chords are refused",
        "Never reply that you cannot draw.",
        "at most 6 strokes and 40 move points in one stroke",
        "Never send, delete, buy, post or submit",
    ):
        assert needle in prompt, needle
    assert NO_ELEMENTS_NOTE in prompt
    assert DRAW_IN_APP in prompt
    assert prompt_module.SYSTEM_PROMPT == system_prompt()


@pytest.mark.parametrize("platform", ["macos", "windows", "linux"])
def test_playbook_reaches_every_platform_prompt(platform):
    prompt = system_prompt(platform=platform)
    for needle in (
        "OBSERVE fresh screenshot",
        "RAW COORDINATES",
        "https://www.youtube.com/results?search_query=<q>",
        "https://x.com/<user>/status/<id>",
        "VERIFIER fresh PASS/FAIL+evidence",
        "WRONG_TARGET, STALE_SCREENSHOT",
        "Final report:",
        "Explicitly requested message/email send needs no extra confirmation",
    ):
        assert needle in prompt, (platform, needle)
