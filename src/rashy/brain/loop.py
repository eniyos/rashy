"""The planner loop.

Per turn: take the newest frame, build context, stream the model, parse each
complete line and push it onto a dispatch queue while the model keeps
writing. A single dispatcher task runs safety -> executor in order. After the
stream ends, wait for the screen to react, then start the next turn with the
newest frame, held modifiers and confirmed commands.
"""

from __future__ import annotations

import asyncio
import inspect
import json
import re
import sys
import time
from contextlib import nullcontext
from dataclasses import dataclass, field, replace
from typing import Callable, TextIO, Protocol
from urllib.parse import urlsplit, urlunsplit

from ..console import pad, truncate
from ..act.events import HeldState, OSEvent
from ..act.executor import ExecResult, type_refusal
from ..act.focus import FrontApp, bring_to_front
from ..act.mapping import Mapping
from ..clock import ActionTiming, SessionClock
from .. import draw
from ..commands import (
    GUIDE_VERBS,
    MAX_LABEL_CHARS,
    MAX_STROKE_POINTS,
    MAX_STROKES_PER_TURN,
    MUTATING,
    NORM1000,
    Command,
    LineParser,
    Rejected,
    coordinate_space,
    element_name,
    element_describe,
    parse_line,
    quote,
)
from ..decide import base as dq
from ..decide.base import Decider
from ..open_links import SCHEME
from ..providers.base import Message, Provider, ProviderError, blip_delay, next_step, unreadable_reply
from ..redact import error_text
from ..safety.gate import (
    AX_FOCUS_FAILED,
    CHORD_MODIFIERS,
    FOCUS_KEYS,
    MODIFIER_KEYS,
    SafetyGate,
    Verdict,
    leaves_field_at,
)
from ..safety.acting import acting
from ..safety.killswitch import KillSwitch
from ..safety.send_policy import SendContext, parse_send_intent, snapshot_elements
from ..tasks import TaskStore
from ..telemetry import Telemetry
from ..types import Frame
from ..platforms import resolve_platform
from .failures import FailureStore, classify_cause, scrub
from .playbooks import PlaybookStore
from .prompt import (
    build_context,
    named_site_url,
    named_target,
    named_target_matches,
    plain_note,
    strip_wake,
    system_prompt,
    target_display,
)
from .report import STEP_VERBS, action_label, build_report, format_report, rung_of
from .stream_guard import StreamGuard

DEICTIC = re.compile(r"\b(this|that|these|those|here|there|it)\b", re.I)
# How long a run or batch that ends on an error, a cancel or a closed
# connection waits for the move back and release that let go of the mouse.
LET_GO_TIMEOUT_S = 3.0
# The CLI input monitor's interrupt for a key the user pressed. While a
# terminal confirmation is open it is the user's answer, not a takeover.
# The Return (or keypad Enter) that closed the prompt can reach the monitor's
# callback a little late: for ANSWER_GRACE_S after the prompt closes only
# those keys are still the answer; any other key is a takeover.
ANSWER_KEY = "user key_down"
ANSWER_GRACE_S = 0.1
RETURN_KEYCODES = frozenset({0x0D}) if sys.platform == "win32" else frozenset({36, 76})
# The sink saw a stop after its last await before posting the line: the
# line was never sent (server/dispatch.py WireSink.execute).
STOPPED_BEFORE_SEND = "stopped_before_send"
# A keyboard line after a terminal confirmation whose target app could not be
# brought back to the front (issue #236): refused, nothing typed.
TARGET_NOT_IN_FRONT = "target app is not in front; nothing was typed"
# After an approved click while a refocus is due: how long to wait for the
# app it brings forward to read back as frontmost (_retarget).
RETARGET_WAIT_S = 0.5
# Apps a pending click is never typed into, without asking (lower case):
# password, authorization and Touch ID sheets, Gatekeeper and other system
# dialogs, notification alerts. CoreServicesUIAgent's real id is
# com.apple.coreservices.uiagent; both spellings are listed.
ADOPT_NEVER = frozenset(
    {
        "com.apple.securityagent",
        "com.apple.coreservicesuiagent",
        "com.apple.coreservices.uiagent",
        "com.apple.usernotificationcenter",
        "com.apple.localauthentication.uiagent",
    }
)
RETARGET_POLL_S = 0.05
# Turns in a row whose every line was refused before a run stops as stuck
# (public #1226): a refused line never reaches the client, so the screen
# cannot change and more turns only repeat the refusal.
REFUSED_TURNS_LIMIT = 3
REFUSED_STUCK = "every line was refused"
# Client refusals that server/dispatch.py recovers from with its own
# MAX_RECOVERIES budget and specific stop reason. They are not counted toward
# the retry ladder's identical-action block: the dispatch layer already gives
# the planner the refusal's recovery hint and stops on the third refusal.
CLIENT_REFUSAL_CODES = frozenset(
    {
        "no_target_app",
        "open_not_found",
        "off_target_app",
        "open_invalid_url",
        "open_browser_not_found",
        "open_browser_requires_web_link",
        "element_disabled",
        "off_target_element",
        "background_focus",
        "background_pointer",
        "background_app_hidden",
        "type_unverified",
    }
)
# Told after an app opened in Background mode (the client said `open: app`).
BACKGROUND_OPENED = (
    "{line} ran. In Background mode the app opens but stays behind the window in front, so the screenshot "
    "may still show another app in front: that is expected. Keys and typing now go to it. Do not open it "
    "again to bring it forward. Coordinate clicks, double-clicks, scrolls, drags and mouse holds on another app "
    "are refused (background_app_hidden) because the pointer would hit the front window: use element lines "
    "(click #N on a control, type #N in a field) when they are listed, or ask the user with say to bring the app "
    "forward or switch to Drive mode. Carry on with the task, or write done if opening it was the task."
)
# Told after a link opened in Background mode: the browser stays behind the
# front window too, so the next screenshot may not show the page. Kept apart
# from BACKGROUND_OPENED because no key target is promised for a folder, and a
# URL in a target-app capture may already be visible.
BACKGROUND_OPENED_LINK = (
    "{line} ran. In Background mode a link opens without bringing the browser to the front, so the "
    "screenshot may still show the app in front of it: that is expected. Do not open the link again; "
    "if the page is not visible, wait and look. Coordinate clicks, scrolls and drags on another app are "
    "refused (background_app_hidden): use element lines (click #N, type #N) when they are listed, or use say "
    "to ask the user to bring the browser forward or switch to Drive mode when you need to see or click the page."
)
# A repeated `open` of the same link this soon after it ran is skipped: the
# model reopened YouTube twice when the first page was still loading.
DUPLICATE_OPEN_TURNS = 2
# The offline LocalDecider answers every step_done with this neutral value.
NEUTRAL_STEP_DONE = 0.5
# Refused in Background mode: screenshots need the system chord, which is
# only posted in Drive mode.
BACKGROUND_SCREENSHOT = (
    "{line} refused: in Background mode keys go only to the shared app, so screenshot shortcuts do not "
    "work. Ask the user with say to switch to Drive mode or take the screenshot themselves; do not try the "
    "shortcut again. The rest of that turn was skipped."
)
# What an instant screenshot request says when the chord is refused: the
# instant lane surfaces the timing's error as "“<task>” did not run: <why>".
SCREENSHOT_NEEDS_DRIVE = "{mode} mode cannot take screenshots; switch to Drive mode or take the screenshot yourself"
# Told when a done claims success before any action has run and the verifier is
# neutral (the offline local checker answers 0.5): nothing was done or shown to
# verify, so the claim is refused and the planner is asked to act instead.
NO_ACTION_DONE = (
    "You wrote done, but you have not run any action yet and the verifier did not confirm the result "
    "(p={p}). Do not claim a result you did not produce: run the commands the task needs (for a screenshot "
    "on a Mac, press cmd+shift+3 or cmd+shift+4), then check the result; if the task was only a question, "
    'show the answer with answer "..." and then done, or use say "..." to tell the user what remains.'
)
# Told when a say-only turn hands a basic step back to the user ("Please click
# it and search for ...") instead of doing it. The planner gets one more turn
# to act; a repeated handover still ends as asked (needs_input).
NEEDS_YOU_SELF = (
    'You used say to ask the user to do a step you can do yourself: "{said}". Do not stop for that: do the '
    "step now. After clicking a search box, type the query on the next turn, then press return or click the "
    "visible Search or Go button, and look at the next screenshot to confirm the results loaded. Only ask "
    "the user when a step is truly blocked (a control is not on screen, a confirmation was declined, or you "
    "need information only the user has): say what blocked you."
)
# Told with the next screenshot when no frame has arrived since the last
# action: the planner must not plan as if the screen already shows its effect.
STALE_FRAME_NOTE = (
    "The screenshot was captured before your last action and may not show its effect yet. Look at what "
    "changed; wait and look again before repeating the action."
)
# Why the app cannot send screen frames (client.state frames_unavailable), in
# words the user can act on. Unknown codes still name the app's reason.
CAPTURE_ISSUE_TEXT = {
    "screen_locked": "Your Mac's screen is locked. Unlock your Mac and try again.",
    "display_asleep": "Your Mac's display is asleep. Wake it and try again.",
    "no_display": "No display is available to capture. Connect a display and try again.",
    "screen_recording": (
        "Rashy needs Screen Recording to act. Open System Settings > Privacy & Security > "
        "Screen & System Audio Recording, turn on Rashy, then try again."
    ),
    "frames_missing": (
        "Rashy isn't receiving screen frames from the app. If your Mac is locked or asleep, unlock it and wake the "
        "display and try again; otherwise reconnect Rashy."
    ),
    "capture_start_failed": (
        "Rashy couldn't start capturing the screen. Unlock or wake your Mac and try again; if it still fails, "
        "reconnect Rashy."
    ),
}
# Kept for clients that report no reason and for a CLI brain without a client:
# never asserts a missing permission the brain cannot see.
NO_FRAMES_ERROR = (
    "no screen frame yet — is the screen locked or asleep? Unlock or wake your Mac and try again; if it still "
    "fails, reconnect Rashy."
)


def capture_issue_text(reason):
    """What the app's frames_unavailable reason means for the user, or None."""
    if not reason:
        return None
    return (
        CAPTURE_ISSUE_TEXT.get(reason) or f"The app cannot send screen frames ({reason}); check the Mac and try again."
    )


def no_frames_error(reason=None):
    """The planner's no-frame error, naming the client's reason when it gave one."""
    return capture_issue_text(reason) or NO_FRAMES_ERROR


# Summary language that admits the requested outcome did not happen. A done
# with such a summary is not success even when the verifier cannot see pixels
# (the offline local checker answers every step_done with 0.5).
#
# Words inside quotes are a name, title or typed content ("Opened the 'Failed
# login attempts' page", "Typed 'error' into the search box"), not the model's
# own admission. Contraction apostrophes ("hasn't", "couldn't") are not quote
# delimiters.
_QUOTED_TEXT = re.compile(r'"[^"]*"|“[^”]*”|(?<![\w])\'[^\']*\'(?![\w])|(?<![\w])‘[^’]*’(?![\w])')
_INCOMPLETE_EN = re.compile(
    r"(?:"
    # Explicit inability or non-completion of an action
    r"\b(?:couldn't|could not|cannot|can't|wasn't able|was not able|unable to|not able to|failed to)\b"
    r"|\b(?:didn't|did not|doesn't|does not|hasn't|has not|haven't|have not|hadn't|had not|wasn't|was not|"
    r"weren't|were not|isn't|is not|aren't|are not|won't|will not)\s+(?:actually\s+|really\s+|even\s+)?"
    r"(?:work|load|open|start|play|finish|complete|appear|respond|launch|run|succeed|find|show|submit|send|happen)"
    r"(?:ed|ing)?\b"
    r"|\b(?:not|never)\s+(?:actually\s+|really\s+)?(?:loaded|opened|started|played|finished|completed|done|visible|"
    r"playing|found|working|appeared|happened)\b"
    r"|\bstill\s+(?:loading|opening|starting|buffering|waiting)\b"
    r"|\b(?:has|have|had)n't\s+(?:loaded|opened|started|played|finished|appeared)\b"
    r"|\b(?:is|are|was|were)\s+(?:not\s+yet|still\s+loading|buffering)\b"
    r"|\bpage\s+(?:hasn't|has not|didn't|did not|isn't|is not)\b"
    r"|\b(?:unfinished|incomplete|incompletely|partially|partly|unsuccessful|impossible)\b"
    r"|\bnot\s+(?:complete|finished|done|working)\b"
    r"|\b(?:is|are|was|were|got)\s+blocked\b"
    r"|\bno luck\b|\bnot found\b|\btry again\b|\bstill need\b|\bsorry\b|\bunfortunately\b|\bunable\b"
    # Failure predicates, not the words as objects or labels ("closed the
    # error dialog", "set the timeout to 30 seconds", "failed login attempts")
    r"|\btimed out\b"
    r"|\b(?:got|had|hit|there\s+(?:was|is))\s+(?:a\s+|an\s+)?timeout\b|\btimeout\s+(?:error|occurred|happened)\b"
    r"|\bfailed\b(?=\s*(?:[.,;:!?]|$|to\b|because\b|since\b|when\b|while\b|and\b|but\b|after\b|again\b|"
    r"loading\b|opening\b|starting\b|playing\b|fetching\b|sending\b|saving\b|downloading\b))"
    r"|\b(?:has|have|had|is|was|were|it|that|this|which|page|load|action|command|attempt|search|open|playback)"
    r"\s+failed\b"
    r"|\bfailure\b(?=\s*(?:[.,;:!?]|$|to\b|when\b|while\b|because\b|since\b|occurred\b|happened\b))"
    r"|\b(?:an?|the)\s+(?:unexpected\s+)?error\s+(?:occurred|happened|appeared|popped|showed|came up)\b"
    r"|\b(?:got|get|getting|hit|saw|see|seeing|encountered|threw|throwing|returned|returns?|shows?|showing|"
    r"displayed|gave|gives|produced|raised|reported)\s+(?:an?\s+|the\s+)?(?:unexpected\s+)?error\b"
    r"|\bthere\s+(?:was|is)\s+(?:an?\s+)?error\b"
    r"|\berror\s*(?::|occurred|happened|loading|opening|starting|playing|when|while)\b"
    r"|^\s*error\b"
    # The requested outcome never happened
    r"|\bnothing\s+(?:is\s+|was\s+|got\s+|has\s+|had\s+)?(?:played|playing|happened|opened|loaded|started|appeared|"
    r"showed|changed|rang)\b"
    r"|\b(?:there\s+(?:was|were|are)\s+|were\s+|are\s+)?no\s+(?:songs?|music|videos?|audio|sound|results?|tabs?|"
    r"windows?|files?|items?|matches?|output|response)\s+(?:played|playing|started|opened|loaded|appeared|showed|"
    r"found|happened|were\s+found|came\s+up|yet)\b"
    r"|\b(?:there\s+(?:was|were|are)\s+|were\s+|are\s+)no\s+(?:songs?|music|videos?|audio|sound|results?|tabs?|"
    r"matches?)\b"
    r"|\b(?:got|get|getting|found|find|received|returned|heard|hear)\s+no\s+(?:songs?|music|videos?|audio|sound|"
    r"results?|response|output)\b"
    r"|\bno\s+results?\s+(?:found|returned|appeared|were\s+found|came\s+back|yet)\b"
    r"|^\s*no\s+results?\b"
    r")",
    re.I,
)
# Common failure wording outside English (the summary follows the user's
# language). Bare nouns ("error", "erreur", "Fehler", "erro", "ошибка") are
# left out on purpose: "closed the error dialog" is a success summary.
_INCOMPLETE_OTHER = re.compile(
    # Spanish
    r"no se pudo|no pude|no carg[oó]|no ha cargado|no se reprodujo|no se escuch[oó]|no son[oó]|no suena|"
    r"no est[aá] sonando|no pas[oó] nada|no ocurri[oó] nada|no consegu[ií]|no obtuve|"
    r"no hubo (?:sonido|m[uú]sica|canciones)|nada (?:se reprodujo|son[oó]|carg[oó])|"
    r"ning[uú]n (?:sonido|tema|canciones)|ninguna canci[oó]n (?:se reprodujo|son[oó])|"
    r"falló\b|algo sali[oó] mal|error al |se produjo un error|hubo un error|dio un error|"
    # French
    r"n'ai pas pu|n'a pas pu|n'a pas charg[ée]|[ée]chou[ée]|"
    r"rien n'a (?:jou[ée]|march[ée]|fonctionn[ée])|aucune (?:chanson|musique) n'a|rien ne s'est pass[ée]|"
    r"pas eu de (?:chanson|musique)|erreur lors|une erreur s'est produite|il y a eu une erreur|"
    # German
    r"konnte nicht|nicht geladen|fehlgeschlagen|"
    r"nichts\s+(?:(?:wurde|ist|hat)\s+)?(?:abgespielt|passiert|gestartet|geladen|ge[oö]ffnet)|"
    r"keine (?:lieder|songs|musik)\s+(?:(?:wurden|sind)\s+)?(?:abgespielt|gefunden|gestartet)|"
    r"keine (?:lieder|songs) bekommen|fehler beim|ein fehler\s+(?:ist\s+)?(?:aufgetreten|passiert)|"
    r"es gab einen fehler|"
    # Portuguese
    r"n[aã]o consegui|n[aã]o carregou|falhou\b|"
    r"nada (?:tocou|aconteceu|carregou)|nenhuma (?:m[uú]sica|can[cç][aã]o) (?:tocou|carregou)|"
    r"n[aã]o aconteceu nada|n[aã]o recebi|erro ao |ocorreu um erro|houve um erro|deu um erro|"
    # Russian
    r"не удалось|не загрузил|не получилось|не сработал|"
    r"ничего не (?:воспроизвелось|играло|произошло|открылось|загрузилось)|"
    r"ни одна песня не|ошибка при |произошла ошибка|"
    # Hindi
    r"नहीं कर सका|लोड नहीं|विफल|कुछ नहीं (?:चला|हुआ)|कोई गाना नहीं|"
    # Tamil
    r"முடியவில்லை|ஏற்றப்படவில்லை|எதுவும் இயக்கப்படவில்லை|பாடல் இயக்கப்படவில்லை",
    re.I,
)


def done_admits_incomplete(summary: str) -> str | None:
    """The phrase in a done summary that says the task did not finish, or None."""
    text = _QUOTED_TEXT.sub(" ", summary or "")
    m = _INCOMPLETE_EN.search(text) or _INCOMPLETE_OTHER.search(text)
    return m.group(0).strip() if m else None


# A say-only turn that asks the user to perform a basic click/type/search step
# the planner can do itself ("Please click it and search for ...") is a
# handover instead of an attempt: nudge the planner once to do it. Real
# questions ("Which result do you want?"), honest platform handovers ("switch
# to Drive mode") and plain status lines do not match.
_ASK_USER_STEP = re.compile(
    r"\bplease\b[^.!?]{0,80}\b(?:click|type|press|tap|enter|search|select|choose|fill|submit|open)\b"
    r"|\byou\s+(?:need\s+to|should|must|can|have\s+to|will\s+need\s+to|'ll\s+need\s+to)\s+"
    r"(?:click|type|press|tap|enter|search|select|fill|submit|open)\b"
    r"|\b(?:can't|cannot|couldn't|could\s+not)\s+confirm\b[^.!?]{0,80}\b(?:click|type|press|search|enter)\b",
    re.I,
)
_PLATFORM_HANDOVER = re.compile(r"\b(?:drive|background|private)\s+mode\b", re.I)


def asks_user_to_act(said: str) -> bool:
    """True when a say-only reply asks the user to do a basic click/type step
    the planner can do itself, instead of posing a question or naming a real
    blocker (missing control, declined confirmation, platform mode)."""
    text = (said or "").strip()
    return bool(text) and not _PLATFORM_HANDOVER.search(text) and bool(_ASK_USER_STEP.search(text))


# A done summary that claims an action was performed or a result exists (a
# screenshot taken/saved/visible, a page opened, something playing). Used only
# when no action has run and the verifier is neutral: a bare "ok"/"new" or a
# pure answer ("The answer is 42") stays allowed; "The screenshot is already
# visible above." with no chord pressed does not.
_SCREENSHOT_CLAIM = re.compile(
    r"\b(?:screenshots?|screen\s?shots?|captura\s+de\s+pantalla|capture\s+d'[ée]cran|bildschirmfoto|"
    r"bildschirmaufnahme|скриншот|स्क्रीनशॉट)\b[^.!?]{0,40}\b(?:saved|copied|taken|captured|created|"
    r"stored|visible|ready|above|clipboard|documents|desktop|folder|guardad[oa]|copiad[oa]|hech[oa]|"
    r"enregistr[ée]e?|copi[ée]e?|gespeichert|aufgenommen)\b"
    r"|\b(?:saved|copied|took|taken|captured|created|made)\b[^.!?]{0,40}\b(?:screenshots?|screen\s?shots?)\b"
    r"|\b(?:saved|copied|captured|took|taken)\b[^.!?]{0,30}\b(?:screen|display|clipboard)\b",
    re.I,
)
_ACTION_CLAIM = re.compile(
    r"\b(?:opened|clicked|typed|pressed|pasted|searched|played|playing|launched|closed|switched|"
    r"scrolled|dragged|selected|submitted|saved|downloaded|installed|wrote|created|deleted|removed|sent|"
    r"posted|uploaded|shared|copied|maximized|minimized|refreshed|navigated|visited|signed|enabled|"
    r"disabled|turned|started|paused|resumed|toggled|zoomed|renamed)\b"
    r"|\b(?:is|are|was|were)\s+(?:now\s+|already\s+)?(?:open|visible|playing|saved|copied|showing|"
    r"in\s+front)\b",
    re.I,
)


def done_claims_screenshot(summary: str) -> bool:
    """True when a done summary claims a screenshot or capture was taken,
    saved, copied or is visible."""
    text = _QUOTED_TEXT.sub(" ", summary or "")
    return bool(_SCREENSHOT_CLAIM.search(text))


def done_claims_action(summary: str) -> bool:
    """True when a done summary says an action happened or its result is on
    screen, as opposed to a bare acknowledgement or a pure answer."""
    text = _QUOTED_TEXT.sub(" ", summary or "")
    return bool(_SCREENSHOT_CLAIM.search(text) or _ACTION_CLAIM.search(text))


def link_key(text: str) -> str | None:
    """Canonical key for a link `open` argument, or None for an app/folder name."""
    t = text.strip()
    if not SCHEME.match(t):
        return None
    try:
        p = urlsplit(t)
        host = p.netloc.lower()
        path = p.path.rstrip("/") or "/"
        return urlunsplit((p.scheme.lower(), host, path, p.query, ""))
    except ValueError:
        return t.casefold()


# Roles that keep keyboard focus once clicked or pressed (Return there
# submits the field's form or does nothing; it presses no button).
# "field" and "combobox": the roles the Rust clients (Windows, Linux) report.
TEXT_ROLES = {"AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "field", "combobox"}


def moves_focus(cmd: Command) -> bool:
    """A line after which keyboard focus may be somewhere else: the client's
    last focus report no longer counts until a newer one arrives."""
    v, a = cmd.verb, cmd.args
    if v in ("el_focus", "el_type", "el_press", "click", "double", "drag", "open", "type"):
        return True
    if v in ("hold", "release"):
        # Any key but a lone modifier: arrows, Escape, letters with a held
        # Cmd (a shortcut may open a window) all may move focus.
        return a.get("key") == "all" or a.get("key") not in MODIFIER_KEYS
    # Every press but plain modifiers: arrows move through a list or a
    # dialog's buttons, Escape closes a sheet, Cmd+N opens a window.
    return v == "press" and not set(a["keys"]) <= MODIFIER_KEYS


# Client refusals that post no input. The line reached the client (so its
# command id is known to it) but nothing was clicked, typed or pressed: focus
# did not move, and an earlier focus report still names the field.
FOCUS_STAYS_PUT = frozenset(
    {
        "stale_target",
        "target_changed",
        "no_frame_mapping",
        "mode_unavailable",
        "no_target_app",
        "off_target_app",
        "off_target_window",
        "off_target_element",
        "element_disabled",
        "background_focus",
        "background_pointer",
        "background_app_hidden",
        "no_post_access",
        "ax_focus_failed",
        "bad_command",
        "denied",
        "draw_paused",
        "draw_secure_field",
        "draw_limit",
    }
)


# Actions that act on whatever app is in front: refused in Drive when the
# user named another app or browser and that one is not in front yet.
TARGET_GUARDED_VERBS = (MUTATING - {"open", "copy"}) | {"release"}


def may_move_focus(cmd: Command, error: str | None, posted: bool) -> bool:
    """True when a focus-moving line may have moved keyboard focus.

    `posted` is False when the line never reached the client (refused here,
    dropped as stale on the brain side, stopped before posting, or cancelled):
    the client can only name command ids it received in a focus report, so
    such a line must not invalidate its last report. A client refusal that
    posts no input (`stale_target`, `background_pointer`, ...) did not move
    focus either. An unknown failure or timeout still counts as moved: the
    input may have reached the OS."""
    if not moves_focus(cmd) or not posted:
        return False
    if error is None:
        return True
    if error == TARGET_NOT_IN_FRONT:
        return False
    return error.split(":", 1)[0].strip() not in FOCUS_STAYS_PUT


def keeps_app(
    cmd: Command, hit: dict | None, focus: dict | None, held: frozenset[str], clicks_keep_app: bool = False
) -> bool:
    """A planned line after which keys surely still go to the same app:
    typing text, a move or scroll onto a known element of this turn's table
    (`hit`: the element under its point), a click or `#N` line on a text
    input when clicks cannot move the keys (`clicks_keep_app`), or a plain
    key (no Cmd, Control or Option) while the planned focus (`focus`) is a
    text input. Anything else may send keys elsewhere: open, a click on a
    button or link or on no known element, a shortcut, a held key or button,
    and a move or scroll over no known element. In Background mode the Mac
    client sends keys to the app last pointed at (`Executor.targetPID`), so a
    scroll over Slack makes that Slack even while Notes stays in front. In
    Drive with Screen capture a click is system-wide: on a part of the text
    area another window covers, it lands on that window and brings it
    forward, and keys follow the app in front."""
    v, a = cmd.verb, cmd.args
    if held & CHORD_MODIFIERS:
        return False
    if v in ("move", "scroll"):
        return "x" not in a or isinstance(hit, dict)
    if v in ("wait", "say", "note", "point", "inspect", "type"):
        return True
    if v in ("click", "double", "el_focus", "el_type", "el_press"):
        el = a.get("element") if v.startswith("el_") else hit
        return clicks_keep_app and isinstance(el, dict) and el.get("role") in TEXT_ROLES
    if v == "press":
        return not set(a["keys"]) & CHORD_MODIFIERS and isinstance(focus, dict) and focus.get("role") in TEXT_ROLES
    return False


def sends_keys(cmd: Command) -> bool:
    """A line whose input goes to the app with keyboard focus: type, press
    (key combos included), `type #N`, `press #N` and holding a key. A release
    is left out: letting go must always work."""
    if cmd.verb in ("type", "press", "el_type", "el_press"):
        return True
    return cmd.verb == "hold" and cmd.args.get("key") != "mouse"


@dataclass
class BrainConfig:
    max_turns: int = 6
    max_seconds: float = 120.0
    max_tokens: int = 600
    frames_per_turn: int = 1
    app_response_timeout_s: float = 1.5
    dry_run: bool = True
    verify_done: bool = True
    done_threshold: float = 0.5  # step_done below this: keep going, or report unverified
    # After a turn that acted but did not say done, ask step_done about the
    # whole task while the next planner turn starts; at or above this the task
    # ends verified and that turn's commands never run. None disables it.
    early_done_threshold: float | None = 0.8
    replan_check: bool | None = None  # default: on in live mode only
    replan_min_area: float = 0.02  # changes smaller than this share of the frame never trigger needs_replan
    show_events: bool = True
    # How the planner writes X Y: "auto" (the provider's convention), "pixels"
    # or "norm1000" (a 0-1000 grid, converted to the frame's pixels).
    coordinate_space: str = "auto"
    # The user's spoken language (ISO 639-1, "" = not set): a hint in the
    # planner prompt. Command words stay English whatever it is.
    language: str = ""
    # Guide mode: the teaching prompt, and every line outside GUIDE_VERBS is
    # refused here before the safety gate or the client sees it. A turn that
    # does not ask to inspect ends the run: the user acts next.
    guide: bool = False
    # The client's OS from session.create: macos, windows or linux. The
    # planner prompt names ctrl shortcuts instead of cmd off macOS.
    platform: str | None = None  # None: the brain's own OS (platforms.py)
    # The client draws every shape, the answer card and ink (capability
    # `draw`). Off: only point and the four v1 ink lines go out; other draw
    # lines are refused here with feedback.
    draw: bool = True
    # The model sees its own drawings in the screenshots (the client lets
    # the drawing layer into capture). The prompt says which marks are its own.
    draw_visible: bool = False
    # The Rashy app client runs the lines: it can `open "Name"` (prompt.py).
    app_client: bool = False
    open_browser: bool = False
    # Background mode: input goes to one app's pid, so global shortcuts
    # (Spotlight, Start, the app switcher) never reach the system. They are
    # refused here with feedback, and the rest of that turn is skipped: its
    # typing would land in the target app instead.
    background: bool = False
    # The longest a run waits while the client holds screen frames (it
    # cannot hide a password field, or Accessibility is off) before it stops
    # and names the cause.
    frames_held_max_s: float = 30.0
    # Drive in Private mode (one shared app): keys go to that app's pid, so
    # system shortcuts and screenshot chords would do nothing or, posted to
    # the system, reach another app or copy the whole screen. Refused here
    # like Background's, with the rest of that turn.
    private_drive: bool = False
    # Playbook retry ladder: the same action+target may fail twice in a row
    # (attempt 1, retry 1); a third identical attempt is blocked and ends the
    # run as stuck with the latest screenshot as evidence (retry 3 is
    # forbidden). A different method (another target, element #N, keyboard)
    # is always allowed.
    max_identical_failures: int = 2
    # Hard cap on consecutive failed or no-visible-change actions: reaching it
    # stops the run honestly instead of spinning to max_turns.
    max_failed_actions: int = 8


# macOS chords loginwindow handles even when posted to one app's process
# (verified: control+cmd+q sent to a single pid locks the screen): lock,
# log out, Force Quit, sleep, restart and shut down. Never sent in Background
# or Private Drive; the client refuses them in every acting mode too.
SESSION_COMBOS_MACOS = [
    {"control", "cmd", "q"},
    {"cmd", "shift", "q"},
    {"cmd", "option", "shift", "q"},
    {"cmd", "option", "escape"},
    {"cmd", "option", "shift", "escape"},
]

# Also handled by the system on macOS: the Dock, VoiceOver and the keyboard
# focus keys (menu bar, Dock, status menus).
SYSTEM_COMBOS_MACOS = [
    {"cmd", "option", "d"},
    {"cmd", "f5"},
    {"cmd", "option", "f5"},
    {"control", "f2"},
    {"control", "f3"},
    {"control", "f8"},
]

# Shortcuts the system handles, not the app in front, per platform. Key names
# are the parsed ones: win and super are `cmd`, alt is `option`, ctrl is
# `control`. control+space is left out on purpose: in an editor it is the
# app's own completion shortcut.
GLOBAL_COMBOS = {
    "macos": [
        {"cmd", "space"},
        {"cmd", "option", "space"},
        {"cmd", "tab"},
        {"cmd", "shift", "tab"},
        *SESSION_COMBOS_MACOS,
        *SYSTEM_COMBOS_MACOS,
    ],
    "windows": [
        {"cmd"},
        {"cmd", "s"},
        {"cmd", "r"},
        {"cmd", "tab"},
        {"control", "escape"},
        {"option", "tab"},
        {"option", "shift", "tab"},
    ],
    "linux": [
        {"cmd"},
        {"cmd", "space"},
        {"cmd", "tab"},
        {"option", "tab"},
        {"option", "shift", "tab"},
        {"option", "f2"},
    ],
}


# macOS screenshot chords: cmd+shift+3/4/5 save or (with control) copy
# the whole screen or a part of it, outside the shared app.
SCREENSHOT_COMBOS = [{"cmd", "shift", k} | c for k in ("3", "4", "5") for c in (set(), {"control"})]


def chord_keys(keys: list[str]) -> set[str]:
    """The keys of a chord as compared: right-hand modifiers as left, fn and
    globe dropped (only control, cmd, option, shift and the main key count)."""
    out = {k.removeprefix("right") if k.startswith("right") and k != "right" else k for k in keys}
    return out - {"fn", "globe"}


def screenshot_shortcut(cmd: Command, platform: str | None = None) -> bool:
    """True for a `press` of a macOS screenshot chord (cmd+shift+3/4/5)."""
    if cmd.verb != "press" or resolve_platform(platform) != "macos":
        return False
    return chord_keys(cmd.args["keys"]) in SCREENSHOT_COMBOS


def private_drive_shortcut(cmd: Command, platform: str | None = None) -> bool:
    """True for a `press` Private Drive refuses: a system-wide shortcut, or
    on macOS a screenshot chord."""
    return global_shortcut(cmd, platform) or screenshot_shortcut(cmd, platform)


def global_shortcut(cmd: Command, platform: str | None = None) -> bool:
    """True for a `press` of a system-wide shortcut on this platform, such as
    cmd+space on macOS or win or alt+tab on Windows."""
    if cmd.verb != "press":
        return False
    keys = chord_keys(cmd.args["keys"])
    return keys in GLOBAL_COMBOS[resolve_platform(platform)]


def same_app(opened: str, front: str) -> bool:
    """Is `front` (the frontmost app's name) what `open "opened"` asked for?
    Loose: "Chrome" matches "Google Chrome"; a folder opens in Finder."""
    a = opened.strip().lower().removesuffix(".app").strip()
    b = front.strip().lower().removesuffix(".app").strip()
    return bool(a and b) and (a in b or b in a or b == "finder")


@dataclass
class RunResult:
    status: str  # done | asked | unverified | max_turns | timeout | stopped | stuck | error
    summary: str = ""
    turns: int = 0
    commands: int = 0
    timings: list[ActionTiming] = field(default_factory=list)
    error: str | None = None
    verified_p: float | None = None  # step_done probability when the model said done
    # status "error": the provider's name ("openai:gpt-6-luna") when the model
    # call itself failed (bad key, rate limit, network, a reply that could not
    # be read); "" for any other failure.
    failed_model: str = ""
    # Structured end-of-task report: result, steps (action + rung), evidence,
    # unverified/issues. See brain/report.py.
    report: dict = field(default_factory=dict)

    def report_text(self) -> str:
        return format_report(self.report) if self.report else ""


class Printer:
    def __init__(self, clock: SessionClock, out: TextIO | None = None):
        self.clock = clock
        self.out = out or sys.stdout

    def __call__(self, msg: str) -> None:
        self.out.write(f"[{self.clock.now():7.3f}] {msg}\n")
        self.out.flush()

    def raw(self, msg: str) -> None:
        self.out.write(msg + "\n")
        self.out.flush()


def _mono_to_session(clock: SessionClock, mono: float | None) -> float | None:
    return None if mono is None else clock.from_mono(mono)


class FrameSource(Protocol):
    def latest(self, n: int = 1) -> list[Frame]: ...
    def newest(self) -> Frame | None: ...
    async def wait_first(self, timeout: float = 5) -> Frame | None: ...
    async def wait_change_after(self, t: float, timeout: float, client_t: float | None = None) -> Frame | None: ...
    async def wait_for(self, predicate, timeout: float, poll: float | None = None) -> Frame | None: ...


class CommandSink(Protocol):
    held: HeldState
    killswitch: KillSwitch

    async def execute(self, cmd: Command, frame: Frame | None) -> ExecResult: ...
    def release_all(self) -> list[OSEvent]: ...


class Brain:
    # A mutating line, or a line a `point` returns, that is denied, declined
    # or fails stops the run (public #296): the lines after it were planned
    # on it having run, and a failed `open` would leave queued typing aimed
    # at the previous app. The server's brain stops or recovers on each line
    # in its own _dispatch.
    stops_on_refused_line = True
    _named_target: tuple[str, str] | None = None
    _target_opened = False
    _target_opened_t = 0.0
    _target_opened_turn = 0
    _target_opened_serial = 0

    def __init__(
        self,
        *,
        provider: Provider,
        decider: Decider | None,
        ring: FrameSource,
        executor: CommandSink,
        gate: SafetyGate,
        clock: SessionClock,
        telemetry: Telemetry | None = None,
        tasks: TaskStore | None = None,
        killswitch: KillSwitch | None = None,
        config: BrainConfig | None = None,
        printer: Printer | Callable[[str], None] | None = None,
        cursor: Callable[[], tuple[float, float]] | None = None,
        ax_chain: Callable[[float, float], list] | None = None,
        user_idle: Callable[[], float] | None = None,
        pointer=None,
        elements=None,
        app_notes=None,
        front_app: FrontApp | None = None,
        frames_held: Callable[[], tuple[str, float] | None] | None = None,
        frames_unavailable: Callable[[], tuple[str, float] | None] | None = None,
        frame_ready: Callable[[Frame], bool] | None = None,
    ):
        self.provider = provider
        # (reason, brain time the hold was reported) while the client holds
        # screen frames, else None (server/session.py). No turn plans on, and
        # no done is judged from, a frame that arrived before the hold.
        self.frames_held = frames_held
        # (reason code, brain time reported) while the client says it cannot
        # send screen frames (screen locked, display asleep, no display, no
        # permission, capture stalled). No turn plans on an older frame.
        self.frames_unavailable = frames_unavailable
        self._verify_held: str | None = None  # why the last done check was not judged
        self.frame_ready = frame_ready
        # Reads and activates the frontmost app (act/focus.py); the CLI sets
        # it in live mode. None: keyboard lines are never refocused.
        self.front_app = front_app
        # Issue #236. When a terminal confirmation opens, the app in front
        # (the target) is recorded; when it closes, the app the user answered
        # in. An approved click after it records the app it brought forward
        # (`_retarget`). Until a keyboard line has been refocused,
        # `_refocus_due` is set.
        self._refocus_due = False
        self._refocus_target: int | None = None
        self._answered_in: int | None = None
        # The target this line was refocused to; re-read right before the send.
        self._send_to: int | None = None
        # An approved click left the app the user answered in (the terminal)
        # in front for the whole retarget wait: the app it brings, if any,
        # is not known yet. The next keyboard line adopts an app that is
        # neither the old target nor the terminal, else it is refused.
        self._target_pending = False
        # The user's per-app notes (app_notes.AppNotes); None = none sent.
        self.app_notes = app_notes
        # Pointer lane for `point "..."` lines; None = not available here.
        self.pointer = pointer
        # Accessibility element tables from the client (elements.ElementStore);
        # None = no tables here, coordinates only.
        self.elements = elements
        self.table = None  # the table shown to the model this turn
        # Where the pointer and keyboard focus will be once the lines assessed
        # so far have run (safety gate targets, `_plan`), and where the
        # held mouse button went down.
        self._pointer_at: tuple[int, int] | None = None
        self._focus: dict | None = None  # planned keyboard focus, None = unknown
        self._client_stale = False  # a line planned this turn moves focus: the client's report is old
        self._planned_held: set[str] = set()  # keys held once the planned lines have run
        # Bundle id of the app in front when the turn began, until a planned
        # line may bring another forward (`_plan`); None = unknown.
        self._plan_app: str | None = None
        self._hold_points: dict[int, tuple[int, int] | None] = {}  # id(hold mouse line) -> where it presses
        self._held_at: tuple[int, int] | None = None  # where the held mouse button went down
        self._focus_moved_t = 0.0  # monotonic time the last focus-moving line ran
        self._focus_moved_turn = 0  # planner turn that ran the last focus-moving line
        self._releasing = False  # letting go of a held mouse button as a run ends: the stop checks let it through
        self._moving_back = False  # the let-go move back is out and has not finished
        self.decider = decider
        self.ring = ring
        self.space = coordinate_space(provider, (config or BrainConfig()).coordinate_space)
        self.executor = executor
        self.gate = gate
        self.clock = clock
        self.telemetry = telemetry
        self.tasks = tasks or TaskStore()
        self.note_task_id: int | None = None  # the CLI shares its database with other processes
        self.killswitch = killswitch or executor.killswitch
        self.cfg = config or BrainConfig()
        self.print = printer or Printer(clock)
        self.cursor = cursor
        self.ax_chain = ax_chain
        self.user_idle = user_idle
        self.confirmed: list[str] = []
        self.feedback: list[str] = []
        self.transcript: list[str] = []
        self.hints: list[str] = []
        # Hints that go to the model but stay out of run logs (the user's memory).
        self.private_hints: list[str] = []
        self.timings: list[ActionTiming] = []
        self.extra_images: list[Frame] = []
        self.interrupted = asyncio.Event()
        self._interrupt_reason = ""  # why interrupted was set (user input, command rejected, needs_replan)
        # A terminal confirmation is open, and when the last one opened and
        # closed (time.monotonic): see ANSWER_KEY and _answers_prompt.
        self._answering = False
        self._asked_t = float("inf")
        self._answered_t = float("-inf")
        # User takeovers that were not ignored: the CLI stops a type line
        # when this changes while it types (Executor.user_event_count).
        self.takeovers = 0
        self.task_from_partial = False
        self._done_summary: str | None = None
        self._last_dispatch_t: float | None = None
        self._last_dispatch_client_t: float | None = None  # the client's own clock (ack `at`)
        self._last_posted_client_t: float | None = None  # same, for _last_mutating_cmd only
        self._last_mutating_cmd: Command | None = None
        self._actions_ok = 0  # mutating lines that ran and succeeded in this task
        self._answer_shown = False  # an answer card ran: a pure-question task needs no action
        self._say_nudged = False  # a say-only handover was already nudged once in this task
        self._mutation_serial = 0  # counts mutating lines dispatched (for one _settle wait each)
        self._last_settled_serial = 0
        self._no_change_pending = False  # the last judged action showed no visible change and none came since
        self._changes_at_mutation: int | None = None  # the ring's change count before that command
        self._seq_at_mutation: int | None = None  # the ring's newest frame seq before that command
        # ring (changes, seq) before the last refused or failed line
        self._failed_mark: tuple[int | None, int | None] | None = None
        self._opened_links: dict[str, int] = {}  # link key -> turn it was opened in this run
        self._watchers: list[asyncio.Task] = []  # app-response clocks, outlive their turn
        self._hold: asyncio.Event | None = None  # set = the next turn's commands may run
        self._turn_mutated = False
        self._model_failed = False  # the last turn ended because the model call failed
        self._turn_commands = 0  # command lines of the current turn handed to the dispatcher
        self._blip_sleep = asyncio.sleep  # the wait before planning a turn again after a model blip; tests replace it
        self.last_point = None  # PointResult of the last `point` line
        self._inspected = False  # guide: this turn asked to inspect, so another turn follows
        self._showed = False  # guide: this turn had a line that was not refused
        self._refused_turn = False  # background: a global shortcut was refused, skip the rest of the turn
        # Mouse drawing this turn (commands.MAX_STROKES_PER_TURN, MAX_STROKE_POINTS):
        # strokes started, move points in the stroke held now, and whether a
        # line went past a limit (the rest of the turn is skipped).
        self._turn_strokes = 0
        self._stroke_points = 0
        self._stroke_capped = False
        self._opened: str | None = None  # name of the last `open "..."` that ran
        # The browser or app the user named in this task, and whether a line
        # in this task has opened it. Actions in another app in front are
        # refused until it is opened (or already is the reported front app).
        self._named_target: tuple[str, str] | None = None
        self._target_opened = False
        self._target_opened_t = 0.0
        self._target_opened_turn = 0
        self._target_opened_serial = 0
        self.said: list[str] = []  # say lines, in order (guide answers, follow-up context)
        # Verbs this turn ran (refused and denied lines included): a turn of
        # only say (and note/task) lines is a question to the user.
        self._turn_verbs: set[str] = set()
        self.draw_budget = draw.DrawBudget()
        # Repeated-step guard: the action lines of this turn and of the last
        # turn that acted, and how many turns in a row repeated them.
        self._turn_actions: list[str] = []
        self._prev_actions: list[str] = []
        self._repeat_streak = 0
        self._refused_streak = 0  # turns in a row that ran nothing because every line was refused
        self.replans_skipped = 0  # stale-plan checks the element table answered without a frame upload
        # Areas (changed_rect) that changed on their own during this task, not
        # right after an action: a video, a ticker, an animated ad.
        self._changing_areas: list[list[int]] = []
        self._repeat_blocked: list[str] = []  # display lines for the stuck result
        # Retry ladder / loop guard / hard caps (user playbook 2026-12-21).
        self._fail_key: str | None = None  # action+target of the last failed action
        self._fail_key_count = 0  # consecutive failures of that same action+target
        self._failed_streak = 0  # consecutive failed or no-change actions in this task
        self._settle_failed = False  # a failure was recorded in the current settle window
        self._last_failure: dict | None = None  # safe record for failure capture
        self._last_step_info: dict | None = None  # last action line attempted (for capture)
        self._executed_steps: list[dict] = []  # successful actions, for playbooks
        self._screen_changed = False  # a successful action was followed by a changed frame
        self._send_context: SendContext | None = None  # explicit-send verification for this turn

    # ------------------------------------------------------------------ utils
    def _log(self, type_: str, **fields) -> None:
        if self.telemetry:
            self.telemetry.event(type_, **fields)

    # ------------------------------------------- retry ladder / loop guard
    def _action_key(self, cmd: Command) -> str:
        """Identity of an action+target for the retry ladder and loop guard.
        Kept in memory only: for typing it includes the text, never printed."""
        v, a = cmd.verb, cmd.args
        if v == "open":
            text = str(a.get("text") or "")
            return "open:" + (link_key(text) or text.strip().lower())
        if v in ("el_press", "el_focus", "el_type"):
            el = a.get("element") or {}
            ident = f"{el.get('role') or ''}:{element_name(el) or '#' + str(a.get('el'))}"
            return f"{v}:{ident}:{a.get('text', '')}" if v == "el_type" else f"{v}:{ident}"
        if v in ("click", "double", "move"):
            return f"{v}:{a.get('x')},{a.get('y')}:{a.get('button', 'left')}"
        if v == "drag":
            return f"drag:{a.get('x1')},{a.get('y1')},{a.get('x2')},{a.get('y2')}:{a.get('button', 'left')}"
        if v == "scroll":
            return f"scroll:{a.get('x')},{a.get('y')}:{a.get('dx')},{a.get('dy')}"
        if v in ("press", "hold", "release"):
            keys = a.get("keys") or [a.get("key")]
            return f"{v}:" + "+".join(str(k) for k in keys)
        return f"{v}:{cmd.as_written.strip()}"

    def _step_blocked(self, cmd: Command) -> bool:
        """True when this action+target already failed max_identical_failures
        times in a row: the next identical attempt (retry 3) is forbidden."""
        return (
            self._fail_key is not None
            and self._fail_key_count >= self.cfg.max_identical_failures
            and self._action_key(cmd) == self._fail_key
        )

    def _reset_action_failures(self) -> None:
        self._fail_key = None
        self._fail_key_count = 0
        self._failed_streak = 0

    def _record_action_failure(self, cmd: Command, signal: str, *, retry_block: bool = True) -> None:
        """Count one failed or no-change action; warn at the retry limit."""
        label = action_label(cmd)
        rung = rung_of(cmd)
        self._failed_streak += 1
        self._settle_failed = True
        self._last_failure = {
            "verb": cmd.verb,
            "action": label,
            "rung": rung,
            "signal": scrub(signal, 160),
        }
        if not retry_block:
            self._fail_key, self._fail_key_count = None, 0
            self._log(
                "action_failure",
                verb=cmd.verb,
                rung=rung,
                same_target_failures=0,
                consecutive_failures=self._failed_streak,
                client_refusal=True,
            )
            return
        key = self._action_key(cmd)
        if key == self._fail_key:
            self._fail_key_count += 1
        else:
            self._fail_key, self._fail_key_count = key, 1
        if self._fail_key_count == self.cfg.max_identical_failures:
            self.feedback.append(
                f"That was failed attempt {self._fail_key_count} at {label} (no progress). Do not repeat it: "
                "change method and move down the ladder (use a clickable element like press #N or type #N, the "
                "keyboard, or another control); a third identical attempt will be stopped with the current "
                "screenshot as evidence. If a dialog or menu opened, press escape to dismiss it and re-observe first."
            )
        self._log(
            "action_failure",
            verb=cmd.verb,
            rung=rung,
            same_target_failures=self._fail_key_count,
            consecutive_failures=self._failed_streak,
        )

    def _build_send_context(self) -> SendContext | None:
        """Explicit-send verification data for this turn's safety gate: the
        user's parsed send instruction (if any) plus the accessibility table
        snapshot the model planned on."""
        utterance = self.transcript[-1] if self.transcript else self.task
        if not isinstance(utterance, str) or not utterance.strip():
            utterance = self.task
        intent = parse_send_intent(utterance)
        if intent is None:
            return None
        return SendContext(intent=intent, elements=snapshot_elements(self.table))

    # --------------------------------------------- failure capture / playbooks
    def _playbook_verified(self, result: RunResult) -> bool:
        return (
            not self.cfg.dry_run
            and not self.cfg.guide
            and result.status == "done"
            and result.verified_p is not None
            and result.verified_p >= self.cfg.done_threshold
        )

    async def _current_app_name(self) -> str:
        try:
            name = self.frontmost_app()
        except Exception:
            name = None
        if name:
            return str(name)[:80]
        try:
            bundle = await self.front_bundle()
        except Exception:
            bundle = None
        return str(bundle or "")[:80]

    def _add_playbook_hints(self, task: str) -> None:
        """Offer known-good methods for this app and task type first."""
        if self.cfg.guide or self.cfg.dry_run:
            return
        try:
            app = self.frontmost_app() or ""
            for hint in PlaybookStore(self.tasks).hint_for(app, task):
                if hint not in self.hints:
                    self.hints.append(hint)
                    self.private_hints.append(hint)
        except Exception as exc:
            self._log("playbook_hint_error", error=type(exc).__name__)

    def _capture_failure(self, result: RunResult, task_id: int | None, app: str) -> None:
        step = self._last_step_info or {}
        info = self._last_failure or {}
        same = bool(info and step and info.get("action") == step.get("action") and info.get("verb") == step.get("verb"))
        action = str(step.get("action") or info.get("action") or "")
        rung = str(step.get("rung") or info.get("rung") or "")
        verb = str(step.get("verb") or info.get("verb") or "")
        error = result.error or ""
        actual = error or result.summary or result.status
        signal = str(info.get("signal") or "") if same or not step else ""
        signals = " ".join(filter(None, [error, result.summary if result.status != "done" else "", signal]))
        cause = classify_cause(
            status=result.status,
            error=error,
            signals=signals,
            last_verb=verb,
            action_ran=bool(self._executed_steps or step),
        )
        expected = self._done_summary or "task completed as asked"
        FailureStore(self.tasks).record(
            {
                "task_id": task_id,
                "task": self.task,
                "app": app,
                "action": action,
                "rung": rung,
                "expected": expected,
                "actual": actual,
                "cause": cause,
            }
        )
        self._log("failure_captured", cause=cause, rung=rung, status=result.status)

    def _store_outcome(self, result: RunResult, app: str = "") -> None:
        """Persist the structured report, capture failures, remember verified
        methods. Local only; a store error must never fail the task."""
        task_id = self.note_task_id
        try:
            active = self.tasks.active()
            if active is not None:
                task_id = active.id
        except Exception:
            active = None
        try:
            if result.report:
                self.tasks.save_report(task_id, result.status, json.dumps(result.report, ensure_ascii=False))
                self.tasks.log("task_report", format_report(result.report), task_id)
        except Exception as exc:
            self._log("report_store_error", error=type(exc).__name__)
        try:
            if result.status not in ("done", "asked"):
                self._capture_failure(result, task_id, app)
            elif self._playbook_verified(result) and self._executed_steps:
                PlaybookStore(self.tasks).record(app=app, task=self.task, steps=self._executed_steps, verified=True)
        except Exception as exc:
            self._log("outcome_store_error", error=type(exc).__name__)

    def _finish_early(self, result: RunResult) -> RunResult:
        """Attach the report and store the outcome for an early error return."""
        result.report = build_report(
            status=result.status,
            summary=result.summary,
            error=result.error,
            verified_p=result.verified_p,
            timings=self.timings,
            turns=result.turns,
            dry_run=self.cfg.dry_run,
        )
        self._store_outcome(result)
        return result

    def _answers_prompt(self, keycode: int | None, at: float) -> bool:
        """Was a key pressed at `at` (time.monotonic, on the monitor's
        thread) part of the answer to a terminal confirmation? The loop may
        handle the key's callback long after it was pressed (it is busy
        posting a typed chunk), so the window is judged by when the key was
        pressed, never by when the loop got to it."""
        if at < self._asked_t:
            # Pressed before the last prompt opened, even when the loop
            # handles it only while that prompt is open: a takeover.
            return False
        if self._answering:
            return True
        # Any key pressed while the prompt was open, or a Return or keypad
        # Enter that came up to ANSWER_GRACE_S after it closed (also one that
        # reads the same time as the close on a 15.6 ms Windows clock). Any
        # other key at or after the close is a takeover.
        return at < self._answered_t or (keycode in RETURN_KEYCODES and at - self._answered_t < ANSWER_GRACE_S)

    def interrupt(self, reason: str = "user input", keycode: int | None = None, at: float | None = None) -> None:
        """Called from the input monitor (on the loop) when the user takes
        over. `at`: time.monotonic when the key was pressed (None: now)."""
        if reason == ANSWER_KEY and self._answers_prompt(keycode, time.monotonic() if at is None else at):
            # The user is typing the answer to a terminal confirmation (y,
            # Return), or its Return arrived late: not a takeover. The kill
            # switch (Esc twice) and a mouse takeover still stop the line.
            self._log("interrupt_ignored", reason=reason)
            return
        if reason.startswith("user"):
            self.takeovers += 1
            if self._target_pending:
                # Issue #236: after the user takes over, the app a pending
                # click may bring is never adopted, and the old target is not
                # typed into either: no target until the next prompt records
                # one, so a keyboard line before it is refused (log only).
                self._target_pending = False
                self._refocus_target = None
                self._log("refocus", line="", result="pending_cleared", reason=reason)
        self._interrupt_reason = reason
        self.interrupted.set()
        self._log("interrupt", reason=reason)

    def add_utterance(self, text: str) -> None:
        """Final transcript. If the task started from a partial, upgrade it."""
        self.transcript.append(text)
        if self.task_from_partial and getattr(self, "task", None):
            self.task_from_partial = False
            if text.strip() != self.task.strip():
                self.feedback.append(f"The user finished speaking; full request: {text!r}")
                self.task = text

    def _cursor_px(self, frame: Frame) -> tuple[int, int] | None:
        if not self.cursor or frame.display is None:
            return None
        try:
            gx, gy = self.cursor()
        except Exception:
            return None
        return Mapping.for_frame(frame).to_shot(gx, gy)

    async def _decide(self, questions, *, text: str, images=()) -> list | None:
        if self.decider is None:
            return None
        t0 = time.perf_counter()
        try:
            # asyncio.timeout, not wait_for: on Python 3.11 wait_for drops a
            # cancel that lands as the answer arrives (tests/test_no_wait_for.py).
            async with asyncio.timeout(8.0):
                answers = await self.decider.decide(questions, text=text, images=list(images))
        except Exception as exc:
            self.print(f"decide {','.join(q.name for q in questions)} failed: {type(exc).__name__}: {str(exc)[:120]}")
            self._log("decision_error", questions=[q.name for q in questions], error=str(exc)[:300])
            return None
        ms = (time.perf_counter() - t0) * 1000
        self._log(
            "decision",
            backend=getattr(self.decider, "name", ""),
            ms=round(ms, 1),
            answers=[{k: v for k, v in a.__dict__.items() if v is not None} for a in answers],
        )
        return answers

    # --------------------------------------------------------------- grounding
    async def ground_target(self, utterance: str, frame: Frame) -> None:
        """Resolve 'this/that' to an AX element near the cursor via `target`."""
        if not DEICTIC.search(utterance) or not self.ax_chain or not self.cursor or frame.display is None:
            return
        try:
            gx, gy = self.cursor()
            chain = self.ax_chain(gx, gy)
        except Exception:
            return
        labels, seen = [], set()
        for el in chain:
            lbl = el.label()
            if lbl not in seen:
                seen.add(lbl)
                labels.append((lbl, el))
        if len(labels) < 2:
            if labels:
                self.hints.append(f"Element under the cursor: {labels[0][0]}")
            return
        answers = await self._decide(
            [dq.target([l for l, _ in labels])], text=f"User said: {utterance}", images=[frame]
        )
        if not answers or answers[0].choice is None:
            return
        el = dict(labels)[answers[0].choice]
        m = Mapping.for_frame(frame)
        center = m.to_shot(el.x + el.w / 2, el.y + el.h / 2) if el.w else None
        if center and self.space == NORM1000:
            center = (round(center[0] * 1000 / frame.width), round(center[1] * 1000 / frame.height))
        where = f" at {center[0]} {center[1]}" if center else ""
        self.hints.append(f"User most likely means: {answers[0].choice}{where}")
        self.print(f"target -> {answers[0].choice}{where}")

    # ---------------------------------------------------------------- dispatch
    def refuses(self, cmd: Command) -> bool:
        """Guide mode never acts: True for every line it does not allow.
        Background mode: True for global shortcuts and the rest of their turn,
        but never for the move back and release that let go of the mouse.
        After a refusal skips the rest of a turn, a release line still runs:
        letting go of what is held always does (as `_stroke_limit`), so a
        `hold shift` before the refused line is not left down."""
        if self._refused_turn and not self.cfg.guide and self._lets_go(cmd):
            return False
        if (
            self.cfg.background
            and not self._releasing
            and (
                self._refused_turn
                or global_shortcut(cmd, self.cfg.platform)
                or screenshot_shortcut(cmd, self.cfg.platform)
            )
        ):
            return True
        if (
            self.cfg.private_drive
            and not self._releasing
            and (self._refused_turn or private_drive_shortcut(cmd, self.cfg.platform))
        ):
            return True
        if not self.cfg.guide and not self._releasing and (self._refused_turn or self._type_too_long(cmd)):
            return True  # a type line too long for this backend, and the rest of its turn
        return self.cfg.guide and cmd.verb not in GUIDE_VERBS

    def _lets_go(self, cmd: Command) -> bool:
        """A release that lets go of something: any key, or the mouse while it is held."""
        if cmd.verb != "release":
            return False
        return cmd.args.get("key") != "mouse" or self._held_at is not None or self.gate.mouse_held()

    def _type_too_long(self, cmd: Command) -> str | None:
        """The refusal for a `type` line longer than the backend types in one
        line (Windows: `max_type_chars`, public #1260), else None. Refused here,
        not by the executor, so the run goes on and the model splits the text."""
        limit = getattr(getattr(self.executor, "backend", None), "max_type_chars", None)
        if cmd.verb != "type" or limit is None:
            return None
        return type_refusal(len(cmd.args.get("text", "")), limit)

    def _posted_to_client(self, timing: ActionTiming) -> bool:
        """True when the line was posted to the app client (it has a command
        id and `computer.commands` went out). A brain-side refusal, stale
        rejection or stop never reaches it; local backends have no client."""
        s = getattr(self.executor, "s", None)
        cmd_id = timing.extra.get("cmd_id")
        if s is None or cmd_id is None:
            return True
        return getattr(s, "sent_cmd_id", None) == cmd_id

    def _not_run(self, cmd: Command) -> None:
        """A line that did not run (refused, skipped, denied or failed) was
        planned at stream time as if it would: drop the focus it planned."""
        if moves_focus(cmd):
            self._focus = None

    def _refuse(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> None:
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        if not self.cfg.guide and cmd.verb in MUTATING:
            # A refused action did not run: a later standalone `done` claiming
            # it happened (e.g. a Background screenshot) must not pass unless
            # the screen changed since the refusal.
            self._no_change_pending = True
            self._failed_mark = (getattr(self.ring, "changes", None), getattr(self.ring, "seq", None))
        if not self.cfg.guide:
            # Background: never a `done` from a turn whose plan could not run.
            if self._refused_turn:
                self.confirmed.append(f"{cmd.as_written} (skipped: an earlier line was refused)")
            else:
                self._refused_turn = True
                if (why := self._type_too_long(cmd)) is not None:
                    n = len(cmd.args.get("text", ""))
                    self.confirmed.append(f"type ({n} characters) (refused: too long for one type line)")
                    self.feedback.append(f"{why} The rest of that turn was skipped.")
                    self.print(f"  REFUSED type of {n} characters: too long for one type line")
                    self._log("type_too_long", chars=n)
                    self._finish_timing(timing)
                    return
                if self.cfg.private_drive:
                    self.confirmed.append(f"{cmd.as_written} (refused: private mode)")
                    if screenshot_shortcut(cmd, self.cfg.platform):
                        timing.extra["error"] = SCREENSHOT_NEEDS_DRIVE.format(mode="Private")
                    if resolve_platform(self.cfg.platform) == "macos":
                        why = (
                            "in Private mode keys go only to the shared app, so system shortcuts (app search, "
                            "the app switcher) and screenshots do nothing"
                        )
                    else:
                        why = "in Private mode system shortcuts and screenshots are not sent"
                    self.feedback.append(
                        f"{cmd.as_written} refused: {why}. Work inside the shared app. "
                        "The rest of that turn was skipped."
                    )
                    self.print(f"  REFUSED {cmd.raw}: private mode")
                    self._log("private_refused", line=cmd.raw)
                    self._finish_timing(timing)
                    return
                self.confirmed.append(f"{cmd.as_written} (refused: background mode)")
                can_open = self.cfg.app_client and resolve_platform(self.cfg.platform) == "macos"
                how = (
                    'To launch or switch to an app write open "App Name".'
                    if can_open
                    else "Work inside the app you are given, or click inside one of its windows."
                )
                if screenshot_shortcut(cmd, self.cfg.platform):
                    self.feedback.append(BACKGROUND_SCREENSHOT.format(line=cmd.as_written))
                    timing.extra["error"] = SCREENSHOT_NEEDS_DRIVE.format(mode="Background")
                    self.print(f"  REFUSED {cmd.raw}: background mode (screenshots need Drive)")
                    self._log("background_refused", line=cmd.raw, reason="screenshot")
                    self._finish_timing(timing)
                    return
                self.feedback.append(
                    f"{cmd.as_written} refused: in Background mode keys reach only the app in front, so system "
                    f"shortcuts (app search, the app switcher) do nothing. {how} The rest of that turn was skipped."
                )
                self.print(f"  REFUSED {cmd.raw}: background mode")
                self._log("background_refused", line=cmd.raw)
            self._finish_timing(timing)
            return
        self.confirmed.append(f"{cmd.as_written} (refused: guide mode never acts)")
        self.feedback.append(
            f"{cmd.as_written} refused: Guide mode never acts. Show it with point, circle or arrow "
            "and let the user do it."
        )
        self.print(f"  REFUSED {cmd.raw}: guide mode")
        self._log("guide_refused", line=cmd.raw)
        self._finish_timing(timing)

    def refuses_draw(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> bool:
        """Check a draw line once (capability and limits). True: refused here,
        with feedback for the model; the run goes on (a drawing is not an action)."""
        if cmd.verb not in draw.ALL_DRAW_VERBS:
            return False
        timing.extra["draw_checked"] = True
        why = self._draw_refusal(cmd)
        if why is None:
            return False
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["soft"] = True
        self.confirmed.append(f"{cmd.as_written} (not drawn: {why})")
        self.feedback.append(f"{cmd.as_written} not drawn: {why}")
        self.print(f"  NOT DRAWN {cmd.raw}: {why}")
        self._log("draw_refused", line=cmd.raw, reason=why)
        self._finish_timing(timing)
        return True

    def skips_past_stroke_limit(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> bool:
        """Count a line against this turn's mouse-drawing limits, once, in
        command order. True: it went past a limit, or an earlier line did, so
        it is skipped. A drawing is otherwise bounded only by the model's
        reply, and the prompt's limit is only text. Not a denial: the run goes
        on, and the model finishes the drawing on the next turn."""
        timing.extra["stroke_checked"] = True
        why = self._stroke_limit(cmd)
        if why is None:
            return False
        first = not self._stroke_capped
        self._stroke_capped = True
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        if cmd.verb == "hold" and cmd.args.get("key") == "mouse":
            self._hold_points.pop(id(cmd), None)
            self._planned_held.discard("mouse")  # the button never goes down
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["soft"] = True
        timing.extra["stroke_limit"] = True
        self.confirmed.append(f"{cmd.as_written} (skipped: {why})")
        if first:
            self.feedback.append(
                f"{cmd.as_written} and the rest of that turn were skipped: {why}. One turn draws at most "
                f"{MAX_STROKES_PER_TURN} strokes and {MAX_STROKE_POINTS} move points in one stroke; "
                "look at the new screenshot and draw the rest now."
            )
            self.print(f"  SKIPPED {cmd.raw}: {why}")
            self._log("stroke_limit", line=cmd.raw, reason=why)
        self._finish_timing(timing)
        return True

    def _stroke_limit(self, cmd: Command) -> str | None:
        """Why a line may not run under this turn's drawing limits, or None.
        Counts strokes (`drag`, `hold mouse`) and moves while the button is
        held. Once a line went past, every later line of the turn is skipped,
        except a release: letting go of what is held always runs."""
        held = self._held_at is not None or self.gate.mouse_held()
        if self._stroke_capped:
            if cmd.verb == "release" and (cmd.args.get("key") != "mouse" or held):
                return None
            return "an earlier line went past the drawing limit"
        if cmd.verb == "drag" or (cmd.verb == "hold" and cmd.args.get("key") == "mouse"):
            if self._turn_strokes >= MAX_STROKES_PER_TURN:
                return f"more than {MAX_STROKES_PER_TURN} strokes in one turn"
            self._turn_strokes += 1
            if cmd.verb == "hold":
                self._stroke_points = 0
        elif cmd.verb == "move" and held:
            if self._stroke_points >= MAX_STROKE_POINTS:
                return f"more than {MAX_STROKE_POINTS} move points in one stroke"
            self._stroke_points += 1
        return None

    def _draw_refusal(self, cmd: Command) -> str | None:
        """Why a draw line may not go out (capability, limits), or None."""
        if not self.cfg.draw and not draw.is_legacy(cmd):
            return (
                "this client cannot draw that; use say, point, or plain circle, arrow and highlight "
                "lines without labels, ids or options"
            )
        return self.draw_budget.check(cmd, self.clock.now())

    def draw_event(self, kind: str, ids: list[str] | None = None, by: str = "user") -> None:
        """The client reported something about the drawings (`draw.event`)."""
        if kind == "cleared":
            self.draw_budget.cleared()
        elif kind == "dismissed":
            self.draw_budget.dismissed(ids or [])
        line = draw.feedback_line(kind, ids, by)
        # The same news twice tells the model nothing new (a drawing that
        # settled twice, a repeated pause): keep the first copy.
        if line not in self.feedback:
            self.feedback.append(line)

    def _hit(self, x: int, y: int) -> dict | None:
        """The smallest element of this turn's table under a point, or None."""
        table = self.table
        if table is None:
            return None
        hits = [
            (el["w"] * el["h"], n, el)
            for n, el in table.elements.items()
            if el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"]
        ]
        return min(hits, key=lambda h: (h[0], h[1]))[2] if hits else None

    def _under(self, cmd: Command) -> str:
        """For a pixel click, the smallest element of this turn's table under
        the point (`button "Delete selected"`); "" when there is no table, no
        element there, or the command is not a click."""
        if cmd.verb not in ("click", "double") or "x" not in cmd.args:
            return ""
        el = self._hit(cmd.args["x"], cmd.args["y"])
        return element_describe(el) if el else ""

    def client_focus(self) -> dict | None:
        """The element with keyboard focus as the client last reported it
        (client.state `ax_focus`), as an element dict; None here."""
        return None

    async def _fresh_focus(self, turn: int) -> None:
        """Wait (bounded) for the client's next focus report after a line that
        moved focus, so the next turn plans and gates with current focus."""
        return None

    async def _fresh_front(self, turn: int) -> None:
        """Wait (bounded) for the client's next state report after a line
        that opened the app or browser the user named, so the next turn's
        context and target check see whether it came to the front."""
        return None

    def _front_reported_after(self, t: float) -> bool:
        """True when the client sent a client.state after time `t` (monotonic)."""
        return False

    def _frame_predates_last_action(self, frame: Frame) -> bool:
        """True when no frame has arrived since before the last successful
        mutating line: the screenshot cannot show that line's effect yet."""
        if self.cfg.dry_run or self._seq_at_mutation is None:
            return False
        return frame.seq <= self._seq_at_mutation

    def _note_focus_moved(self) -> None:
        """A line that may have moved keyboard focus just ran: older focus
        reports from the client no longer count."""
        self._focus_moved_t = time.monotonic()

    def _focused(self) -> list[dict]:
        """What Space or Return would press: the brain's planned focus and,
        unless a line planned since may have moved focus, the client's report
        when it is newer than the last line that did. Both are checked: a
        fresh report of button "Delete selected" asks even when an earlier
        turn planned focus on a text field. [] when neither can be named
        (the gate then asks)."""
        out = [self._focus] if self._focus is not None else []
        if not self._client_stale and (f := self.client_focus()):
            out.append(f)
        return out

    def _risk_context(self) -> str:
        """The Task/Recent context for the safety decider. Client error
        details are kept to their code: refusal prose such as "nothing was
        sent" describes what did not run, and the offline checker would read
        its risky word (`sent`) as risk on the next line."""
        recent = []
        for line in self.confirmed[-4:]:
            head, sep, err = line.rpartition(" (error: ")
            if sep:
                line = f"{head}{sep}{err.split(':', 1)[0].rstrip(')')})"
            recent.append(line)
        return f"Task: {self.task}\nRecent: {'; '.join(recent)}"

    def _plan(self, cmd: Command) -> dict:
        """What the safety gate needs about where a line lands, as
        `gate.assess` keywords. Call once per command in command order: it
        also advances the planned pointer, keyboard focus and held keys,
        which streamed lines are assessed against before the earlier lines
        have run.

        targets:
        - click / double: the element under the point; drag: under the drop.
        - hold mouse / release mouse: the element under the pointer (the last
          point a line moved it to), since a button fires where it is
          released.
        - press or hold of Space or Return, and typing a space or line break:
          the focused element (`_focused`).
        held: keys a `hold` line before this one keeps down, so `hold cmd`
        then `press return` is checked as Cmd+Return.
        app: the bundle id of the app keys went to when the turn began
        (`_plan_app`, read by `front_bundle()`), until a line planned before
        this one may have sent keys elsewhere (`keeps_app`); then None for the
        rest of the turn."""
        v, a = cmd.verb, cmd.args
        held = frozenset(self._planned_held)
        app, focus_before = self._plan_app, self._focus
        out: list[dict | None] = []
        focus_key = (v == "press" and bool(set(a["keys"]) & FOCUS_KEYS)) or (v == "hold" and a.get("key") in FOCUS_KEYS)
        if v in ("click", "double") and "x" in a:
            out.append(self._hit(a["x"], a["y"]))
        elif v == "drag":
            out.append(self._hit(a["x2"], a["y2"]))
        elif (
            v in ("hold", "release")
            and (a.get("key") == "mouse" or (a.get("key") == "all" and "mouse" in self._planned_held))
            and self._pointer_at is not None
        ):
            out.append(self._hit(*self._pointer_at))
        elif focus_key or v == "type":
            out += self._focused()
        targets = [e for e in out if e]
        # Planned state after this line.
        if v in ("move", "click", "double", "scroll") and "x" in a:
            self._pointer_at = (a["x"], a["y"])
        elif v == "drag":
            self._pointer_at = (a["x2"], a["y2"])
        if v == "hold" and a.get("key") == "mouse":
            self._hold_points[id(cmd)] = self._pointer_at
            self._planned_held.add("mouse")
        elif v == "hold":
            self._planned_held.add(a["key"])
        elif v == "release" and a.get("key") == "all":
            self._planned_held.clear()
        elif v == "release":
            self._planned_held.discard(a["key"])
        if moves_focus(cmd):
            self._client_stale = True
            if v in ("el_type", "type") and leaves_field_at(a["text"]) >= 0:
                # A typed Tab, backtab or Escape (any control character but a
                # line break) can move focus to a control the brain cannot
                # name: the next Space, Return or spaced text asks.
                self._focus = None
            elif v in ("el_focus", "el_type"):
                self._focus = a.get("element")
            elif v == "type":
                # Typing stays in the focused element: remember a known text
                # focus (from the plan or the client report) so Space, Return
                # or more typing later in this turn still knows it. A control
                # character in the text already cleared it above.
                known = next((e for e in reversed(targets) if e.get("role") in TEXT_ROLES), None)
                if known is not None:
                    self._focus = known
            elif v in ("el_press", "click", "double") or focus_key:
                # A text field keeps focus once clicked; a button may open a
                # dialog whose default button takes it.
                el = a.get("element") if v == "el_press" else (targets[0] if targets else None)
                self._focus = el if el and el.get("role") in TEXT_ROLES else None
            else:
                self._focus = None
        if v in ("click", "double"):
            hit = targets[0] if targets else None
        elif v in ("move", "scroll") and "x" in a:
            hit = self._hit(a["x"], a["y"])
        else:
            hit = None
        if not keeps_app(cmd, hit, focus_before, held, self.clicks_keep_app()):
            self._plan_app = None
        plan = {"targets": targets, "held": held, "app": app}
        if self._send_context is not None and self._assess_takes_send_context():
            plan["send_context"] = self._send_context
        return plan

    def _assess_takes_send_context(self) -> bool:
        """Keep older monkeypatched assess() signatures working: only pass the
        explicit-send context when the gate's assess() accepts it."""
        try:
            params = inspect.signature(self.gate.assess).parameters.values()
        except (TypeError, ValueError):
            return False
        return any(p.name == "send_context" or p.kind == inspect.Parameter.VAR_KEYWORD for p in params)

    async def _let_go_before_exit(self, why: str) -> None:
        """A run is ending (done, early done, max turns, timeout, an
        interrupt, an error or a cancel) with the mouse button still down.
        Letting go where the pointer is would fire the control under it: move
        back to where the button went down and let go there first, even after
        a stop. Best effort: if the move does not run, the button stays down."""
        if self._held_at is None:
            return
        frame = self.ring.newest()
        release = parse_line("release mouse")
        if frame is None or not isinstance(release, Command):
            return
        now = self.clock.now()
        timing = ActionTiming(0, 0, f"release mouse  [{why}]", frame.t, now, now, now, now)
        self._releasing = True
        try:
            await self._release_where_pressed(release, timing, frame)
        finally:
            self._releasing = False

    async def _let_go_bounded(self, why: str) -> None:
        """`_let_go_before_exit` within LET_GO_TIMEOUT_S, for a run or a
        batch that is ending on an error, a cancel or a closed connection.
        When the move back stalls (a slow client), the release still goes
        out after it: the client runs lines in order, so it lets go where the
        move left the pointer, not over the control the drag ended on."""
        try:
            async with asyncio.timeout(LET_GO_TIMEOUT_S):
                await self._let_go_before_exit(why)
        except BaseException:
            pass  # best effort; held input is released after this either way
        if self._moving_back:
            self._moving_back = False
            try:
                async with asyncio.timeout(1):
                    await self._release_after_stalled_move()
            except BaseException:
                pass

    async def _release_after_stalled_move(self) -> None:
        """Send `release mouse` without waiting for it to run. Commands run
        in this process here, so a move back cannot stall: nothing to do."""

    async def _release_where_pressed(self, release: Command, timing: ActionTiming, frame: Frame) -> None:
        """A refused `release mouse` still leaves the button down, and letting
        go where the pointer is (Stop and Esc twice release every held
        button) would fire the control under it. Move back to where the
        button went down and let go there, only once the move ran: dragging
        off a control before letting go cancels it. Both lines skip the gate:
        they undo a press the gate allowed."""
        at, self._held_at = self._held_at, None
        if at is None:
            return
        back = parse_line(f"move {at[0]} {at[1]}", width=frame.width, height=frame.height)
        if not isinstance(back, Command):
            return
        self._pointer_at = at
        for c in (back, release):
            done = asyncio.get_running_loop().create_future()
            done.set_result(Verdict("allow", "release where pressed (the release was refused)"))
            now = self.clock.now()
            t = ActionTiming(
                timing.turn, timing.index, f"{c.raw}  [release where pressed]", timing.frame_t, now, now, now, now
            )
            self._moving_back = c is back  # stays set if the move stalls and is cancelled
            await self._dispatch(c, t, frame, done)
            self._moving_back = False
            ran = (
                self.timings
                and self.timings[-1] is t
                and t.extra.get("verdict") == "allow"
                and not t.extra.get("error")
            )
            if not ran:
                # Not let go here, where the drag got to: releasing held
                # input (the executor, or the client's own stop) takes the
                # button back to where it went down first.
                self.print(f"  {c.raw} did not run: held input is let go where the button went down")
                return

    def _snap(self, cmd: Command) -> Command:
        """`point X Y` on an element of this turn's table becomes `point #N`:
        the client then flies to the element's exact frame (re-read when it
        runs) instead of the model's pixel guess. The smallest element under
        the point wins; with none, the pixel point stays."""
        table = self.table
        if table is None or cmd.verb != "point_at":
            return cmd
        x, y = cmd.args["x"], cmd.args["y"]
        hits = [
            (el["w"] * el["h"], n, el)
            for n, el in table.elements.items()
            if el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"]
        ]
        if not hits:
            return cmd
        _, n, el = min(hits, key=lambda h: (h[0], h[1]))
        label = cmd.args.get("label") or element_name(el)[:MAX_LABEL_CHARS]
        line = f"point #{n}" + (f" {quote(cmd.args['label'])}" if cmd.args.get("label") else "")
        return Command(
            "el_point",
            {"el": n, "element": el, "table": table.table, "label": label},
            line,
            cmd.index,
            source=cmd.as_written,
        )

    def _stopping(self) -> bool:
        """The kill switch or an interrupt is set, outside the move back and
        release that let go of a held mouse button (those run after a stop)."""
        return (self.killswitch.stopped or self.interrupted.is_set()) and not self._releasing

    def _skip_stopped(self, cmd: Command, timing: ActionTiming, held: set[str] | None = None) -> None:
        """The run stopped while this line waited for the gate (the decider,
        or the user's answer): it is not sent. Not a failure or a denial, so
        an interrupt stays an interrupt and does not become a stop. `held` is
        the gate's held keys before this line's finalize."""
        timing.dispatched_t = self.clock.now()
        timing.extra["skipped"] = "interrupted"
        if held is not None and held != self.gate.held:
            # finalize counted a hold (or a release) that never reached the OS.
            self.gate.held.clear()
            self.gate.held.update(held)
        if cmd.verb in MUTATING and self._turn_actions and self._turn_actions[-1] == cmd.as_written:
            self._turn_actions.pop()  # _repeats recorded a line that never ran
        if cmd.verb in draw.ALL_DRAW_VERBS:
            self.draw_budget.release(cmd)
        if cmd.verb == "hold" and cmd.args.get("key") == "mouse":
            self._planned_held.discard("mouse")  # the button never went down
        self._not_run(cmd)
        self.confirmed.append(f"{cmd.as_written} (skipped: interrupted)")
        self.print(f"  SKIPPED {cmd.raw}: stopped before it was sent")
        self._log("stop_skipped", line=cmd.raw)
        self._finish_timing(timing)

    async def _finalize(self, cmd: Command, assessed: Verdict) -> Verdict:
        """gate.finalize. In the CLI the user answers a confirmation at the
        terminal, and the input monitor sees those keys: while the prompt is
        open they are the answer, not a takeover (`interrupt`)."""
        confirm = self.gate.confirm
        if confirm is None or self.cfg.app_client:
            return await self.gate.finalize(cmd, assessed)

        async def answered(c: Command, v: Verdict) -> bool:
            return await self._ask_terminal(confirm, c, v)

        self.gate.confirm = answered
        try:
            return await self.gate.finalize(cmd, assessed)
        finally:
            self.gate.confirm = confirm

    async def _ask_terminal(self, confirm, c: Command, v: Verdict) -> bool:
        """One terminal confirmation (the gate's, or `_ask_to_adopt`'s). While
        it is open the keys the user types are the answer, not a takeover."""
        self._answering = True
        self._asked_t = time.monotonic()
        try:
            if self.front_app is not None:
                # Every prompt records the app in front again (an approved
                # click may have brought another app forward since the
                # last one), unless that is the app the user answered the
                # last prompt in: then the terminal is still in front and
                # the target recorded before stays. Not readable: no
                # target, and the next keyboard line is refused.
                front = await asyncio.to_thread(self.front_app.front_pid)
                if front is None or front != self._answered_in:
                    self._refocus_target = front
                    self._target_pending = False
            ok = await confirm(c, v)
        finally:
            self._answering = False
            self._answered_t = time.monotonic()
            if self.front_app is not None:
                self._refocus_due = True
                self._answered_in = None
        if self.front_app is not None:
            self._answered_in = await asyncio.to_thread(self.front_app.front_pid)
        return ok

    async def _ask_to_adopt(self, cmd: Command, pid: int) -> str | None:
        """A click is pending and an app that is neither the old target nor
        the terminal is in front: it may be the app the click brought, or one
        that came forward on its own (a Gatekeeper or update dialog). Ask the
        user, through the terminal prompt, before typing into it. Returns None
        on a yes (the prompt re-recorded the target and the app answered in,
        as any prompt does), else the reason the line is refused: no terminal
        prompt here, an unreadable bundle id, a system agent on the floor list
        (`ADOPT_NEVER`, refused without asking), or a no."""
        confirm = self.gate.confirm
        if confirm is None or self.cfg.app_client or self.front_app is None:
            return "adopt_cannot_ask"
        bundle = await asyncio.to_thread(self.front_app.bundle_id, pid)
        if bundle is None:
            return "adopt_bundle_unknown"
        if bundle.lower() in ADOPT_NEVER:
            self._log("refocus", line=cmd.verb, result="adopt_never", bundle=bundle)
            return "adopt_never"
        name = await asyncio.to_thread(self.front_app.app_name, pid) or bundle
        verdict = Verdict("confirm", reason=f'the click brought "{name}" ({bundle}) forward; type into it?')
        self._log("refocus", line=cmd.verb, result="adopt_ask", bundle=bundle)
        # The prompt records the app in front when it opens as the target, as
        # every prompt does. Only an explicit yes that still names this app
        # may keep it: on a no, a timeout, EOF, Ctrl+C, an exception, or a
        # yes after the app in front changed (`adopt_changed`), the target
        # is dropped. A refusal can become "skipped: interrupted" (mouse input
        # while answering) and the run goes on: the next keyboard line before
        # a new prompt must then be refused (`no_target`), never sent to it.
        adopted = False
        try:
            if not await self._ask_terminal(confirm, cmd, verdict):
                return "adopt_declined"
            target, answered_in = self._refocus_target, self._answered_in
            if self._target_pending or target != pid or answered_in is None or target == answered_in:
                return "adopt_changed"
            adopted = True
            return None
        finally:
            if not adopted:
                self._refocus_target = None
                self._target_pending = False
                self._log("refocus", line=cmd.verb, result="adopt_target_dropped")

    async def _refocus(self, cmd: Command) -> str | None:
        """Issue #236: before the first keyboard line after a terminal
        confirmation, bring the target app back to the front and check it is
        frontmost. Returns TARGET_NOT_IN_FRONT when it cannot (the line must
        not be sent), else None. Also refused: no target (the frontmost app
        could not be read) and a target that is the app the user answered in
        (the terminal was in front when the prompt opened), since typing
        there is what this guards against; the app the user answered in
        could not be read (the terminal check cannot be made); a third app
        in front, neither the target nor the app the user answered in, when
        no click is pending (a dialog that came forward on its own), or
        unreadable. With a pending target (`_retarget`: a click left the
        terminal in front): the terminal or the old target in front is
        refused (the click brought nothing that can be confirmed), and any
        other app in front is adopted as the target only after the user says
        yes at a terminal prompt (`_ask_to_adopt`; system agents and an
        unreadable bundle id are refused without asking). On success the target is kept in `_send_to`
        for `_still_in_front`."""
        if not self._refocus_due or self.front_app is None or not sends_keys(cmd) or self._stopping():
            return None
        target, answered_in = self._refocus_target, self._answered_in
        if target is None or answered_in is None or target == answered_in:
            if target is None:
                result = "no_target"
            elif answered_in is None:
                result = "answered_in_unknown"
            else:
                result = "target_is_terminal"
            return self._refuse_keys(cmd, result)
        front = await asyncio.to_thread(self.front_app.front_pid)
        if self._target_pending:
            if front is None or front == answered_in:
                return self._refuse_keys(cmd, "pending_terminal_in_front")
            if front == target:
                return self._refuse_keys(cmd, "pending_old_target_in_front")
            why = await self._ask_to_adopt(cmd, front)
            if why is not None:
                return self._refuse_keys(cmd, why)
            if self._stopping():
                return None  # stopped during the ask: the stop check skips the line
            # A yes for this app: the ask recorded it as the target (clearing
            # pending) and the app the user answered in.
            target, answered_in = self._refocus_target, self._answered_in
            front = await asyncio.to_thread(self.front_app.front_pid)
            if front != target and front != answered_in:
                return self._refuse_keys(cmd, "other_app_in_front")
            self._log("refocus", line=cmd.verb, result="adopted")
        elif front != target and front != answered_in:
            return self._refuse_keys(cmd, "other_app_in_front")
        how = await asyncio.to_thread(bring_to_front, self.front_app, target)
        self._log("refocus", line=cmd.verb, result="ok" if how else "not_in_front", via=how)
        if not how:
            return self._refuse_keys(cmd, None)
        self._refocus_due = False
        self._send_to = target
        return None

    async def _still_in_front(self, cmd: Command) -> str | None:
        """Issue #236: right before a refocused keyboard line is sent, read
        the front app once more. Another app may have come forward during or
        after the activation (a late window from an earlier click): refused,
        TARGET_NOT_IN_FRONT. No refocus for this line: None."""
        target = self._send_to
        if target is None or self.front_app is None:
            return None
        front = await asyncio.to_thread(self.front_app.front_pid)
        if front == target:
            return None
        self._refocus_due = True
        return self._refuse_keys(cmd, "moved_before_send")

    def _refuse_keys(self, cmd: Command, result: str | None) -> str:
        if result is not None:
            self._log("refocus", line=cmd.verb, result=result)
        self.print(f"  REFUSED {cmd.verb} line: {TARGET_NOT_IN_FRONT}")
        return TARGET_NOT_IN_FRONT

    async def _retarget(self, cmd: Command) -> None:
        """Issue #236: an approved line that may bring another app forward (a
        click, `open`) ran after a prompt and before any keyboard line. Wait
        briefly for the front app to change from the one the user answered
        in, and record it as the target, so a keyboard line after the user
        goes back to the terminal is sent to that app, not to the app
        recorded at the prompt. Still the terminal when the wait ends: the
        target is pending (the app the click brings may come later; see
        `_refocus`). Not readable: no target (the keyboard line is refused). The app the
        user answered in unknown: nothing to compare with, so no retarget
        (the keyboard line is refused in `_refocus`)."""
        if not self._refocus_due or self.front_app is None or sends_keys(cmd) or not moves_focus(cmd):
            return
        if self._answered_in is None:
            return
        front = await asyncio.to_thread(self._front_after_line)
        if front is None or front != self._answered_in:
            self._refocus_target = front
            self._target_pending = False
            self._log("refocus", line=cmd.verb, result="retarget" if front is not None else "no_target")
        else:
            # A second click that leaves the terminal in front re-arms pending
            # from this click (log only).
            result = "pending_rearmed" if self._target_pending else "pending"
            self._target_pending = True
            self._log("refocus", line=cmd.verb, result=result)

    def _front_after_line(self) -> int | None:
        assert self.front_app is not None
        front = None
        for i in range(max(1, round(RETARGET_WAIT_S / RETARGET_POLL_S))):
            if i:
                time.sleep(RETARGET_POLL_S)
            front = self.front_app.front_pid()
            if front is not None and front != self._answered_in:
                return front
        return front

    async def _dispatch(
        self,
        cmd: Command,
        timing: ActionTiming,
        frame: Frame,
        assessment: asyncio.Task | None = None,
        plan: dict | None = None,
    ) -> None:
        """Gate and run one line. `plan` is the `_plan(cmd)` the caller made
        for `assessment`; a fast line checked again gets the same keywords."""
        if self._stopping():
            self._not_run(cmd)
            self.confirmed.append(f"{cmd.as_written} (skipped: interrupted)")
            if assessment is not None:
                assessment.cancel()
            return
        self._turn_verbs.add(cmd.verb)
        if cmd.verb in STEP_VERBS:
            timing.extra["step"] = {"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}
            self._last_step_info = {**timing.extra["step"], "ok": False}
        if self.refuses(cmd):
            self._refuse(cmd, timing, assessment)
            return
        if "draw_checked" not in timing.extra and self.refuses_draw(cmd, timing, assessment):
            return
        if "stroke_checked" not in timing.extra and self.skips_past_stroke_limit(cmd, timing, assessment):
            return
        step_blocked = False
        if cmd.verb in MUTATING:
            step_blocked = self._step_blocked(cmd)
            repeated = self._repeats(cmd)
        else:
            repeated = False
        if repeated or step_blocked:
            self._not_run(cmd)
            if assessment is not None:
                assessment.cancel()
            # Close the client's pending check without asking or posting the action.
            await self.gate.finalize(cmd, Verdict("deny", "repeated action"))
            timing.dispatched_t = self.clock.now()
            timing.extra["verdict"] = "deny"
            timing.extra["repeat_skipped"] = True
            if step_blocked:
                timing.extra["step_blocked"] = True
            self._repeat_blocked.append("type [redacted]" if cmd.verb in ("type", "el_type") else cmd.as_written)
            self.confirmed.append(f"{cmd.as_written} (skipped: the same action already ran in the last two turns)")
            self.print(f"  SKIPPED {cmd.raw}: repeated")
            self._log("repeat_skipped", line=cmd.raw, step_blocked=step_blocked)
            if step_blocked:
                self._record_action_failure(cmd, "repeated action: third identical attempt blocked")
                self.feedback.append(
                    f"{action_label(cmd)} was skipped: it already failed twice at the same target, so a third "
                    "identical attempt is not allowed. Change method (use an element like press #N or type #N, "
                    "the keyboard, or another control), or use say to escalate."
                )
            self._finish_timing(timing)
            return
        if cmd.verb == "open" and (key := link_key(cmd.args["text"])) and key in self._opened_links:
            if timing.turn - self._opened_links[key] <= DUPLICATE_OPEN_TURNS:
                self._not_run(cmd)
                if assessment is not None:
                    assessment.cancel()
                await self.gate.finalize(cmd, Verdict("deny", "already opened"))
                timing.dispatched_t = self.clock.now()
                timing.extra["verdict"] = "deny"
                timing.extra["repeat_skipped"] = True
                timing.extra["duplicate_open"] = True
                self.confirmed.append(f"{cmd.as_written} (skipped: this link was already opened)")
                self.feedback.append(
                    f"{cmd.as_written} was skipped: you already opened that link in this task. Do not open it "
                    "again; look at the current screenshot, wait for the page to load, or use the page's own controls."
                )
                self._record_action_failure(cmd, "already opened that link")
                self.print(f"  SKIPPED {cmd.raw}: link already opened")
                self._log("duplicate_open_skipped", line=cmd.raw)
                self._finish_timing(timing)
                return
        self._showed = True
        if cmd.verb == "inspect":
            self._inspected = True
        cmd = self._snap(cmd)
        if cmd.verb == "point":
            if assessment is not None:
                assessment.cancel()  # each line the pointer returns is gated on its own
            await self._point(cmd, timing, frame)
            return
        # A note belongs to the task at dispatch, even if the active task
        # changes while we wait for the client to accept the command. A CLI
        # run keeps its notes on its own task (note_task_id).
        note_task_id: int | None = None
        if cmd.verb == "note":
            if self.note_task_id is not None:
                note_task_id = self.note_task_id
            else:
                active = self.tasks.active()
                note_task_id = active.id if active else None
        if cmd.verb == "task":
            self._task_cmd(cmd)
        elif cmd.verb == "say":
            self.print(f'say: "{cmd.args["text"]}"')
            self.said.append(cmd.args["text"])
        elif cmd.verb in ("answer", "el_answer"):
            self.print(f"answer: {len(cmd.args['text'])} chars")
            self.said.append(cmd.args["text"])
        elif cmd.verb == "inspect":
            self._inspect(cmd, frame)
        elif cmd.verb == "done":
            self._done_summary = cmd.args["text"] or "done"

        if assessment is None:
            context = self._risk_context()
            plan = self._plan(cmd)
            assessment = asyncio.ensure_future(self.gate.assess(cmd, frame, context, **plan))
        mouse = cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse"
        hold_at = self._hold_points.pop(id(cmd), None) if mouse and cmd.verb == "hold" else None
        held = set(self.gate.held)  # restored if a stop skips this line after finalize
        if mouse and cmd.verb == "hold" and hold_at is None:
            # With no known point, a refused release could not move back to
            # where the button went down: refuse the hold instead.
            assessment.cancel()
            verdict = Verdict("deny", "hold mouse needs a move or click first, so a refused release can let go safely")
            self.feedback.append(
                f"{cmd.as_written} refused: move the pointer to the start point first (move X Y), then hold mouse."
            )
        else:
            verdict = await self._finalize(cmd, await assessment)
        timing.extra["verdict"] = verdict.action
        if verdict.action == "deny":
            timing.extra["not_confirmed"] = verdict.reason.endswith(" (not confirmed)")
        if verdict.fast:
            timing.extra["risk_backend"] = verdict.backend
        if verdict.risk is not None:
            timing.extra["risk"] = round(verdict.risk, 3)
            timing.extra["risk_ms"] = round(verdict.decision_ms or 0, 1)
            timing.extra["risk_backend"] = verdict.backend
        if verdict.action == "deny":
            if cmd.verb in draw.ALL_DRAW_VERBS:
                self.draw_budget.release(cmd)
            timing.dispatched_t = self.clock.now()
            self.confirmed.append(f"{cmd.as_written} (denied: {verdict.reason})")
            self.print(f"  DENIED {cmd.raw}: {verdict.reason}")
            self._finish_timing(timing)
            lets_go = cmd.verb == "release" and (
                cmd.args.get("key") == "mouse" or (cmd.args.get("key") == "all" and self._held_at is not None)
            )
            if lets_go:
                await self._release_where_pressed(cmd, timing, frame)
            elif mouse and cmd.verb == "hold":
                self._planned_held.discard("mouse")  # the button never went down
            self._not_run(cmd)  # the planned focus never happened
            self._stop_on_refused(cmd, f"{cmd.verb} denied")  # after the let-go above, which a stop would skip
            return
        self._send_to = None
        refocus_error = await self._refocus(cmd)
        if self._stopping():
            # Stopped while the gate ran (a decider call, a confirmation):
            # a stopped run sends nothing more.
            self._skip_stopped(cmd, timing, held)
            return
        refocus_error = refocus_error or await self._still_in_front(cmd)
        changes0 = getattr(self.ring, "changes", None)  # counted, not timed: see _settle
        seq0 = getattr(self.ring, "seq", None)
        if refocus_error:
            res = ExecResult(cmd, error=refocus_error)
        else:
            res = await self.executor.execute(
                replace(cmd, args={**cmd.args, "ax_only": True}) if verdict.fast else cmd, frame
            )
        if res.error == STOPPED_BEFORE_SEND:
            self._skip_stopped(cmd, timing, held)  # the sink saw the stop before it posted
            return
        if verdict.fast and res.error and res.error.startswith(AX_FOCUS_FAILED):
            # The fast path assumed AX focus. The field refused it, and the
            # client did not fall back to a click or keys at the element's
            # centre (`ax_only`). Check the line the normal way (the decider,
            # and the user if it asks), then send it without the flag.
            self.print(f"  {cmd.raw}: AX focus failed, checking it the normal way")
            self._log("fast_path_fallback", line=cmd.raw)
            context = self._risk_context()
            again = await self.gate.assess(cmd, frame, context, allow_fast=False, **(plan or {}))
            verdict = await self._finalize(cmd, again)
            timing.extra["verdict"] = verdict.action
            timing.extra["risk_backend"] = verdict.backend
            if verdict.risk is not None:
                timing.extra["risk"] = round(verdict.risk, 3)
            if verdict.action == "deny":
                timing.extra["not_confirmed"] = verdict.reason.endswith(" (not confirmed)")
                res = ExecResult(cmd, error=f"denied: {verdict.reason}")
            elif self._stopping():
                self._skip_stopped(cmd, timing, held)  # stopped during the re-check: no re-send
                return
            elif refocus_error := await self._refocus(cmd):  # the re-check may have asked
                res = ExecResult(cmd, error=refocus_error)
            elif self._stopping():
                self._skip_stopped(cmd, timing, held)
                return
            elif refocus_error := await self._still_in_front(cmd):
                res = ExecResult(cmd, error=refocus_error)
            else:
                res = await self.executor.execute(cmd, frame)
                if res.error == STOPPED_BEFORE_SEND:
                    self._skip_stopped(cmd, timing, held)
                    return
        timing.dispatched_t = res.posted_t if res.posted_t is not None else self.clock.now()
        if may_move_focus(cmd, res.error, self._posted_to_client(timing)):
            self._note_focus_moved()
            self._focus_moved_turn = timing.turn
        if res.error is None:
            await self._retarget(cmd)
        if mouse and res.error is None:
            self._held_at = hold_at if cmd.verb == "hold" else None
        elif cmd.verb == "release" and cmd.args.get("key") == "all" and res.error is None:
            self._held_at = None
        if cmd.verb in MUTATING:
            # The settle wait is for the last line sent, failed or not; the
            # no-change check is for the last line that succeeded (#263): its
            # post time, seq and change count always describe that one line.
            self._mutation_serial += 1
            self._last_dispatch_t = timing.dispatched_t
            self._last_dispatch_client_t = res.posted_client_t
            if res.error is None:
                self._actions_ok += 1
                self._last_mutating_cmd, self._changes_at_mutation = cmd, changes0
                self._seq_at_mutation = seq0
                self._last_posted_client_t = res.posted_client_t
                step = {"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}
                timing.extra["step"] = step
                self._executed_steps.append(step)
                if self._last_step_info is not None:
                    self._last_step_info = {**step, "ok": True}
            else:
                # A mutating line that did not run (client refusal or failure)
                # is not progress: a later standalone `done` with nothing
                # visible since must not pass as verified success. A screen
                # change after it (e.g. a stale_target replan) clears it. The
                # last successful action's tracking is left untouched (#263).
                self._no_change_pending = True
                self._failed_mark = (changes0, seq0)
                code = res.error.split(":", 1)[0].strip() if isinstance(res.error, str) else ""
                self._record_action_failure(
                    cmd,
                    f"{cmd.verb} failed: {res.error}",
                    retry_block=code not in CLIENT_REFUSAL_CODES,
                )
        elif res.error is None and cmd.verb in ("answer", "el_answer"):
            self._answer_shown = True
        elif res.error is None and self._last_step_info is not None:
            self._last_step_info = {**self._last_step_info, "ok": True}
        status = "ok" if res.error is None else f"error: {res.error}"
        if self.cfg.dry_run and res.events:
            status = "ok, simulated"
        if verdict.action == "confirm":
            status += ", would ask user" if self.cfg.dry_run else ""
        self.confirmed.append(f"{cmd.as_written} ({status})")
        self._report(cmd, res.events, verdict, timing)
        if cmd.verb == "note" and res.error is None:
            self.tasks.note_for(note_task_id, cmd.args["text"])
        if cmd.verb == "open" and res.error is None:
            # A URL names a resource, not the browser or mail app that handles it.
            key = link_key(cmd.args["text"])
            browser = cmd.args.get("browser")
            if key is not None:
                self._opened = None
                self._opened_links[key] = timing.turn
                if browser:
                    # Drive opens the link in the named browser and brings it
                    # front: done must wait until that browser is in front.
                    self._opened = res.opened_app or browser
            else:
                self._opened = res.opened_app or cmd.args["text"]
            if self._named_target is not None and self._open_reaches_target(cmd):
                self._target_opened = True
                self._target_opened_t = time.monotonic()
                self._target_opened_turn = timing.turn
                cmd_id = timing.extra.get("cmd_id")
                if isinstance(cmd_id, str) and cmd_id.startswith("c_") and cmd_id[2:].isdigit():
                    self._target_opened_serial = int(cmd_id[2:])
            if self.cfg.background and res.opened_kind == "app":
                # Background never brings an app forward, so the next
                # screenshot still shows the old app in front. Without this a
                # model opened the app again and again ("switch to safari"
                # repeated for 23 s, public benchmark).
                self.feedback.append(BACKGROUND_OPENED.format(line=cmd.as_written))
            elif self.cfg.background and res.opened_kind in ("url", "draft"):
                # The same for a link: Brave (or the default browser) opens
                # behind the front window, and the model reopened the link
                # instead of waiting or asking the user to bring it forward.
                self.feedback.append(BACKGROUND_OPENED_LINK.format(line=cmd.as_written))
        if res.error:
            timing.extra["error"] = res.error
            self._not_run(cmd)
            if cmd.verb in draw.ALL_DRAW_VERBS:
                self.draw_budget.release(cmd)  # not on screen: its kept slot is free
            self.feedback.append(f"{cmd.as_written} failed: {res.error}")
            if cmd.verb in MUTATING:
                self.feedback.append(
                    "Do not repeat that action: re-observe the screen first (press escape to dismiss any dialog "
                    "or menu), then change method or use say to escalate."
                )
            self._stop_on_refused(cmd, f"{cmd.verb} failed: {res.error}")
        self._finish_timing(timing)

    def _stop_on_refused(self, cmd: Command, why: str) -> None:
        # A release counts too: a declined `release mouse` lets go where the
        # button went down, not where the plan dropped it.
        if self.stops_on_refused_line and (cmd.verb in MUTATING or cmd.verb == "release"):
            self.killswitch.trigger(why)

    async def _point(self, cmd: Command, timing: ActionTiming, frame: Frame) -> None:
        """Hand one instruction to the pointer lane; gate and run each line it returns."""
        timing.extra["verdict"] = "allow"
        if self.pointer is None:
            timing.dispatched_t = self.clock.now()
            timing.extra["error"] = "no_pointer"
            self.confirmed.append(f"{cmd.raw} (error: no pointer lane)")
            self.feedback.append(
                "point is unavailable here: it needs RASHY_POINTER and a client with a target app. "
                "Use click/move/scroll lines instead."
            )
            self._finish_timing(timing)
            return
        sub_index = 0

        async def dispatch(line: str) -> bool:
            nonlocal sub_index
            if self.killswitch.stopped or self.interrupted.is_set():
                return False
            f = self.ring.newest() or frame
            sub = parse_line(line, width=f.width, height=f.height)
            if not isinstance(sub, Command) or sub.verb == "point":
                return False
            sub_index += 1
            now = self.clock.now()
            t = ActionTiming(timing.turn, timing.index, f"{line}  [point {sub_index}]", f.t, now, now, now, now)
            self.print(f"  point -> {line}")
            try:
                await self._dispatch(sub, t, f)
            except Exception:
                # The pointer lane may swallow it (Dexter's sender does): a
                # line that raised is a failed line, so the run stops.
                if self.stops_on_refused_line:
                    self.killswitch.trigger(f"{line} inside {cmd.raw} failed with an error")
                raise
            last = self.timings[-1] if self.timings else None
            ok = last is t and t.extra.get("verdict") != "deny" and not t.extra.get("error")
            if not ok and self.stops_on_refused_line:
                self.killswitch.trigger(f"{line} inside {cmd.raw} was denied or failed")
            return ok

        instruction = cmd.args["text"]
        self.print(f"point: {instruction!r} -> {self.pointer.name}")
        result = await self.pointer.point(
            instruction,
            frames=self.ring,
            dispatch=dispatch,
            should_stop=lambda: self.killswitch.stopped or self.interrupted.is_set(),
            stop_after_press=self.cfg.dry_run,
        )
        timing.dispatched_t = self.clock.now()
        summary = result.summary()
        self.print(f"  {summary}")
        self.confirmed.append(f"{cmd.raw} ({summary})")
        if result.status not in ("done", "pressed"):
            self.feedback.append(f"{cmd.raw} ended: {result.status} {result.detail}".strip())
        if result.status in ("error", "stopped"):
            timing.extra["error"] = f"point_{result.status}"
        self._log(
            "point",
            instruction=instruction,
            status=result.status,
            detail=result.detail,
            steps=result.steps,
            step_ms=[round(v, 1) for v in result.step_ms],
            inference_ms=[round(v, 1) for v in result.inference_ms],
            setup_ms=round(result.setup_ms, 1),
            first_press_ms=result.first_press_ms,
            lines=result.lines,
        )
        self.last_point = result
        self._finish_timing(timing)

    def _report(self, cmd: Command, events: list[OSEvent], verdict: Verdict, timing: ActionTiming) -> None:
        gate = verdict.action
        if verdict.risk is not None:
            gate += f" risk={verdict.risk:.2f} ({verdict.backend}, {verdict.decision_ms:.0f} ms)"
        if verdict.fast or verdict.action == "confirm":
            gate += f" [{verdict.reason}]"
        evs = " ".join(e.describe() for e in events if e.kind != "sleep")
        if self.cfg.show_events and evs:
            prefix = "would post" if self.cfg.dry_run else "posted"
            self.print(f"  {prefix}: {evs}")
        self.print(f"  gate: {gate} | {timing.format()}")

    def _finish_timing(self, timing: ActionTiming) -> None:
        self.timings.append(timing)

    def _task_cmd(self, cmd: Command) -> None:
        op = cmd.args["op"]
        if op == "add":
            t = self.tasks.add(cmd.args["text"])
            if self.note_task_id is not None and t.status == "active":
                self.note_task_id = t.id
            self.feedback.append(f"task #{t.id} added ({t.status})")
        elif op == "activate":
            ok = self.tasks.activate(cmd.args["id"])
            if self.note_task_id is not None and ok:
                self.note_task_id = ok.id
            self.feedback.append(f"task #{cmd.args['id']} {'activated' if ok else 'not found'}")
        elif op == "done":
            ok = self.tasks.done(cmd.args["id"])
            self.feedback.append(f"task #{cmd.args['id']} {'done' if ok else 'not found'}")

    def _inspect(self, cmd: Command, frame: Frame) -> None:
        """Crop the region from the newest frame for the next turn, plus AX info."""
        from io import BytesIO

        from PIL import Image

        a = cmd.args
        left, top = max(0, a["x"]), max(0, a["y"])
        right, bottom = min(frame.width, a["x"] + a["w"]), min(frame.height, a["y"] + a["h"])
        if right <= left or bottom <= top:
            self.feedback.append("inspect failed: region outside the screenshot")
            return
        box = (left, top, right, bottom)
        try:
            img = Image.open(BytesIO(frame.jpeg))
            crop = img.crop(box)
            scale = min(4.0, 640 / max(crop.width, crop.height, 1))
            if scale > 1:
                crop = crop.resize((int(crop.width * scale), int(crop.height * scale)))
            buf = BytesIO()
            crop.convert("RGB").save(buf, "JPEG", quality=80)
            self.extra_images.append(
                Frame(jpeg=buf.getvalue(), width=crop.width, height=crop.height, t=frame.t, label=f"inspect {box}")
            )
        except Exception as exc:
            self.feedback.append(f"inspect failed: {exc}")
            return
        if self.ax_chain and frame.display is not None:
            # The right and bottom edges are exclusive. Mapping uses pixel centers.
            gx, gy = Mapping.for_frame(frame).to_global((left + right - 1) / 2, (top + bottom - 1) / 2)
            try:
                chain = self.ax_chain(gx, gy)
            except Exception:
                chain = []
            if chain:
                self.feedback.append(f"AX at inspect {box} center: " + " < ".join(e.label() for e in chain[:3]))

    # -------------------------------------------------------------- app watch
    async def _watch_app_response(self, timing: ActionTiming) -> None:
        if timing.dispatched_t is None:
            return
        f = await self.ring.wait_change_after(timing.dispatched_t, self.cfg.app_response_timeout_s)
        if f is not None:
            timing.app_response_t = f.t
            timing.extra["app_frame_seq"] = f.seq

    # ------------------------------------------------------------------- turn
    async def _wait_frames(self) -> str | None:
        """While the client holds screen frames, no turn starts: the newest
        frame is from before the hold and may be stale. Once frames flow
        again, wait for one newer than the hold. Returns the reason when the
        run gives up (frames_held_max_s, or a stop)."""
        held = self.frames_held() if self.frames_held else None
        if held is None:
            frame = self.ring.newest()
            if self.frame_ready is None or frame is None or self.frame_ready(frame):
                return None
        reason, since = held or ("waiting for a fresh frame after capture resumed", self.clock.now())
        self.print(f"waiting: the app is holding screen frames ({reason})")
        self._log("frames_held", reason=reason)
        deadline = self.clock.now() + self.cfg.frames_held_max_s
        while self.frames_held and (held := self.frames_held()) is not None:
            reason, since = held
            if self.clock.now() >= deadline or self.killswitch.stopped:
                return reason
            await asyncio.sleep(0.1)
        # A clear just before the deadline still gets a fair wait. A session
        # knows which generation a frame belongs to, even across clock ties
        # or a restarted capture sequence; other callers keep the time check.
        fresh = await self.ring.wait_for(
            lambda f: (
                self.killswitch.stopped
                or (
                    not (self.frames_held and self.frames_held())
                    and (self.frame_ready(f) if self.frame_ready else f.t > since)
                )
            ),
            max(2.0, deadline - self.clock.now()),
            poll=0.1,
        )
        return None if fresh is not None and not self.killswitch.stopped else reason

    def _frames_held_now(self) -> bool:
        frame = self.ring.newest()
        return bool(
            (self.frames_held and self.frames_held() is not None)
            or (self.frame_ready and frame is not None and not self.frame_ready(frame))
        )

    async def _turn(self, turn: int) -> tuple[int, bool]:
        """Run one planner turn. Returns (#commands, stopped_early)."""
        await self._fresh_focus(turn)
        await self._fresh_front(turn)
        if self._stopping():
            return 0, True
        frames = self.ring.latest(self.cfg.frames_per_turn)
        frame = frames[-1]
        self.draw_budget.new_turn()
        # The element table read for this frame (the client sends it just
        # after the frame); none when the client sends no tables or its newest
        # one is for another frame size.
        self.table = await self.elements.wait_for(frame.seq, frame.width, frame.height) if self.elements else None
        self._send_context = self._build_send_context()
        # A new turn: lines that move focus have run, and client_focus() reads
        # their time against the client's reports instead.
        self._client_stale = False
        self._planned_held = set(self.gate.held)
        self._plan_app = await self.front_bundle()
        table = self.table
        request_t = self.clock.now()
        obs_t = max(frame.t, frame.meta.get("verified_t", frame.t))
        # feedback clock: this request includes the frames that showed earlier effects
        for t in self.timings:
            if (
                t.app_response_t is not None
                and t.feedback_t is None
                and t.extra.get("app_frame_seq", 1 << 30) <= frame.seq
            ):
                t.feedback_t = request_t
        if self.extra_images:
            # The number of full screenshots is only known on this turn.
            zooms = ". ".join(
                f"Image {i} shows {crop.label}" for i, crop in enumerate(self.extra_images, len(frames) + 1)
            )
            self.feedback.append(
                f"Use image {len(frames)} for screen coordinates. "
                f"Zooms from the previous turn use pixel bounds (left, top, right, bottom). {zooms}."
            )
        cursor_px = self._cursor_px(frame)
        a = self.tasks.get(self.note_task_id) if self.note_task_id is not None else self.tasks.active()
        if (note := self._target_open_note()) is not None and note not in self.feedback:
            self.feedback.append(note)
        feedback = list(self.feedback)
        if self._frame_predates_last_action(frame):
            feedback.append(STALE_FRAME_NOTE)
        front = self.frontmost_app()
        parts = dict(
            task=self.task,
            frame=frame,
            front_app=front,
            turn=turn,
            max_turns=self.cfg.max_turns,
            held=self.executor.held.describe(),
            confirmed=self.confirmed,
            feedback=feedback,
            tasks_summary=self.tasks.summary(),
            notes=self.tasks.notes(a.id) if a and a.status != "done" else [],  # notes(None) includes every task
            transcript=self.transcript,
            cursor_px=cursor_px,
            hints=self.hints,
            dry_run=self.cfg.dry_run,
            space=self.space,
            elements=table.lines(self.space) if table else None,
            elements_truncated=bool(table and table.truncated),
            guide=self.cfg.guide,
            app_notes=self.app_notes.for_app(self.notes_app(front)) if self.app_notes else None,
        )
        context = build_context(**parts)
        # Private hints (the user's memory) and per-app notes reach the model but never the run log.
        logged = build_context(
            **{**parts, "hints": [h for h in self.hints if h not in self.private_hints], "app_notes": None}
        )
        self.feedback = []
        images = list(frames) + self.extra_images
        self.extra_images = []
        prompt = system_prompt(
            self.space,
            pointer=self.pointer is not None and not self.cfg.guide,
            elements=bool(table),
            guide=self.cfg.guide,
            platform=self.cfg.platform,
            language=self.cfg.language,
            app_client=self.cfg.app_client,
            open_browser=self.cfg.open_browser,
            draw=self.cfg.draw,
            draw_visible=self.cfg.draw_visible,
        )
        messages = [Message("system", prompt), Message("user", context)]
        self.print(
            f"turn {turn}: frame #{frame.seq} age {1000 * (request_t - obs_t):.0f} ms, "
            f"{frame.width}x{frame.height}, {len(frame.jpeg) // 1024} KB -> {self.provider.name}"
        )
        self._log(
            "turn",
            turn=turn,
            frame_seq=frame.seq,
            frame_t=frame.t,
            request_t=request_t,
            context=logged,
            elements=len(table) if table else 0,
        )

        parser = LineParser(width=frame.width, height=frame.height, space=self.space, elements=table if table else None)
        queue: asyncio.Queue = asyncio.Queue()
        n_cmds = 0
        watchers: list[asyncio.Task] = []

        async def dispatcher() -> None:
            while True:
                item = await queue.get()
                if item is None:
                    return
                cmd, timing, assessment, plan = item
                if self._hold is not None:
                    await self._hold.wait()  # an overlapped step_done may still end the task
                await self._dispatch(cmd, timing, frame, assessment, plan)
                if self.killswitch.stopped or timing.extra.get("skipped"):
                    continue  # the lines left in the queue are skipped as interrupted
                if cmd.verb in MUTATING and timing.extra.get("verdict") != "deny":
                    self._turn_mutated = True
                if not self.cfg.dry_run and cmd.verb in MUTATING:
                    w = asyncio.create_task(self._watch_app_response(timing))
                    watchers.append(w)
                    self._watchers.append(w)

        assessments = []
        disp_task = asyncio.create_task(dispatcher())
        replan_task = None
        replan = self.cfg.replan_check if self.cfg.replan_check is not None else not self.cfg.dry_run
        if replan and not self.cfg.guide:
            replan_task = asyncio.create_task(self._replan_watch(request_t))
        stream = self.provider.stream(messages, images=images, max_tokens=self.cfg.max_tokens)
        line_start: float | None = None
        stopped = False
        text_parts: list[str] = []

        done_queued = False
        cut = ""
        # A rejected line stops the rest of its reply: the lines after it were
        # written on the assumption that it ran (`type #7 "..."` refused, then
        # `press return` submits what the field already held). They are
        # skipped like lines after `done`; the turn goes on.
        rejected = False
        skipped: list[str] = []

        def handle(parsed: list, now: float, ls: float | None) -> None:
            nonlocal n_cmds, done_queued, rejected
            pt = getattr(self.provider, "timing", None)
            headers_t = _mono_to_session(self.clock, getattr(pt, "headers_at", None))
            for p in parsed:
                if done_queued:
                    # `done` ends the turn: lines the model wrote after it never run.
                    self.print(f"ignored after done: {p.raw}")
                    self._log("after_done", turn=turn, raw=p.raw)
                    continue
                if rejected:
                    self.print(f"skipped after a rejected line: {p.raw}")
                    self._log("after_rejected", turn=turn, raw=p.raw)
                    skipped.append(p.raw)
                    continue
                if isinstance(p, Rejected):
                    self.print(f"rejected: {p.raw!r} ({p.reason})")
                    self.feedback.append(f"rejected {p.raw!r}: {p.reason}")
                    self._log("rejected", raw=p.raw, reason=p.reason)
                    rejected = True
                    continue
                n_cmds += 1
                self._turn_commands = n_cmds  # a line went to the dispatcher: this turn is never planned again
                t = ActionTiming(
                    turn=turn,
                    index=n_cmds,
                    command=p.raw,
                    frame_t=obs_t,
                    request_t=request_t,
                    headers_t=headers_t,
                    line_start_t=ls if ls is not None else now,
                    line_done_t=now,
                )
                self.print(f"cmd {turn}.{n_cmds}  {p.raw}")
                context = self._risk_context()
                plan = self._plan(p)
                assessment = asyncio.create_task(self.gate.assess(p, frame, context, **plan))
                assessments.append(assessment)
                queue.put_nowait((p, t, assessment, plan))
                if p.verb == "done":
                    done_queued = True

        guard = StreamGuard()
        try:
            async for raw_chunk in stream:
                now = self.clock.now()
                if self.killswitch.stopped or self.interrupted.is_set():
                    stopped = True
                    break
                # Each part of the reply once, in order: a repeated or
                # reordered chunk, or a retried reply, never runs a line twice.
                chunk = guard.feed(raw_chunk)
                if guard.diverged is not None:
                    self.print(f"reply not trusted: {guard.diverged}; stopping this turn")
                    self._log("stream_diverged", turn=turn, why=guard.diverged)
                    self.feedback.append(
                        "Your reply started over with different lines after some had already run. "
                        "Look at the new screenshot and plan from there."
                    )
                    stopped = True
                    break
                if not chunk:
                    continue
                text_parts.append(chunk)
                if line_start is None and chunk.strip():
                    line_start = now
                if "\n" in chunk:
                    parsed = parser.feed(chunk)
                    handle(parsed, now, line_start)
                    line_start = now if parser.buffer.strip() else None
                else:
                    parser.feed(chunk)
            else:
                if guard.missing:
                    # A gap that was never filled: the lines after it never run.
                    self.print(f"reply incomplete: {guard.missing} chunk(s) arrived after a gap that never filled")
                    self._log("stream_gap", turn=turn, waiting=guard.missing)
                    self.feedback.append("Part of your reply was lost in transit; the lines after it did not run.")
                elif not guard.text.strip() and not self._stopping():
                    # A stream of role or usage events can end normally. Sending
                    # the screen again with command feedback would waste a turn.
                    raise ProviderError("the planner returned no text")
                elif getattr(getattr(self.provider, "timing", None), "truncated", False) and parser.buffer.strip():
                    # The reply stopped at the token limit in the middle of a
                    # line: `click 640 300` cut to `click 640 3` is a valid
                    # command the model never meant. The finished lines ran.
                    cut = parser.buffer.strip()
                    parser.buffer = ""
                    self.print(f"reply cut at the token limit: {cut[:80]!r} did not run")
                    self._log("reply_cut", turn=turn, raw=cut)
                    self.feedback.append(
                        f"Your reply was cut off at the token limit, so its last line {cut[:80]!r} did not run. "
                        "Resend that command, and keep replies shorter."
                    )
                else:
                    handle(parser.flush(), self.clock.now(), line_start)
            queue.put_nowait(None)
            await disp_task
        except (asyncio.CancelledError, Exception) as exc:
            if isinstance(exc, Exception):
                # The dispatcher re-raises its own failures here too; only the
                # stream's are the model's.
                failed = disp_task.done() and not disp_task.cancelled() and disp_task.exception() is exc
                self._model_failed = not failed
                detail = error_text(exc, limit=500)
                self.print(f"provider error: {detail[:300]}")
                self._log("provider_error", error=detail)
            children = [disp_task, *assessments, *watchers]
            for child in children:
                child.cancel()
            await asyncio.gather(*children, return_exceptions=True)
            stopped = True  # close the model stream below
            raise
        finally:
            if replan_task:
                replan_task.cancel()
            aclose = getattr(stream, "aclose", None)
            if stopped and aclose:
                try:
                    await aclose()
                except Exception:
                    pass
        pt = getattr(self.provider, "timing", None)
        ttft = None
        if pt is not None and pt.first_token_at is not None:
            ttft = (pt.first_token_at - pt.request_start) * 1000
        self._log(
            "turn_done",
            turn=turn,
            commands=n_cmds,
            text="".join(text_parts),
            prose=parser.prose[-5:],
            ttft_ms=ttft,
            input_tokens=getattr(pt, "input_tokens", None),
            output_tokens=getattr(pt, "output_tokens", None),
            repeated_chunks=guard.repeats,
            reordered_chunks=guard.reordered,
            restarts=guard.restarts,
        )
        if skipped:
            shown = "; ".join(repr(raw[:80]) for raw in skipped[:5]) + ("; ..." if len(skipped) > 5 else "")
            self.feedback.append(
                f"The {len(skipped)} line(s) after the rejected line did not run: {shown}. "
                "Look at the new screenshot and plan from there."
            )
        if n_cmds == 0 and not cut and not skipped:
            self.feedback.append("Your last reply had no valid command lines. Reply with commands only.")
            if parser.prose:
                self.print(f"model prose (ignored): {parser.prose[-1][:160]!r}")
        # App-response watchers keep running into the next turn: they only
        # fill in clocks, and the loop waits for the screen to react itself.
        # The dispatcher may have stopped after the provider's last chunk.
        return n_cmds, stopped or self.killswitch.stopped

    def _asked(self) -> bool:
        """This turn said something and did nothing else: no action, no wait,
        no pointing or inspecting, no done."""
        return "say" in self._turn_verbs and self._turn_verbs <= {"say", "note", "task"}

    def _repeats(self, cmd: Command) -> bool:
        """Record an action line; True when it should not run: the last two
        turns ran these same actions and this turn is starting a third copy."""
        i = len(self._turn_actions)
        self._turn_actions.append(cmd.as_written)
        return self._repeat_streak >= 1 and self._turn_actions == self._prev_actions[: i + 1]

    def _after_repeat(self, changes0: int | None, result: RunResult) -> bool:
        """After a turn: update the repeat streak, warn on the first repeat.
        True when the turn only tried to repeat itself again (every action
        was skipped): the run is stuck. A repeat counts only when the screen
        did not change during the turn: the same click on a wizard's Next, or
        the same scroll down a page, that keeps changing the screen is making
        progress, not stuck."""
        acts = self._turn_actions
        if not acts:
            # A refused line is never recorded as an action, so a planner that
            # keeps writing one (`press win+r` in Background mode) used to burn
            # every turn and end as max_turns with nothing sent (public #1226).
            if self._refused_turn and not self.cfg.guide:
                self._refused_streak += 1
                if self._refused_streak >= REFUSED_TURNS_LIMIT:
                    result.status = "stuck"
                    result.error = f"{REFUSED_STUCK} in {self._refused_streak} turns in a row, so nothing ran"
                    return True
            return False  # a turn without actions (say, wait) neither repeats nor resets
        self._refused_streak = 0
        # Counted, not timed: a changed frame pushed during the turn can carry
        # the same clock reading as the turn's start where the clock is coarse.
        moved = changes0 is not None and getattr(self.ring, "changes", changes0) > changes0
        if acts == self._prev_actions and not moved:
            self._repeat_streak += 1
        else:
            self._repeat_streak = 0
        self._prev_actions = list(acts)
        if self._failed_streak >= self.cfg.max_failed_actions:
            last = self._last_failure or {}
            where = f": {last.get('action')} [{last.get('rung')}]" if last.get("action") else ""
            result.status = "stuck"
            result.error = (
                f"stopped after {self._failed_streak} actions in a row failed or showed no visible change{where}; "
                "the screen is not reacting to these actions, so the task stopped instead of spinning "
                "(the latest screenshot is the evidence)"
            )[:300]
            self.print(f"stopped: {result.error}")
            self._log("failed_actions_cap", count=self._failed_streak)
            return True
        if len(self._repeat_blocked) == len(acts):
            result.status = "stuck"
            result.error = (
                "skipped a third attempt at the same actions: "
                + "; ".join(self._repeat_blocked)
                + " (retry 3 forbidden; see the latest screenshot)"
            )[:300]
            return True
        if self._repeat_streak == 1:
            self.feedback.append(
                "You wrote exactly the same actions as last turn: " + "; ".join(acts) + ". They did not finish "
                "the task. Do something different, or say what is blocking you. The same actions again will be "
                "skipped."
            )
        return False

    async def _replan_watch(self, request_t: float) -> None:
        """Mid-stream stale-plan detection: an unexpected screen change (not
        right after our own action) triggers a `needs_replan` question."""
        checked_seq = 0
        base = self.ring.newest()  # what the planner was shown
        while True:
            await asyncio.sleep(0.1)
            f = self.ring.newest()
            if f is None or not f.changed or f.t <= request_t or f.seq <= checked_seq:
                continue
            if self._last_dispatch_t is not None and f.t - self._last_dispatch_t < 1.0:
                continue
            checked_seq = f.seq
            if self._small_change(f, base):
                continue  # a caret, a counter, the pointer: not a stale plan
            if self._already_changing(f) and await self._same_elements(f, base):
                # The area that changed was already changing (a video, a
                # ticker) and accessibility sees nothing new: the plan still
                # holds, and no frame goes to a model. A change in a new area
                # always gets its frame asked about: a dialog drawn only in
                # pixels, a window of another app or a table past its caps
                # leaves the table as it was.
                self.replans_skipped += 1
                self._log("replan_skipped", frame_seq=f.seq, why="same elements, area already changing")
                continue
            plan = "; ".join(self.confirmed[-6:]) or self.task
            answers = await self._decide(
                [dq.needs_replan()], text=f"Task: {self.task}\nPlan so far: {plan}", images=[f]
            )
            if answers and (answers[0].probability or 0) >= 0.6:
                self.print(f"needs_replan p={answers[0].probability:.2f}: stopping this turn")
                self.feedback.append("The screen changed unexpectedly; re-plan from the new screenshot.")
                self.interrupt("needs_replan")
                return

    def _already_changing(self, f: Frame, margin: int = 8) -> bool:
        """True when the area that changed in `f` lies inside an area that
        already changed on its own earlier in this task. Records the area
        either way. False for a first change anywhere, or when the client
        did not say where the frame changed."""
        rect = f.meta.get("changed_rect")
        if not (isinstance(rect, list) and len(rect) == 4 and all(isinstance(v, (int, float)) for v in rect)):
            return False
        x, y, w, h = rect
        known = any(
            x >= ax - margin and y >= ay - margin and x + w <= ax + aw + margin and y + h <= ay + ah + margin
            for ax, ay, aw, ah in self._changing_areas
        )
        if not known:
            self._changing_areas = (self._changing_areas + [list(rect)])[-16:]
        return known

    async def _same_elements(self, f: Frame, base: Frame | None) -> bool:
        """True when the accessibility table read for frame `f` is the one
        this turn planned on: the same elements, names, values, places and
        states. The client reads the tree again after every frame it sends,
        so this costs a short wait (at most 200 ms), not an upload. False
        whenever it cannot tell: no table this turn (full-screen sessions
        send none), no read for this frame yet, a window that opened or
        closed, or a frame of another size."""
        planned = self.table
        if planned is None or self.elements is None or base is None:
            return False
        if f.meta.get("windows") != base.meta.get("windows") or (f.width, f.height) != (base.width, base.height):
            return False
        now = await self.elements.wait_for(f.seq, f.width, f.height, timeout=0.2)
        if now is None or now.frame_seq < f.seq:
            return False
        return now is planned or now.table == planned.table or now.elements == planned.elements

    def _small_change(self, f: Frame, base: Frame | None = None) -> bool:
        """True when the client says only a small region changed ([] = none).

        Never small when, compared with `base`, a window appeared or closed
        (the client's window count) or the captured area changed size: a
        dialog or sheet matters however few pixels it covers."""
        if base is not None and (
            f.meta.get("windows") != base.meta.get("windows") or (f.width, f.height) != (base.width, base.height)
        ):
            return False
        rect = f.meta.get("changed_rect")
        if not isinstance(rect, list):
            return False
        if not rect:
            return True
        if len(rect) != 4:
            return False
        return rect[2] * rect[3] < self.cfg.replan_min_area * f.width * f.height

    async def _settle(self) -> bool:
        """Wait (bounded) until the screen shows a reaction to our last action.
        True when a click or a Return since the last settle changed nothing on
        screen (public #624): the model is told, and a done written after it
        is not taken as done. Each mutating line is waited for once.

        A client's frame can reach the brain before the action's
        acknowledgement; when the client says when it posted the input and
        when each frame was captured, that frame counts (ring.shows_after)."""
        no_change = False
        if (
            not self.cfg.dry_run
            and self._last_dispatch_t is not None
            and self._mutation_serial != self._last_settled_serial
        ):
            self._last_settled_serial = self._mutation_serial
            changed = await self.ring.wait_change_after(
                self._last_dispatch_t, self.cfg.app_response_timeout_s, client_t=self._last_dispatch_client_t
            )
            moved = self._moved_since_mutation(self._last_posted_client_t)
            if changed is not None or moved or self._moved_since_failure():
                self._no_change_pending = False
                self._failed_mark = None
                if not self._settle_failed:
                    self._reset_action_failures()
                if self._last_mutating_cmd is not None:
                    self._screen_changed = True
            elif self._last_mutating_cmd is not None:
                cmd = self._last_mutating_cmd
                if cmd.verb == "press" and "return" in cmd.args.get("keys", []):
                    no_change = True
                    self.feedback.append(
                        f"No visible screen change after {cmd.as_written}. "
                        "In web browsers or background mode, Return may not submit the form: "
                        "try clicking the Search or Submit button or focusing the field first. "
                        "If the page is still loading, wait briefly and look again instead of repeating. "
                        "If a dialog or menu opened, press escape to dismiss it and re-observe before acting."
                    )
                elif cmd.verb in ("click", "double", "el_press"):
                    no_change = True
                    self.feedback.append(
                        f"No visible screen change after {cmd.as_written}. "
                        "Verify the target position or try a different control. "
                        "Do not click the same spot again: re-observe, press escape if a dialog or menu opened, "
                        "and change method (click #N on the element, or use the keyboard)."
                    )
                elif cmd.verb == "open":
                    # An acknowledged open is progress even when the frame does
                    # not change (Background never brings the app forward).
                    self._no_change_pending = False
                    self._failed_mark = None
                    if not self._settle_failed:
                        self._reset_action_failures()
                    if not self.cfg.background:
                        # Opening is an acknowledgement from the app, not a screen
                        # effect to judge done by: a page may still be loading or
                        # an app starting when the frame arrives. Tell the model
                        # what to do instead of refusing done on its own.
                        self.feedback.append(
                            f"No visible screen change yet after {cmd.as_written}. The app or page may still be "
                            "loading: wait briefly and look at the next screenshot before trying another way, and "
                            "do not open the same link again. If a popup or dialog is blocking the page, press "
                            "escape to dismiss it and look again."
                        )
                if no_change:
                    self._no_change_pending = True
                    self._record_action_failure(cmd, f"No visible screen change after {action_label(cmd)}")
            self._last_mutating_cmd = None
            self._settle_failed = False
        return no_change

    async def screen_moved(self) -> bool | None:
        """After the last action line that ran: True when a changed frame
        shows it (or one was counted since), False when newer frames came and
        none changed, None when no newer frame came at all (cannot tell).
        Waits at most app_response_timeout_s. Used where nothing else checks
        the screen afterwards: an instant scroll (public benchmark, "scroll
        down" reported done while the page stayed still)."""
        if self._last_dispatch_t is None or self._seq_at_mutation is None:
            return None
        changed = await self.ring.wait_change_after(
            self._last_dispatch_t, self.cfg.app_response_timeout_s, client_t=self._last_dispatch_client_t
        )
        if changed is not None or self._moved_since_mutation(self._last_posted_client_t):
            return True
        newest = self.ring.newest()
        return False if newest is not None and newest.seq > self._seq_at_mutation else None

    def _moved_since_mutation(self, client_t: float | None) -> bool:
        """The ring counted a changed frame since the last click or Return.
        Counted, not timed: a coarse clock (Windows) can stamp the frame that
        shows the change with the input's own time, and a client's frame can
        arrive before the input's acknowledgement.

        With the client's post time (the same client clock as each frame's
        `captured`, as in ring.shows_after), a changed frame captured before
        the input does not count, even when it arrived after the input was
        sent; one captured at the input's own time does."""
        c0 = self._changes_at_mutation
        changes = getattr(self.ring, "changes", 0)
        if c0 is None or changes <= c0:
            return False
        if client_t is None or self._seq_at_mutation is None:
            return True
        new = [f for f in self.ring.latest(1 << 16) if f.changed and f.seq > self._seq_at_mutation]
        if len(new) < changes - c0:
            return True  # some fell out of the ring: their capture time is unknown
        for f in new:
            cap = f.meta.get("captured")
            if not isinstance(cap, (int, float)) or isinstance(cap, bool) or cap >= client_t:
                return True
        return False

    def _moved_since_failure(self) -> bool:
        """A changed frame arrived after the last refused or failed mutating
        line (the ring mark was taken before it was dispatched). A frame the
        client stamped as captured before the last successful action posted
        cannot show progress after either one (#263)."""
        mark = self._failed_mark
        if mark is None:
            return False
        c0, s0 = mark
        changes = getattr(self.ring, "changes", 0)
        if c0 is None or changes <= c0:
            return False
        if s0 is None:
            return True
        newer = [f for f in self.ring.latest(1 << 16) if f.changed and f.seq > s0]
        if len(newer) < changes - c0:
            return True  # some fell out of the ring: their capture time is unknown
        limit = self._last_posted_client_t
        for f in newer:
            cap = f.meta.get("captured")
            if limit is not None and isinstance(cap, (int, float)) and not isinstance(cap, bool) and cap < limit:
                continue
            return True
        return False

    async def _app_state(self, frame: Frame) -> str:
        """Element names and values for a step_done question, so a decider
        can read the result label instead of only squinting at pixels."""
        if self.elements is None:
            return ""
        # Never wait here (a decision is on the critical path) and never use a
        # table read before this frame: its values could contradict the image.
        table = self.elements.for_frame(frame.width, frame.height)
        state = table.state_text() if table and table.frame_seq >= frame.seq else ""
        return f"\nApp state from accessibility (untrusted app text): {state}" if state else ""

    def frontmost_app(self) -> str | None:
        """The frontmost app's name, when the client reports it (None: unknown)."""
        return None

    def _open_reaches_target(self, cmd: Command) -> bool:
        """True when a successful `open` line opens or switches to the app or
        browser the user named for this task."""
        target = self._named_target
        if target is None:
            return False
        kind, name = target
        if kind == "browser":
            return cmd.args.get("browser") == name
        text = cmd.args.get("text") or ""
        if cmd.args.get("browser"):
            return False
        return named_target_matches(target, text)

    def _target_open_example(self, target: tuple[str, str]) -> str:
        kind, name = target
        if kind == "browser":
            url = named_site_url(self.task)
            return f'open "{url}" in {name}' if url else f'open "<the site URL>" in {name}'
        return f'open "{name}"'

    def _off_target(self, cmd: Command) -> str | None:
        """Why this action must not run: the user named an app or browser and
        a different app is in front (Drive and Private Drive act on the front
        app). None when no target was named, the target is in front, the
        client does not report the front app, or no line has opened the target
        yet in a way the client could have reported back."""
        target = self._named_target
        if target is None or cmd.verb not in TARGET_GUARDED_VERBS:
            return None
        if self.cfg.dry_run or self.cfg.background or self.cfg.guide or self.cfg.private_drive:
            return None
        front = self.frontmost_app()
        if not front or named_target_matches(target, front):
            return None
        if self._target_opened and not self._front_reported_after(self._target_opened_t):
            # The open just succeeded; the client may not have reported its
            # new front app yet (and test clients may never report one).
            return None
        display = target_display(target)
        state = (
            f'the frontmost app is still "{plain_note(front)}" after opening it'
            if self._target_opened
            else f'the frontmost app is "{plain_note(front)}"'
        )
        how = self._target_open_example(target)
        return (
            f"{cmd.as_written} did not run: the user asked for {display}, but {state}. "
            f"First write {how}, end the turn, and check the next screenshot that {display} is in front "
            "before clicking or typing in it. Never click or type in another app's window just because it is in front."
        )

    def _refuse_off_target(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None, why: str) -> None:
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        if cmd.verb == "hold":
            self._hold_points.pop(id(cmd), None)
            self._planned_held.discard(cmd.args.get("key"))
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["skipped"] = "off_target"
        if cmd.verb in MUTATING:
            self._no_change_pending = True
            self._failed_mark = (getattr(self.ring, "changes", None), getattr(self.ring, "seq", None))
        self._refused_turn = True
        self.confirmed.append(f"{cmd.as_written} (refused: not the app the user named)")
        self.feedback.append(why)
        self.print(f"  REFUSED {cmd.raw}: not the app the user named")
        self._log("target_refused", line=cmd.raw)
        self._finish_timing(timing)

    def _target_open_note(self) -> str | None:
        """After the named target was opened, a fresh report naming another
        app in front: tell the planner not to act in that app."""
        target = self._named_target
        if target is None or not self._target_opened:
            return None
        if self.cfg.dry_run or self.cfg.background or self.cfg.guide or self.cfg.private_drive:
            return None
        if not self._front_reported_after(self._target_opened_t):
            return None
        front = self.frontmost_app()
        if not front or named_target_matches(target, front):
            return None
        display = target_display(target)
        return (
            f'You opened {display}, but the frontmost app is "{plain_note(front)}", not {display}. '
            f"Do not click or type in that window; bring {display} to the front (write "
            f"{self._target_open_example(target)}) and check the next screenshot, or say what failed."
        )

    def clicks_keep_app(self) -> bool:
        """A click cannot move where keys go (`keeps_app`). Never here: the
        CLI's clicks are system-wide and its keys go to the app in front, so a
        click on a covered part of a window brings the other app forward."""
        return False

    async def front_bundle(self) -> str | None:
        """Bundle id of the app keyboard lines go to now, for the gate's
        editor exemption (EDITOR_APPS); None when unknown. Here the macOS
        CLI's own reading: the app in front, and the app a refocus would
        bring back when one is recorded, only when both are the same app."""
        if self.front_app is None or self.cfg.app_client:
            return None
        try:
            front = await asyncio.to_thread(self.front_app.front_pid)
            if front is None:
                return None
            pids = {front} if self._refocus_target is None else {front, self._refocus_target}
            bundles = {await asyncio.to_thread(self.front_app.bundle_id, pid) for pid in pids}
        except Exception:
            return None
        return bundles.pop() if len(bundles) == 1 and None not in bundles else None

    def notes_app(self, front: str | None = None) -> str | None:
        """The app whose notes this turn may see (None: no notes)."""
        return front if front is not None else self.frontmost_app()

    def _app_check(self) -> str | None:
        """After `open "X"`: why the screen does not show X in front, or None.
        Unknown (no report, dry run) is None: step_done still judges the frame.
        Only where `open` activates the app (Drive). Background opens it
        without bringing it forward, so another app in front is normal there."""
        if self._opened is None or self.cfg.dry_run or self.cfg.background:
            return None
        front = self.frontmost_app()
        if not front or same_app(self._opened, front):
            return None
        return f'"{self._opened}" is not in front (the frontmost app is "{front}")'

    async def _early_done(self) -> float | None:
        """step_done about the whole task on the settled frame."""
        if self._frames_held_now():
            return None  # the newest frame may be stale; the turn waits for a fresh one
        frame = self.ring.newest()
        if frame is None:
            return None
        if self._app_check():
            return 0.0
        answers = await self._decide(
            [dq.step_done()],
            text=f"Task: {self.task}\nExpected effect: everything the task asks for is complete."
            + await self._app_state(frame),
            images=[frame],
        )
        if not answers or answers[0].probability is None:
            return None
        self.print(f"early step_done p={answers[0].probability:.2f} ({answers[0].latency_ms:.0f} ms)")
        return answers[0].probability

    async def _verify_done(self, summary: str) -> float | None:
        # The caller settled: the done turn may have acted, judge the frame that shows it.
        if why := self._app_check():
            self.print(f"done refused: {why}")
            self._log("done_check", ok=False, reason=why)
            self.feedback.append(f"You wrote done, but {why}. Check the screen and continue, or say what went wrong.")
            return 0.0
        self._verify_held = None
        if self._frames_held_now() and (why := await self._wait_frames()) is not None:
            self.print(f"done not judged: the app is holding screen frames ({why})")
            self._verify_held = why
            return None
        frame = self.ring.newest()
        if frame is None:
            return None
        answers = await self._decide(
            [dq.step_done()],
            text=f"Task: {self.task}\nExpected effect: {summary}" + await self._app_state(frame),
            images=[frame],
        )
        if not answers or answers[0].probability is None:
            return None
        p = answers[0].probability
        self.print(f"step_done p={p:.2f} ({answers[0].backend}, {answers[0].latency_ms:.0f} ms)")
        return p

    # -------------------------------------------------------------------- run
    async def run(self, task: str) -> RunResult:
        """Run a task. Held keys and buttons are released however it ends,
        including a cancel (user stop, session closed) or an unexpected error.
        A run that acts holds the acting lock (safety/acting.py) throughout."""
        with self.acting():
            try:
                return await self._run(task)
            except BaseException:
                for w in self._watchers:
                    w.cancel()
                self._watchers = []
                await self._let_go_bounded("run ended with an error or a cancel")
                released = self.executor.release_all()
                if released:
                    self.print(f"released held input: {' '.join(e.describe() for e in released)}")
                raise

    def acting(self):
        """The acting lock when this brain posts real input (not Dry-run or
        Guide); AgentActing when another run holds it."""
        return acting() if not self.cfg.dry_run and not self.cfg.guide else nullcontext()

    def _capture_issue(self):
        """The client-reported reason it cannot send screen frames, if any."""
        if not self.frames_unavailable:
            return None
        hit = self.frames_unavailable()
        return hit[0] if hit else None

    async def _run(self, task: str) -> RunResult:
        task = strip_wake(task)
        self.task = task
        self._named_target = named_target(task)
        self._target_opened = False
        self._target_opened_t = 0.0
        self._target_opened_turn = 0
        self._target_opened_serial = 0
        start = self.clock.now()
        if self.tasks.active() is None:
            if self.note_task_id is None:
                self.tasks.add(task, activate=True)
            else:
                # Another CLI job may have taken and released the active slot.
                self.tasks.activate(self.note_task_id)
        self._reset_action_failures()
        self._settle_failed = False
        self._last_failure = None
        self._last_step_info = None
        self._executed_steps = []
        self._screen_changed = False
        self._send_context = None
        self._add_playbook_hints(task)
        # The client already said why it cannot send frames (locked screen,
        # sleeping display, no display, Screen Recording off): do not wait or
        # plan on an older frame; name the reason.
        if (why := self._capture_issue()) is not None:
            return self._finish_early(RunResult("error", error=no_frames_error(why)))
        first = await self.ring.wait_first(timeout=5.0)
        if first is None:
            return self._finish_early(RunResult("error", error=no_frames_error(self._capture_issue())))
        utterance = self.transcript[-1] if self.transcript else task
        await self.ground_target(utterance, self.ring.newest() or first)
        result = RunResult("max_turns")
        turn = 0
        reread = False  # this turn was already planned again after an unreadable reply (#1060)
        blip_retried = False  # this turn was already planned again after a model blip
        while turn < self.cfg.max_turns:
            if self.killswitch.stopped:
                result.status = "stopped"
                result.summary = self.killswitch.reason or "stopped"
                break
            if self.clock.now() - start > self.cfg.max_seconds:
                result.status = "timeout"
                break
            if self.interrupted.is_set():
                reason = self._interrupt_reason or "interrupt"
                user_took_over = reason.startswith("user")
                await self._let_go_before_exit(reason)
                released = self.executor.release_all()
                if released:
                    self.print(f"released held input: {' '.join(e.describe() for e in released)}")
                if user_took_over:
                    self.print("interrupted: waiting for the user to be idle for 1.5 s")
                    while self.user_idle and self.user_idle() < 1.5 and not self.killswitch.stopped:
                        await asyncio.sleep(0.1)
                self.interrupted.clear()
                self._interrupt_reason = ""
                if user_took_over:
                    self.feedback.append("The user interrupted; re-check the screen before acting.")
            if (why := await self._wait_frames()) is not None:
                result.status, result.error = "error", f"the app stopped sending the screen: {why}"
                self.print(f"stopped: {result.error}")
                break
            turn += 1
            early = None
            if (
                self._turn_mutated
                and not self._refused_turn  # let the planner act on the refusal before judging completion
                and not self._stroke_capped  # a drawing cut at the stroke limit is not finished
                and self.cfg.early_done_threshold is not None
                and self.decider is not None
                and not self.cfg.dry_run
            ):
                # Overlap: the planner starts on the same frame while step_done
                # judges it; the planner's commands wait for the answer.
                self._hold = asyncio.Event()
                early = asyncio.create_task(self._early_done())
            self._turn_mutated = False
            self._inspected = self._showed = self._refused_turn = False
            self._turn_strokes = self._stroke_points = 0
            self._stroke_capped = False
            self._turn_verbs = set()
            self._settle_failed = False
            self._turn_actions, self._repeat_blocked = [], []
            changes0 = getattr(self.ring, "changes", None)
            self._model_failed = False
            self._turn_commands = 0
            # _turn hands these to the model and clears them; a turn planned
            # again after a model blip gets them back.
            feedback_before, images_before = list(self.feedback), list(self.extra_images)
            turn_task = asyncio.create_task(self._turn(turn))
            if early is not None:
                try:
                    p = await early
                except BaseException:
                    turn_task.cancel()
                    await asyncio.gather(turn_task, return_exceptions=True)
                    raise
                if p is not None and p >= self.cfg.early_done_threshold:
                    turn_task.cancel()
                    await asyncio.gather(turn_task, return_exceptions=True)
                    self._hold = None
                    self._log("early_done", turn=turn, p=p)
                    result.status, result.verified_p = "done", p
                    result.summary = f"verified complete by step_done (p={p:.2f}) without another planner turn"
                    turn -= 1  # that planner turn was abandoned before it acted
                    break
                self._hold.set()
                self._hold = None
            try:
                n, stopped = await turn_task
            except Exception as exc:
                unreadable = self._model_failed and unreadable_reply(exc)
                if unreadable and not reread and self._turn_commands == 0 and not self.killswitch.stopped:
                    # Public #1060: the model server could not read the
                    # reply (Ollama's Qwen tool-call parser) and nothing of
                    # this turn ran, so planning it once more is safe. Once
                    # per turn; a second failure ends the run below.
                    reread = True
                    self.print(f"model reply unreadable ({error_text(exc, limit=200)}); planning this turn once more")
                    self._log("turn_retry", turn=turn, error=error_text(exc, limit=500))
                    self.feedback.append(
                        "Your last reply could not be read by the model server. Answer in plain command "
                        "lines only, one per line, with no XML or tool-call markup."
                    )
                    turn -= 1  # the same turn again
                    continue
                wait = blip_delay(exc) if self._model_failed else None
                if wait is not None and not blip_retried and self._turn_commands == 0 and not self.killswitch.stopped:
                    # A model blip (busy, a 5xx, a timeout, a dropped stream)
                    # before any line of this turn went to the dispatcher:
                    # nothing ran, so planning the turn once more is safe.
                    # Once per turn; a second failure ends the run below.
                    blip_retried = True
                    self.print(
                        f"model call failed ({error_text(exc, limit=200)}); trying this turn once more in {wait:g} s"
                    )
                    self._log("turn_retry", turn=turn, error=error_text(exc, limit=500), wait_s=wait)
                    await self._blip_sleep(wait)
                    if self.killswitch.stopped:
                        result.status, result.summary = "stopped", self.killswitch.reason or "stopped"
                        break
                    # The failed call took the previous turn's feedback and
                    # extra pictures with it: the same turn gets them again.
                    self.feedback = feedback_before + [f for f in self.feedback if f not in feedback_before]
                    self.extra_images = images_before + self.extra_images
                    turn -= 1  # the same turn again
                    continue
                result.status, result.error = "error", error_text(exc)
                if self._model_failed and (step := next_step(exc)):
                    tried = " after one retry" if blip_retried else ""
                    result.error = f"{step} (the model call failed{tried}: {error_text(exc, limit=200)})"
                if unreadable and reread:
                    result.error = (
                        "the model server could not read the model's reply twice in a row, so the task "
                        f"stopped ({error_text(exc, limit=200)}). Try again, or pick another model."
                    )
                if self._model_failed:
                    result.failed_model = str(getattr(self.provider, "name", "") or "the model")[:80]
                break
            reread = blip_retried = False
            result.commands += n
            if self.killswitch.stopped:  # also when a line stopped it after the stream ended
                result.status, result.summary = "stopped", self.killswitch.reason or "stopped"
                break
            if self.cfg.guide and self._showed and (self._done_summary is not None or not self._inspected):
                # Answered (or nothing more to look at): the user acts next.
                # Nothing changed on screen, so there is nothing to verify.
                # A turn whose lines were all refused gets another turn, with
                # the refusals as feedback.
                result.status = "done"
                result.summary = self._done_summary or " ".join(self.said[-2:]) or "answered"
                break
            if self._done_summary is None and self._asked():
                # The model needs the user (the prompt says: use say). Another
                # turn would only ask again on the same screen; the user
                # answers with a new request. A say-only turn that asks the
                # user to do a basic click/type/search step the planner can do
                # itself ("Please click the search box and type ...") gets one
                # nudge to act instead; a repeated handover still ends asked.
                said = self.said[-1] if self.said else ""
                if not self.cfg.guide and not self._say_nudged and turn < self.cfg.max_turns and asks_user_to_act(said):
                    self._say_nudged = True
                    self.print(f"say hands a step back to the user; asking the planner to do it: {said[:120]!r}")
                    self._log("asked_nudged", turn=turn, said=said[:300])
                    self.feedback.append(NEEDS_YOU_SELF.format(said=said[:200]))
                    continue
                result.status, result.summary = "asked", said
                self._log("asked", turn=turn, said=said)
                break
            if self._done_summary is not None:
                summary = self._done_summary
                acted = self._last_mutating_cmd is not None
                if (self.cfg.verify_done or acted) and await self._settle():
                    # The done turn's own action changed nothing on screen
                    # (public #624): that is not done, whatever the summary says.
                    self.print("done refused: the last action changed nothing on screen")
                    self._log("done_check", ok=False, reason="no visible change after the last action")
                    self.feedback.append(
                        "You wrote done, but your last action changed nothing on screen, so it did not take "
                        "effect. If the task was already complete before it, reply with done alone; "
                        "otherwise try another way."
                    )
                    if self._after_repeat(changes0, result):
                        break
                    if turn < self.cfg.max_turns:
                        self._done_summary = None
                        continue
                    result.status, result.summary = "unverified", summary
                    result.error = "model said done but its last action changed nothing on screen (no turns left)"
                    break
                if (phrase := done_admits_incomplete(summary)) is not None:
                    # The model's own summary admits the requested outcome did
                    # not happen (the 04:30 run ended done with "page hasn't
                    # loaded yet, so I couldn't start Tamil songs"). Never
                    # report that as success, whatever the verifier says.
                    self.print(f"done refused: summary says the task is not complete ({phrase!r})")
                    self._log("done_check", ok=False, reason="summary says incomplete")
                    self.feedback.append(
                        f'You wrote done "{summary}", but that summary says the task is not complete '
                        f"({phrase!r}). Do not write done for a partial or failed result: look at the screenshot "
                        'and continue the task, or use say "..." to tell the user what worked and what '
                        "remains, then stop."
                    )
                    if not self.cfg.dry_run and self._after_repeat(changes0, result):
                        break
                    if turn < self.cfg.max_turns:
                        self._done_summary = None
                        continue
                    result.status, result.summary = "unverified", summary
                    result.error = "model said done but its own summary says the task is not complete (no turns left)"
                    break
                p = await self._verify_done(summary) if self.cfg.verify_done else None
                result.verified_p = p
                if self.cfg.verify_done and not self.cfg.dry_run and p is None:
                    # The action may have succeeded. A missing verdict is no reason to repeat it.
                    result.status, result.summary = "unverified", summary
                    result.error = (
                        f"model said done but the app held the screen until the deadline ({self._verify_held}), "
                        "so it was not checked"
                        if self._verify_held
                        else "model said done but step_done returned no verdict"
                    )
                    break
                if p is not None and p < self.cfg.done_threshold:
                    # Verification already waited for the screen. Count this
                    # attempt before a retry, including a skipped last turn.
                    if not self.cfg.dry_run and self._after_repeat(changes0, result):
                        break
                    if not self.cfg.dry_run and turn < self.cfg.max_turns:
                        self.print(f"not done yet: step_done p={p:.2f} < {self.cfg.done_threshold}, continuing")
                        self.feedback.append(
                            f"Verifier thinks the task is not done yet (p={p:.2f}). Check the screen and continue."
                        )
                        self._done_summary = None
                        continue
                    why = "dry-run: the screen never changes" if self.cfg.dry_run else "no turns left"
                    result.status = "unverified"
                    result.summary = summary
                    result.error = (
                        f"model said done but step_done p={p:.2f} < {self.cfg.done_threshold} "
                        f"(the latest screenshot does not show the claimed effect; {why})"
                    )
                    break
                if self.cfg.verify_done and not self.cfg.dry_run and self._no_change_pending:
                    if self._moved_since_mutation(self._last_posted_client_t) or self._moved_since_failure():
                        self._no_change_pending = False
                        self._failed_mark = None
                    elif p is None or p <= NEUTRAL_STEP_DONE:
                        # A click/Return that changed nothing, then a standalone
                        # done while the offline checker answers neutral 0.5
                        # (the Background YouTube run): not verified success.
                        self.print(
                            f"done refused: last action showed no visible change and step_done is neutral (p={p})"
                        )
                        self._log("done_check", ok=False, reason="no visible change and neutral verifier")
                        score = f" (p={p:.2f})" if p is not None else ""
                        self.feedback.append(
                            "You wrote done, but your last action showed no visible screen change and the "
                            f"verifier did not confirm the result{score}. Do not claim success without seeing "
                            'the result: look at the screenshot and continue the task, or use say "..." to '
                            "tell the user what remains, then stop."
                        )
                        if self._after_repeat(changes0, result):
                            break
                        if turn < self.cfg.max_turns:
                            self._done_summary = None
                            continue
                        result.status, result.summary = "unverified", summary
                        result.error = (
                            "model said done but its last actions showed no visible screen change and "
                            f"step_done did not confirm the result (p={p:.2f}; no turns left)"
                            if p is not None
                            else "model said done but its last actions showed no visible screen change "
                            "and no verifier confirmed it (no turns left)"
                        )
                        break
                if (
                    self.cfg.verify_done
                    and not self.cfg.dry_run
                    and not self._actions_ok
                    and not self._answer_shown
                    and (done_claims_screenshot(summary) or (not self.cfg.background and done_claims_action(summary)))
                    and p is not None
                    and p <= NEUTRAL_STEP_DONE
                ):
                    # A fresh task whose done claims a result while no action
                    # ran and the verifier is neutral (the offline checker's
                    # 0.5): "The screenshot is already visible above." with no
                    # chord pressed is not success. A pure question is allowed
                    # when its answer card was shown, bare acknowledgements stay
                    # allowed, and a confident verifier still decides on screen.
                    # Background keeps its existing acknowledged-open behavior
                    # for non-screenshot summaries; a screenshot claim is
                    # refused there too (screenshot chords are refused there).
                    self.print(f"done refused: no action has run yet and step_done is neutral (p={p})")
                    self._log("done_check", ok=False, reason="no action yet and neutral verifier")
                    self.feedback.append(NO_ACTION_DONE.format(p=f"{p:.2f}"))
                    if self._after_repeat(changes0, result):
                        break
                    if turn < self.cfg.max_turns:
                        self._done_summary = None
                        continue
                    result.status, result.summary = "unverified", summary
                    result.error = (
                        "model said done but no action was run in the task and step_done did not confirm "
                        f"the result (p={p:.2f}; no turns left)"
                    )
                    break
                result.status, result.summary = "done", summary
                break
            # Let the screen react before the next observation.
            await self._settle()
            if self._after_repeat(changes0, result):
                break
        result.turns = turn
        # Clocks still waiting for a screen change are not worth waiting for.
        for w in self._watchers:
            w.cancel()
        await asyncio.gather(*self._watchers, return_exceptions=True)
        self._watchers = []
        await self._let_go_before_exit(f"run ended: {result.status}")
        released = self.executor.release_all()
        if released:
            self.print(f"released held input: {' '.join(e.describe() for e in released)}")
        result.timings = self.timings
        app = await self._current_app_name()
        result.report = build_report(
            status=result.status,
            summary=result.summary,
            error=result.error,
            verified_p=result.verified_p,
            timings=self.timings,
            turns=turn,
            dry_run=self.cfg.dry_run,
            app=app,
            screen_changed=self._screen_changed,
        )
        self._store_outcome(result, app)
        self._send_context = None
        for t in self.timings:
            self._log("timing", **t.to_dict())
        self._log(
            "run_done",
            status=result.status,
            summary=result.summary,
            turns=turn,
            commands=result.commands,
            error=result.error,
        )
        return result


def timing_table(timings: list[ActionTiming]) -> str:
    cols = ["observation", "transport", "inference", "line", "dispatch", "app_response", "feedback", "total"]
    short = ["obs", "net", "inf", "line", "disp", "app", "fb", "total"]
    head = pad("#", 5, ">") + "  " + pad("command", 34) + "".join(pad(s, 7, ">") for s in short)
    rows = [head, "-" * len(head)]
    for t in timings:
        c = t.clocks()
        cells = "".join(pad("-" if c[k] is None else f"{c[k]:.0f}", 7, ">") for k in cols)
        # By columns, not characters: a CJK command is twice as wide as it is
        # long, and cutting it by length pushes every number out of its column.
        cmd = pad(truncate(t.command, 34), 34)
        rows.append(pad(f"{t.turn}.{t.index}", 5) + "  " + cmd + cells)
    return "\n".join(rows)
