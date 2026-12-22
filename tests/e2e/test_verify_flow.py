"""Offline tests for scripts/verify_flow.py against crafted history/transcript fixtures."""

from __future__ import annotations

import copy
import importlib.util
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = Path(__file__).resolve().parent / "fixtures"
HISTORY = FIXTURES / "flow-pass-history.json"
TRANSCRIPT = FIXTURES / "flow-pass-transcript.jsonl"
BASELINE = FIXTURES / "flow-baseline-summary.json"

spec = importlib.util.spec_from_file_location("verify_flow", ROOT / "scripts" / "verify_flow.py")
verify_flow = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify_flow)


def load_history() -> list[dict]:
    return json.loads(HISTORY.read_text(encoding="utf-8"))


def write_history(tmp_path: Path, data: list[dict]) -> Path:
    path = tmp_path / "history.json"
    path.write_text(json.dumps(data), encoding="utf-8")
    return path


def verify(path: Path, **kwargs) -> dict:
    return verify_flow.verify(
        path,
        kwargs.get("target", "SafeChat"),
        kwargs.get("recipient", "Amma"),
        kwargs.get("message"),
        kwargs.get("transcript", TRANSCRIPT),
        kwargs.get("transcript_arg", str(TRANSCRIPT)),
    )


def test_crafted_fixture_passes_with_medians():
    result = verify(HISTORY)
    assert result["pass"] is True, result["reasons"]
    assert len(result["steps"]) == 5
    assert all(value is True for value in result["checks"].values() if value is not None)
    med = result["medians_ms"]
    assert med["think"] == 900.0
    assert med["send"] == 3600.0
    assert med["see"] == 2.1
    assert med["act"] == 31.5
    assert med["model_total"] == 4500.0
    assert med["step_total"] == 4556.8


def test_cli_pass_json_out_and_baseline_compare(tmp_path, capsys):
    out = tmp_path / "after.json"
    code = verify_flow.main(
        [
            str(HISTORY),
            "SafeChat",
            "--transcript",
            str(TRANSCRIPT),
            "--json-out",
            str(out),
        ]
    )
    printed = capsys.readouterr().out
    assert code == 0
    assert "PASS" in printed
    assert "median ms:" in printed
    summary = json.loads(out.read_text(encoding="utf-8"))
    assert summary["pass"] is True and len(summary["steps"]) == 5

    code = verify_flow.main(
        [
            "SafeChat",
            str(HISTORY),
            "--transcript",
            str(TRANSCRIPT),
            "--baseline",
            str(out),
        ]
    )
    compared = capsys.readouterr().out
    assert code == 0
    assert "baseline:" in compared and "PASS" in compared
    assert "think" in compared and "0.0%" in compared


def test_baseline_accepts_summary_and_raw_history(tmp_path, capsys):
    code = verify_flow.main(
        [
            "SafeChat",
            str(HISTORY),
            "--transcript",
            str(TRANSCRIPT),
            "--baseline",
            str(BASELINE),
        ]
    )
    printed = capsys.readouterr().out
    assert code == 0
    assert "summary" in printed
    assert "-708.8" in printed  # 900.0 - 1608.8 think median

    code = verify_flow.main(
        [
            "SafeChat",
            str(HISTORY),
            "--transcript",
            str(TRANSCRIPT),
            "--baseline",
            str(HISTORY),
        ]
    )
    printed = capsys.readouterr().out
    assert code == 0
    assert "baseline:    history" in printed


def test_stopped_task_fails(tmp_path):
    data = load_history()
    data[0]["state"] = "stopped"
    data[0]["notes"] = ["Task stopped: the action was not confirmed"]
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["checks"]["completed_done"] is False
    assert any("not 'done'" in reason for reason in result["reasons"])


def test_background_mode_fails(tmp_path):
    data = load_history()
    data[0]["mode"] = "background"
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["task"] is None
    assert any("no Drive-mode task" in reason for reason in result["reasons"])


def test_missing_send_step_fails(tmp_path):
    data = load_history()
    del data[0]["steps"][3]
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["checks"]["send_message"] is False


def test_missing_close_step_fails(tmp_path):
    data = load_history()
    data[0]["steps"].pop()
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["checks"]["close_app"] is False


def test_missing_open_step_fails(tmp_path):
    data = load_history()
    data[0]["steps"].pop(0)
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["checks"]["open_target"] is False


def test_failed_step_fails(tmp_path):
    data = load_history()
    data[0]["steps"][3]["ok"] = False
    data[0]["steps"][3]["status"] = "failed"
    result = verify(write_history(tmp_path, data))
    assert result["pass"] is False
    assert result["checks"]["no_failed_steps"] is False


def test_wrong_transcript_recipient_fails(tmp_path):
    transcript = tmp_path / "transcript.jsonl"
    lines = TRANSCRIPT.read_text(encoding="utf-8").strip().splitlines()
    bad = json.loads(lines[0])
    bad["recipient"] = "Appa"
    transcript.write_text(json.dumps(bad) + "\n", encoding="utf-8")
    result = verify(HISTORY, transcript=transcript, transcript_arg=str(transcript))
    assert result["pass"] is False
    assert result["checks"]["transcript"] is False


def test_missing_transcript_fails_for_safechat(tmp_path):
    result = verify(HISTORY, transcript=tmp_path / "missing.jsonl", transcript_arg=str(tmp_path / "missing.jsonl"))
    assert result["pass"] is False
    assert result["checks"]["transcript"] is False


def test_expected_message_checked(tmp_path):
    data = copy.deepcopy(load_history())
    result = verify(write_history(tmp_path, data), message="Goodbye")
    assert result["pass"] is False
    assert result["checks"]["type_message"] is False


def test_corrupt_history_reports_failure(tmp_path):
    path = tmp_path / "history.json"
    path.write_text("{not json", encoding="utf-8")
    result = verify(path)
    assert result["pass"] is False
    assert any("cannot read history" in reason for reason in result["reasons"])
