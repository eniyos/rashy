"""Wave 13 cross-seam: app sessions persist reports, failures and playbooks.

The CLI brain already used tasks.sqlite; the visual app server created an
in-memory TaskStore for every session, so playbooks, failure records and
structured final reports vanished when the app closed or reconnected. The
serving process (`rashy serve`) now opens the same data_dir/tasks.sqlite,
with CREATE TABLE IF NOT EXISTS schema migration, while direct Session() /
server.serve() callers stay in memory unless they opt in so tests never touch
the user's real task database.
"""

from __future__ import annotations

import asyncio
import sqlite3

from rashy.brain.failures import FailureStore
from rashy.brain.playbooks import PlaybookStore
from rashy.brain.report import action_label, rung_of
from rashy.commands import parse_line
from rashy.config import Config
from rashy.server.session import Session


def _cfg(tmp_path, persist=True):
    cfg = Config(decider="fake", risk_check="off", data_dir=str(tmp_path))
    if persist:
        cfg.persist_tasks = True
    return cfg


def test_app_session_persists_reports_failures_and_playbooks(tmp_path):
    cfg = _cfg(tmp_path)
    s1 = Session(cfg)
    task = s1.tasks.add("Open YouTube and play Tamil songs", activate=True)
    s1.tasks.save_report(task.id, "done", '{"result": "Opened YouTube"}')
    FailureStore(s1.tasks).record(
        {
            "task_id": task.id,
            "task": "Open YouTube and play Tamil songs",
            "app": "Brave",
            "action": "click 598 80",
            "rung": "RAW COORDINATES",
            "expected": "Search box focused",
            "actual": "stale_target",
            "cause": "STALE_SCREENSHOT",
        }
    )
    cmd = parse_line('open "https://www.youtube.com/results?search_query=cats"')
    PlaybookStore(s1.tasks).record(
        app="Brave",
        task="search YouTube for cats",
        steps=[{"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}],
        verified=True,
    )
    asyncio.run(s1.close())
    assert (tmp_path / "tasks.sqlite").exists()

    # A new app session (reconnect / next launch) sees the same records.
    s2 = Session(cfg)
    try:
        assert s2.tasks.get(task.id).title == "Open YouTube and play Tamil songs"
        assert any("Opened YouTube" in r for r in s2.tasks.reports(task.id))
        assert FailureStore(s2.tasks).count() == 1
        assert FailureStore(s2.tasks).recent()[0]["cause"] == "STALE_SCREENSHOT"
        assert PlaybookStore(s2.tasks).count() == 1
        assert PlaybookStore(s2.tasks).hint_for("Brave", "search YouTube for dogs")
    finally:
        asyncio.run(s2.close())


def test_default_session_stays_in_memory_and_never_touches_data_dir(tmp_path):
    cfg = _cfg(tmp_path, persist=False)
    s = Session(cfg)
    try:
        assert s.tasks.db.execute("PRAGMA database_list").fetchone()[2] == ""
        s.tasks.add("local only")
    finally:
        asyncio.run(s.close())
    assert not (tmp_path / "tasks.sqlite").exists()


def test_older_tasks_database_is_migrated_without_losing_rows(tmp_path):
    db_path = tmp_path / "tasks.sqlite"
    old = sqlite3.connect(db_path)
    old.executescript(
        """
        CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('active','queued','done')),
            created REAL NOT NULL, updated REAL NOT NULL);
        CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INTEGER, text TEXT NOT NULL,
            created REAL NOT NULL);
        CREATE TABLE history (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INTEGER, session TEXT,
            kind TEXT NOT NULL, text TEXT NOT NULL, created REAL NOT NULL);
        INSERT INTO tasks (id, title, status, created, updated) VALUES (1, 'Old CLI task', 'done', 1, 1);
        INSERT INTO notes (task_id, text, created) VALUES (1, 'old note', 1);
        """
    )
    old.commit()
    old.close()

    s = Session(_cfg(tmp_path))
    try:
        assert s.tasks.get(1).title == "Old CLI task"
        assert s.tasks.notes(1) == ["old note"]
        task = s.tasks.add("new task", activate=True)
        s.tasks.save_report(task.id, "done", '{"result": "ok"}')
        FailureStore(s.tasks).record({"cause": "LOOP", "task": "new task"})
        assert FailureStore(s.tasks).count() == 1
        cmd = parse_line('open "https://www.youtube.com/results?search_query=cats"')
        assert PlaybookStore(s.tasks).record(
            app="Safari",
            task="search YouTube for cats",
            steps=[{"verb": cmd.verb, "action": action_label(cmd), "rung": rung_of(cmd)}],
            verified=True,
        )
    finally:
        asyncio.run(s.close())
