"""Failure capture: every failed or stopped task becomes one compact,
privacy-safe local record (user playbook 2026-12-21).

A record holds: task id and title (already stored by the task store), the app,
the action's verb + privacy-safe label, its ladder rung, the expected outcome,
the actual outcome, and one cause class from the fixed playbook list:

    WRONG_TARGET, STALE_SCREENSHOT, SCALE_MISMATCH, FOCUS_LOST, NOT_LOADED,
    WRONG_RECIPIENT, AMBIGUOUS_INPUT, POPUP_BLOCKED, LOOP

Never stored: raw screenshots, text typed by the model or user, passwords,
keys or any other secret. Free text is redacted and capped; action labels
elide typed text and URL query strings. Rows live in the existing task
database (tasks.sqlite `failures` table), bounded to MAX_FAILURES entries.
"""

from __future__ import annotations

import re
import time

from ..redact import redact
from ..tasks import TaskStore

CAUSES = (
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
MAX_FAILURES = 200
MAX_TASK_CHARS = 160
MAX_ACTION_CHARS = 80
MAX_TEXT_CHARS = 220

_STALE = re.compile(
    r"stale[_ ]target|stale frame|screen changed since your screenshot|"
    r"screenshot was captured before your last action|stale screenshot",
    re.I,
)
_LOOP = re.compile(
    r"third attempt|same actions?|exactly the same|repeated action|same action already ran|"
    r"already opened that link|already opened|loop|stuck|kept repeating",
    re.I,
)
_RECIPIENT = re.compile(r"wrong recipient|recipient|chat header|contact mismatch|wrong (?:person|chat)", re.I)
_POPUP = re.compile(
    r"popup|pop-up|dialog|sheet|alert|modal|confirmation was not granted|not confirmed|declined|denied by",
    re.I,
)
_FOCUS = re.compile(
    r"focus|frontmost|not in front|refocus|background_app_hidden|off_target_app|"
    r"user interrupted|takeover|ax_focus_failed|target app is not in front",
    re.I,
)
_SCALE = re.compile(
    r"scale mismatch|scale factor|coordinate[ s]|outside the screenshot|off[- ]screen|out of bounds|norm1000", re.I
)
_NOT_LOADED = re.compile(
    r"not loaded|still loading|loading|did not load|hasn't loaded|no visible screen change yet after open|"
    r"no screen frame|screen_locked|display_asleep|capture|timed out|timeout",
    re.I,
)
_NO_CHANGE = re.compile(r"no visible screen change after|changed nothing on screen|did not take effect", re.I)
_AMBIGUOUS = re.compile(
    r"ambiguous|multiple matches|which one|could not find|not found|no valid command|bad_command|"
    r"rejected|unreadable|could not be read|unsupported|invalid",
    re.I,
)


def classify_cause(
    *,
    status: str = "",
    error: str = "",
    signals: str = "",
    last_verb: str = "",
    action_ran: bool = False,
) -> str:
    """Map a stopped/failed outcome onto the playbook's fixed cause list."""
    text = f"{error or ''} {signals or ''}"
    if _STALE.search(text):
        return "STALE_SCREENSHOT"
    if _LOOP.search(text):
        return "LOOP"
    if _RECIPIENT.search(text):
        return "WRONG_RECIPIENT"
    if _POPUP.search(text):
        return "POPUP_BLOCKED"
    if _FOCUS.search(text):
        return "FOCUS_LOST"
    if _SCALE.search(text):
        return "SCALE_MISMATCH"
    if _NOT_LOADED.search(text):
        return "NOT_LOADED"
    if _NO_CHANGE.search(text):
        return "WRONG_TARGET"
    if _AMBIGUOUS.search(text):
        return "AMBIGUOUS_INPUT"
    if status == "timeout":
        return "NOT_LOADED"
    if last_verb in ("click", "double", "drag", "scroll", "el_press", "type", "el_type", "press"):
        return "WRONG_TARGET"
    if status in ("max_turns", "stuck"):
        return "LOOP"
    if not action_ran:
        return "AMBIGUOUS_INPUT"
    return "WRONG_TARGET"


_QUOTED = re.compile(r'"[^"]*"|“[^”]*”')


def scrub(text: object, limit: int) -> str:
    """One redacted, whitespace-collapsed line, capped; quoted spans (which
    may hold text the user or model typed) become an ellipsis."""
    line = " ".join(redact(str(text or "")).split())
    line = _QUOTED.sub('"…"', line)
    return line if len(line) <= limit else line[: max(0, limit - 1)] + "…"


class FailureStore:
    """Bounded, privacy-safe failure records in the task database."""

    def __init__(self, tasks: TaskStore):
        self.tasks = tasks
        self.db = tasks.db

    def record(self, record: dict) -> int:
        cause = record.get("cause")
        if cause not in CAUSES:
            raise ValueError(f"unknown cause class: {cause!r}")
        now = time.time()
        cur = self.db.execute(
            "INSERT INTO failures (task_id, task, app, action, rung, expected, actual, cause, created) "
            "VALUES (?,?,?,?,?,?,?,?,?)",
            (
                record.get("task_id"),
                scrub(record.get("task"), MAX_TASK_CHARS),
                scrub(record.get("app"), 80),
                scrub(record.get("action"), MAX_ACTION_CHARS),
                scrub(record.get("rung"), 24),
                scrub(record.get("expected"), MAX_TEXT_CHARS),
                scrub(record.get("actual"), MAX_TEXT_CHARS),
                cause,
                now,
            ),
        )
        self.db.execute(
            "DELETE FROM failures WHERE id NOT IN (SELECT id FROM failures ORDER BY id DESC LIMIT ?)",
            (MAX_FAILURES,),
        )
        self.db.commit()
        return int(cur.lastrowid)

    def recent(self, limit: int = 20) -> list[dict]:
        rows = self.db.execute(
            "SELECT id, task_id, task, app, action, rung, expected, actual, cause, created "
            "FROM failures ORDER BY id DESC LIMIT ?",
            (max(1, min(int(limit), MAX_FAILURES)),),
        ).fetchall()
        keys = ("id", "task_id", "task", "app", "action", "rung", "expected", "actual", "cause", "created")
        return [dict(zip(keys, row)) for row in rows]

    def count(self) -> int:
        return int(self.db.execute("SELECT count(*) FROM failures").fetchone()[0])
