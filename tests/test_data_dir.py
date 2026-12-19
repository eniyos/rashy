"""~/.rashy holds the brain's control socket, so it must stay private (0700)."""

import ntpath
import sys

import pytest

from rashy.server import socket_path
from rashy.tasks import TaskStore


def mode(path):
    return path.stat().st_mode & 0o777


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("USERPROFILE", str(tmp_path))
    return tmp_path


def test_task_store_creates_a_private_data_dir(home):
    TaskStore(home / ".rashy" / "tasks.sqlite").close()
    assert mode(home / ".rashy") == 0o700


def test_cli_then_brain_works_on_a_fresh_home(home):
    # Check Windows home resolution even on POSIX runners.
    assert ntpath.expanduser("~") == str(home)
    TaskStore(home / ".rashy" / "tasks.sqlite").close()
    endpoint = "control-8765.json" if sys.platform == "win32" else "control-8765.sock"
    assert socket_path(8765) == home / ".rashy" / endpoint


def test_brain_tightens_a_dir_others_could_only_read(home):
    (home / ".rashy").mkdir(mode=0o755)
    (home / ".rashy").chmod(0o755)
    socket_path(8765)
    assert mode(home / ".rashy") == 0o700


@pytest.mark.parametrize("unsafe", [0o775, 0o777, 0o757])
def test_brain_still_refuses_a_dir_others_could_write(home, unsafe):
    (home / ".rashy").mkdir()
    (home / ".rashy").chmod(unsafe)
    with pytest.raises(PermissionError):
        socket_path(8765)
    assert mode(home / ".rashy") == unsafe
