"""Known-good playbooks: remember which method worked for an app and task
type, and offer it first the next time (user playbook 2026-12-21).

Stored locally in the task database (tasks.sqlite `playbooks` table), tiny and
bounded (MAX_PLAYBOOKS). Only proven methods are recorded: a verified done in
a live run. Entries are stored locally and recalled as one short hint in the
planner context, like Memory (so a hosted planner receives the app, task kind
and method phrase). A method never contains typed text or URL query values
(privacy-safe), only the command shapes that ran.
"""

from __future__ import annotations

import re
import time
from urllib.parse import urlsplit

from ..tasks import TaskStore

MAX_PLAYBOOKS = 60
MAX_METHOD_CHARS = 140
MAX_KIND_CHARS = 40
MAX_APP_CHARS = 60
MAX_HINT_CHARS = 190
MAX_COUNT = 999

_SITES = (
    ("youtube", ("youtube", "yt")),
    ("google", ("google",)),
    ("gmail", ("gmail",)),
    ("whatsapp", ("whatsapp", "wa.me")),
    ("telegram", ("telegram",)),
    ("messages", ("imessage", "messages app", "text message")),
    ("mail", ("mail app", "apple mail", "mail")),
    ("x", ("twitter", "tweet", "x.com")),
    ("instagram", ("instagram",)),
    ("reddit", ("reddit",)),
    ("linkedin", ("linkedin",)),
    ("spotify", ("spotify",)),
    ("music", ("apple music", "music app")),
    ("maps", ("maps", "google maps")),
    ("notes", ("notes",)),
    ("finder", ("finder",)),
    ("brave", ("brave",)),
    ("chrome", ("chrome",)),
    ("safari", ("safari",)),
    ("firefox", ("firefox",)),
)
_INTENTS = (
    ("message", re.compile(r"\b(message|text|whatsapp|telegram|imessage|sms|chat|reply)\b", re.I)),
    ("email", re.compile(r"\b(email|e-mail|mail)\b", re.I)),
    ("search", re.compile(r"\b(search|find|look ?up|google|query)\b", re.I)),
    ("play", re.compile(r"\b(play|pause|resume|watch|listen|song|songs|video|videos|music|album|track)\b", re.I)),
    ("type", re.compile(r"\b(type|write|dictate|enter)\b", re.I)),
    ("open", re.compile(r"\b(open|launch|go to|navigate)\b", re.I)),
    ("scroll", re.compile(r"\b(scroll|page down|page up)\b", re.I)),
    ("screenshot", re.compile(r"\b(screenshot|screen shot|capture)\b", re.I)),
)


def task_kind(task: str) -> str:
    """A small stable key for the task type: intent plus app or site when
    named ("search:youtube", "play:youtube", "type", "email"). Built from a
    fixed vocabulary, never from free user text."""
    text = str(task or "").lower()
    intent = ""
    # A message/email/reply request is not a search even when it names a site.
    for name, rx in _INTENTS:
        if rx.search(text):
            intent = name
            break
    site = ""
    for name, words in _SITES:
        if any(re.search(r"(?<!\w)" + re.escape(w) + r"(?!\w)", text) for w in words):
            site = name
            break
    if intent and site:
        return f"{intent}:{site}"[:MAX_KIND_CHARS]
    if intent:
        return intent
    if site:
        return f"open:{site}"[:MAX_KIND_CHARS]
    return "general"


def shape_url(text: str) -> str:
    raw = str(text or "").strip()
    try:
        parts = urlsplit(raw)
    except ValueError:
        return "link"
    scheme = parts.scheme.lower()
    netloc = parts.netloc.lower()
    host = (parts.hostname or "").lower()
    path = parts.path if len(parts.path) <= 40 else parts.path[:37] + "..."
    if scheme == "mailto":
        return "mailto draft"
    if not netloc:
        return "link"
    if host == "wa.me":
        return "wa.me deep link"
    if host in ("youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com") and path.startswith("/results"):
        return "YouTube search results URL"
    if host in ("youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com") and path.startswith("/watch"):
        return "YouTube watch URL"
    if host in ("google.com", "www.google.com") and path.startswith("/search"):
        return "Google search URL"
    query = "?…" if parts.query else ""
    return f"{netloc}{path}{query}"


def method_step(step: dict) -> str:
    """One compact, privacy-safe phrase for a ran action."""
    verb = str(step.get("verb") or "")
    action = str(step.get("action") or "")
    if verb == "open":
        target = action[5:].strip() if action.startswith("open ") else action
        if "mailto" in target:
            return "open mailto draft"
        if "wa.me" in target:
            return "open wa.me deep link"
        if "youtube.com/results" in target:
            return "open YouTube search results URL"
        if "youtube.com/watch" in target:
            return "open YouTube watch URL"
        if "google.com/search" in target:
            return "open Google search URL"
        if target.endswith("?…") or "?…/" in target or "." in target.split("/", 1)[0]:
            return f"open {target}"
        return f'open "{target[:32]}"' if target else "open"
    if verb in ("el_press", "el_focus"):
        return "element press"
    if verb == "el_type":
        return "element type"
    if verb in ("type",):
        return "type"
    if verb == "press":
        keys = action.removeprefix("press ").strip() or "key"
        keys = "+".join(keys.split("+")[:3])
        return f"press {keys}"
    if verb in ("click", "double", "drag", "scroll"):
        return f"coordinate {verb}"
    if verb in ("hold", "release"):
        return verb
    if verb == "copy":
        return "copy"
    if verb == "point":
        return "pointer"
    return verb or "action"


def method_of(steps: list[dict]) -> str:
    """Compress the ran actions into one short method phrase."""
    parts: list[str] = []
    for step in steps:
        if not isinstance(step, dict):
            continue
        piece = method_step(step)
        if not piece:
            continue
        if parts and parts[-1] == piece:
            continue
        parts.append(piece)
    method = " → ".join(parts)
    if len(method) > MAX_METHOD_CHARS:
        method = method[: MAX_METHOD_CHARS - 1] + "…"
    return method


def _app_key(app: str) -> str:
    key = str(app or "").strip().lower()
    for suffix in (".app", ".exe"):
        key = key.removesuffix(suffix)
    return " ".join(key.split())[:MAX_APP_CHARS]


class PlaybookStore:
    """Bounded local store of verified methods, in the task database."""

    def __init__(self, tasks: TaskStore):
        self.tasks = tasks
        self.db = tasks.db

    def record(self, *, app: str, task: str, steps: list[dict], verified: bool) -> bool:
        """Remember a method that worked for this app and task type."""
        if not verified:
            return False
        method = method_of(steps)
        if not method:
            return False
        kind = task_kind(task)
        app_key = _app_key(app)
        now = time.time()
        self.db.execute(
            "INSERT INTO playbooks (app, kind, method, count, verified, updated) VALUES (?,?,?,1,1,?) "
            "ON CONFLICT(app, kind, method) DO UPDATE SET count=min(count + 1, ?), updated=excluded.updated, "
            "verified=1",
            (app_key, kind, method, now, MAX_COUNT),
        )
        self.db.execute(
            "DELETE FROM playbooks WHERE id NOT IN "
            "(SELECT id FROM playbooks ORDER BY updated DESC, count DESC, id DESC LIMIT ?)",
            (MAX_PLAYBOOKS,),
        )
        self.db.commit()
        return True

    def entries(self, limit: int = MAX_PLAYBOOKS) -> list[dict]:
        rows = self.db.execute(
            "SELECT id, app, kind, method, count, verified, updated FROM playbooks "
            "ORDER BY updated DESC, count DESC, id DESC LIMIT ?",
            (max(1, min(int(limit), MAX_PLAYBOOKS)),),
        ).fetchall()
        keys = ("id", "app", "kind", "method", "count", "verified", "updated")
        return [dict(zip(keys, row)) for row in rows]

    def count(self) -> int:
        return int(self.db.execute("SELECT COUNT(*) FROM playbooks").fetchone()[0])

    def hint_for(self, app: str | None, task: str, limit: int = 2) -> list[str]:
        """Compact local context hints for the current app and task type."""
        kind = task_kind(task)
        intent = kind.split(":", 1)[0]
        app_key = _app_key(app or "")
        rows = self.entries()
        ranked = []
        for row in rows:
            rk = row["kind"]
            if rk == kind:
                score = 3
            elif intent != "general" and rk.split(":", 1)[0] == intent:
                score = 1
            else:
                continue
            if app_key and row["app"] == app_key:
                score += 2
            elif row["app"] and app_key:
                score -= 1
            ranked.append((score, row["count"], row["updated"], row))
        ranked.sort(key=lambda x: (x[0], x[1], x[2]), reverse=True)
        hints: list[str] = []
        seen: set[str] = set()
        for _, _, _, row in ranked:
            if row["method"] in seen:
                continue
            seen.add(row["method"])
            where = f"{row['app']} {row['kind']}".strip() if row["app"] else row["kind"]
            hint = (
                f"Known-good method for {where} (worked {row['count']}×, verified): {row['method']}. "
                "Try it first; if it fails, change method."
            )
            if len(hint) > MAX_HINT_CHARS:
                hint = hint[: MAX_HINT_CHARS - 1] + "…"
            hints.append(hint)
            if len(hints) >= limit:
                break
        return hints
