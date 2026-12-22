#!/usr/bin/env python3
"""Verify Rashy's open -> pick recipient -> type -> send -> close flow in history.json.

Reads the Rashy history file (default: ~/Library/Application Support/Rashy/history.json)
and checks the newest Drive-mode task that opened TARGET (default usage: target name,
e.g. SafeChat). PASS requires a completed ("done") task whose successful steps:
  open "<TARGET>", a click/press/focus (pick recipient), type "...", send
  (click/press Send or press enter/return; transcript-confirmed when SafeChat's
  transcript is checked), and close/quit the target app.

For SafeChat the sent message must also appear in
~/Library/Application Support/SafeChat/transcript.jsonl within the task's time
window (recipient defaults to Amma; override with --recipient).

Prints per-step think/send/see/act timings (ms), their medians, and PASS/FAIL.
With --baseline FILE (a summary written by --json-out, or another history.json)
it prints the before/after medians and deltas.

    scripts/verify_flow.py SafeChat
    scripts/verify_flow.py SafeChat path/to/history.json --baseline before.json
    scripts/verify_flow.py --target SafeChat --history path/to/history.json --json-out after.json
"""

from __future__ import annotations

import argparse
import json
import re
import statistics
import sys
from datetime import datetime
from pathlib import Path

DEFAULT_HISTORY = Path.home() / "Library" / "Application Support" / "Rashy" / "history.json"
DEFAULT_TRANSCRIPT = Path.home() / "Library" / "Application Support" / "SafeChat" / "transcript.jsonl"
APPLE_EPOCH_OFFSET = 978_307_200.0
CLOCK_KEYS = ("think", "send", "see", "act")
METRICS = ("think", "send", "see", "act", "model_total", "step_total")


def load_json(path: Path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def tasks_from(data) -> list[dict]:
    if isinstance(data, dict) and isinstance(data.get("tasks"), list):
        return [t for t in data["tasks"] if isinstance(t, dict)]
    if isinstance(data, list):
        return [t for t in data if isinstance(t, dict)]
    raise ValueError("history must be a list of tasks or an object with a tasks list")


def to_unix(value) -> float | None:
    if value is None:
        return None
    if isinstance(value, str):
        text = value.strip()
        if not text:
            return None
        try:
            return to_unix(float(text))
        except ValueError:
            pass
        try:
            return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()
        except ValueError:
            return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    # Swift's default Date encoding is seconds since 2001-01-01.
    if number < 1_200_000_000:
        return number + APPLE_EPOCH_OFFSET
    return number


def _num(value) -> float | None:
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, (int, float)):
        return float(value)
    try:
        return float(str(value).strip())
    except ValueError:
        return None


def _ms(value) -> str:
    return "-" if value is None else f"{value:.1f}"


def _median(values: list[float]) -> float | None:
    return round(statistics.median(values), 1) if values else None


def step_timings(step: dict) -> dict:
    out = {}
    for key in CLOCK_KEYS:
        out[key] = _num(step.get(key))
    model = [v for v in (out["think"], out["send"]) if v is not None]
    total = [v for v in (out["think"], out["send"], out["see"], out["act"]) if v is not None]
    out["model_total"] = round(sum(model), 1) if model else None
    out["step_total"] = round(sum(total), 1) if total else None
    return out


def medians(steps: list[dict]) -> dict:
    timings = [step_timings(s) for s in steps]
    return {key: _median([t[key] for t in timings if t[key] is not None]) for key in METRICS}


def step_line(step: dict) -> str:
    return str(step.get("line") or "").strip()


def step_text(step: dict) -> str:
    return str(step.get("text") or "").strip()


def step_verb(step: dict) -> str:
    line = step_line(step)
    if not line:
        return ""
    word = line.split(None, 1)[0].lower()
    aliases = {
        "doubleclick": "double",
        "double_click": "double",
        "rightclick": "click",
        "key": "press",
        "hotkey": "press",
        "keypress": "press",
        "finish": "done",
        "write": "type",
    }
    return aliases.get(word, word)


def step_ok(step: dict) -> bool:
    if "ok" in step:
        return bool(step.get("ok"))
    return str(step.get("status") or "").lower() == "done"


def unquote(text: str) -> str:
    s = text.strip()
    if len(s) < 2 or s[0] != s[-1] or s[0] not in ('"', "'"):
        return s
    inner = s[1:-1]
    out = []
    i = 0
    while i < len(inner):
        ch = inner[i]
        if ch == "\\" and i + 1 < len(inner):
            nxt = inner[i + 1]
            if nxt == "n":
                out.append("\n")
            elif nxt == "t":
                out.append("\t")
            elif nxt in ('"', "'", "\\"):
                out.append(nxt)
            else:
                out.append("\\")
                out.append(nxt)
            i += 2
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def typed_text(step: dict) -> str | None:
    if step_verb(step) != "type":
        return None
    line = step_line(step)
    rest = line.split(None, 1)[1].strip() if len(line.split(None, 1)) > 1 else ""
    m = re.match(r"^#\d+\b\s*(.*)$", rest)
    if m:
        rest = m.group(1).strip()
    if rest.startswith(":"):
        rest = rest[1:].strip()
    text = unquote(rest)
    return text or None


def is_open_target(step: dict, target: str) -> bool:
    if step_verb(step) != "open":
        return False
    needle = target.lower()
    return needle in step_line(step).lower() or needle in step_text(step).lower()


def mentions_recipient(step: dict, recipient: str) -> bool:
    needle = recipient.lower()
    return needle in step_line(step).lower() or needle in step_text(step).lower()


def is_pick(step: dict) -> bool:
    verb = step_verb(step)
    if verb in ("click", "press", "double", "focus"):
        return True
    words = step_text(step).lower()
    return words.startswith(("clicked", "pressed", "focused", "double-clicked"))


def is_send_keyword(step: dict) -> bool:
    haystack = f"{step_line(step)} {step_text(step)}".lower()
    if re.search(r"\b(send|sends|sent|submit)\b", haystack):
        return True
    verb = step_verb(step)
    line = step_line(step).lower()
    if verb == "press" and re.search(r"\b(enter|return)\b", line):
        return True
    return False


def is_close(step: dict) -> bool:
    line = step_line(step).lower()
    text = step_text(step).lower()
    verb = step_verb(step)
    if verb in ("close", "quit", "exit"):
        return True
    if re.search(r"\b(window\s+close|close|closed|quit|quits)\b", line):
        return True
    if re.search(r"\b(window\s+close|close|closed|quit|quits)\b", text):
        return True
    if re.search(r"press\s+(cmd|command)\s*\+\s*[qw]\b", line):
        return True
    return False


def is_transcript_required(target: str, transcript_arg: str | None) -> bool:
    return bool(transcript_arg) or target.strip().lower() == "safechat"


def load_transcript(path: Path) -> list[dict]:
    if not path.is_file():
        return []
    entries = []
    with open(path, encoding="utf-8", errors="replace") as f:
        for raw in f:
            line = raw.strip()
            if not line:
                continue
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if isinstance(item, dict):
                entries.append(item)
    return entries


def match_transcript(
    path: Path,
    start: float | None,
    end: float | None,
    recipient: str,
    typed: list[str],
    expected_message: str | None,
    target: str,
    transcript_arg: str | None,
):
    required = is_transcript_required(target, transcript_arg)
    entries = load_transcript(path)
    if not required:
        return None, f"skipped (not required for {target})"
    if not path.is_file():
        return False, f"missing transcript file {path}"
    low = (start - 2.0) if start is not None else 0.0
    high = (end + 3.0) if end is not None else float("inf")
    candidates = []
    for item in entries:
        when = to_unix(item.get("unix"))
        if when is None:
            when = to_unix(item.get("time"))
        if when is None or not low <= when <= high:
            continue
        if str(item.get("recipient") or "").strip().casefold() != recipient.strip().casefold():
            continue
        candidates.append((when, item))
    if not candidates:
        return False, (
            f"no transcript entry for recipient {recipient!r} between "
            f"{datetime.fromtimestamp(low).isoformat(timespec='seconds')} and "
            f"{datetime.fromtimestamp(high).isoformat(timespec='seconds')} in {path}"
        )
    messages = [str(item.get("message") or "") for _, item in candidates]
    wanted = expected_message.strip() if expected_message else None
    if wanted:
        if not any(wanted in m for m in messages):
            return False, f"transcript has no message containing {wanted!r} (found {messages!r})"
        return True, f"matched {len(candidates)} entry; message {wanted!r} to {recipient!r}"
    for text in reversed(typed):
        if text and any(text in m or m in text for m in messages):
            return True, f"matched typed text {text!r} to {recipient!r}"
    if typed:
        return False, f"transcript message(s) {messages!r} do not match typed text {typed!r}"
    return True, f"matched {len(candidates)} entry to {recipient!r} (no typed text extracted)"


def find_task(tasks: list[dict], target: str) -> tuple[dict | None, str]:
    drive = [t for t in tasks if str(t.get("mode") or "").lower() == "drive"]
    if not drive:
        return None, "history has no Drive-mode task"
    matching = []
    for task in drive:
        for step in task.get("steps") or []:
            if isinstance(step, dict) and is_open_target(step, target):
                matching.append(task)
                break
    if matching:
        matching.sort(key=lambda t: to_unix(t.get("started")) or 0.0, reverse=True)
        return matching[0], f"newest of {len(matching)} Drive task(s) opening {target!r}"
    loose = []
    needle = target.lower()
    for task in drive:
        haystack = [str(task.get("title") or "")]
        haystack.extend(step_line(s) + " " + step_text(s) for s in (task.get("steps") or []) if isinstance(s, dict))
        if needle in " ".join(haystack).lower():
            loose.append(task)
    if loose:
        loose.sort(key=lambda t: to_unix(t.get("started")) or 0.0, reverse=True)
        return loose[0], f"newest of {len(loose)} Drive task(s) mentioning {target!r} (no open step found)"
    return None, f"no Drive-mode task opened {target!r} ({len(drive)} Drive task(s) in history)"


def verify(
    history: Path,
    target: str,
    recipient: str,
    expected_message: str | None,
    transcript_path: Path,
    transcript_arg: str | None,
) -> dict:
    reasons: list[str] = []
    checks: dict[str, bool | None] = {}
    try:
        data = load_json(history)
        tasks = tasks_from(data)
    except (OSError, ValueError) as exc:
        return {
            "target": target,
            "recipient": recipient,
            "history": str(history),
            "pass": False,
            "checks": {},
            "reasons": [f"cannot read history {history}: {exc}"],
            "steps": [],
            "medians_ms": {k: None for k in METRICS},
            "task": None,
        }
    task, why = find_task(tasks, target)
    if task is None:
        return {
            "target": target,
            "recipient": recipient,
            "history": str(history),
            "pass": False,
            "checks": {
                "drive_mode": False,
                "completed_done": False,
                "open_target": False,
                "pick_recipient": False,
                "type_message": False,
                "send_message": False,
                "close_app": False,
                "no_failed_steps": False,
            },
            "reasons": [why],
            "steps": [],
            "medians_ms": {k: None for k in METRICS},
            "task": None,
        }

    steps = [s for s in (task.get("steps") or []) if isinstance(s, dict)]
    mode = str(task.get("mode") or "").lower()
    state = str(task.get("state") or "").lower()
    started = to_unix(task.get("started"))
    ended = to_unix(task.get("ended"))

    checks["drive_mode"] = mode == "drive"
    if mode != "drive":
        reasons.append(f"task mode is {mode!r}, not 'drive'")
    checks["completed_done"] = state == "done"
    if state != "done":
        notes = "; ".join(str(n) for n in (task.get("notes") or []) if n)
        reasons.append(f"task state is {state!r}, not 'done'" + (f" (notes: {notes})" if notes else ""))
    failed = [i + 1 for i, s in enumerate(steps) if not step_ok(s)]
    checks["no_failed_steps"] = not failed
    if failed:
        lines = [step_line(steps[i - 1]) or step_text(steps[i - 1]) for i in failed[:5]]
        reasons.append(f"failed step(s) {failed}: {lines}")

    open_idx = next((i for i, s in enumerate(steps) if step_ok(s) and is_open_target(s, target)), None)
    checks["open_target"] = open_idx is not None
    if open_idx is None:
        reasons.append(f"no successful open step naming {target!r}")
        open_idx = -1

    type_idx = next(
        (i for i in range(open_idx + 1, len(steps)) if step_ok(steps[i]) and step_verb(steps[i]) == "type"), None
    )
    pick_idx = None
    for i in range(open_idx + 1, type_idx if type_idx is not None else len(steps)):
        if step_ok(steps[i]) and is_pick(steps[i]) and not is_send_keyword(steps[i]):
            pick_idx = i
            break
    checks["pick_recipient"] = pick_idx is not None
    if pick_idx is None:
        reasons.append("no click/press/focus step between open and type to pick the recipient")
    elif not mentions_recipient(steps[pick_idx], recipient):
        # Coordinates or element numbers do not name the row; the transcript proves the recipient.
        pass

    typed: list[str] = []
    if type_idx is not None:
        typed = [
            t
            for t in (
                typed_text(steps[j])
                for j in range(type_idx, len(steps))
                if step_ok(steps[j]) and step_verb(steps[j]) == "type"
            )
            if t
        ]
    checks["type_message"] = type_idx is not None and bool(typed)
    if type_idx is None:
        reasons.append("no successful type step after picking the recipient")
    elif not typed:
        reasons.append("typed message text could not be read from the type step")
    if expected_message and typed:
        joined = "\n".join(typed)
        if expected_message.strip() not in joined:
            checks["type_message"] = False
            reasons.append(f"typed text {joined!r} does not contain expected message {expected_message!r}")

    send_idx = None
    transcript_ok = None
    transcript_note = ""
    transcript_checked = False
    if type_idx is not None:
        after_type = range(type_idx + 1, len(steps))
        for i in after_type:
            if step_ok(steps[i]) and is_send_keyword(steps[i]):
                send_idx = i
                break
        required = is_transcript_required(target, transcript_arg)
        if required or transcript_path.is_file():
            transcript_ok, transcript_note = match_transcript(
                transcript_path, started, ended, recipient, typed, expected_message, target, transcript_arg
            )
            transcript_checked = required
            if required and not transcript_ok:
                reasons.append(f"transcript check failed: {transcript_note}")
        if send_idx is None:
            # A label-less click (e.g. `click #7`) or Enter can send; the transcript proves it.
            if transcript_ok is True:
                for i in range(type_idx + 1, len(steps)):
                    if step_ok(steps[i]) and step_verb(steps[i]) in ("click", "press", "double"):
                        send_idx = i
                        break
            else:
                for i in range(type_idx + 1, len(steps)):
                    line = step_line(steps[i]).lower()
                    text = step_text(steps[i]).lower()
                    if step_ok(steps[i]) and ("sent" in text or "press enter" in line):
                        send_idx = i
                        break
        checks["send_message"] = send_idx is not None
        if send_idx is None:
            reasons.append("no send step (Send button or enter/return) after the message was typed")
        else:
            checks["transcript"] = transcript_ok if transcript_checked else None
        if required:
            checks["transcript"] = bool(transcript_ok)
    else:
        checks["send_message"] = False
        checks["transcript"] = False if is_transcript_required(target, transcript_arg) else None
        reasons.append("cannot check send/transcript without a type step")

    close_idx = None
    if send_idx is not None:
        for i in range(send_idx + 1, len(steps)):
            if step_ok(steps[i]) and is_close(steps[i]):
                close_idx = i
                break
    checks["close_app"] = close_idx is not None
    if close_idx is None:
        reasons.append("no close/quit step after sending")

    overall = (
        all(v is True for k, v in checks.items() if v is not None and k != "transcript")
        and checks.get("transcript") is not False
    )
    if any(v is False for v in checks.values()):
        overall = False

    out_steps = []
    for i, step in enumerate(steps):
        timings = step_timings(step)
        out_steps.append(
            {
                "index": i + 1,
                "line": step_line(step),
                "text": step_text(step),
                "status": step.get("status"),
                "ok": step_ok(step),
                "via": step.get("via"),
                **timings,
            }
        )
    timed = [s for s in out_steps if s["step_total"] is not None]
    task_medians = {key: _median([s[key] for s in timed if s[key] is not None]) for key in METRICS}
    return {
        "target": target,
        "recipient": recipient,
        "history": str(history),
        "transcript": str(transcript_path),
        "transcript_required": is_transcript_required(target, transcript_arg),
        "transcript_note": transcript_note,
        "pass": overall,
        "checks": checks,
        "reasons": reasons,
        "task": {
            "id": task.get("id"),
            "run": task.get("run"),
            "title": task.get("title"),
            "state": task.get("state"),
            "mode": task.get("mode"),
            "started_unix": started,
            "ended_unix": ended,
            "duration_s": round(ended - started, 2) if started is not None and ended is not None else None,
            "selection": why,
        },
        "steps": out_steps,
        "medians_ms": task_medians,
    }


def baseline_from(path: Path) -> tuple[dict, str]:
    data = load_json(path)
    if isinstance(data, dict) and isinstance(data.get("medians_ms"), dict):
        med = {key: _num(data["medians_ms"].get(key)) for key in METRICS}
        return med, f"summary {path}"
    tasks = tasks_from(data)
    drive = [t for t in tasks if str(t.get("mode") or "").lower() == "drive"]
    pool = drive if any((t.get("steps") for t in drive)) else tasks
    steps = [s for t in pool for s in (t.get("steps") or []) if isinstance(s, dict)]
    return medians(steps), f"history {path} ({len(steps)} step(s), {len(pool)} task(s))"


def print_report(result: dict, baseline_path: Path | None, baseline_steps: str | None) -> None:
    target = result["target"]
    print(f"task:        {target} (recipient {result['recipient']})")
    print(f"history:     {result['history']}")
    task = result.get("task")
    if task:
        print(
            f"selected:    {task.get('state')} {task.get('mode')} task {task.get('id')} "
            f"({task.get('title')!r}) — {task.get('selection')}"
        )
        if task.get("duration_s") is not None:
            print(f"task time:   {task['duration_s']:.2f} s")
    print(f"transcript:  {result.get('transcript')} ({result.get('transcript_note') or 'not checked'})")
    print()
    if result["steps"]:
        print(f"{'#':>2}  {'line':<46} {'status':<7} {'think':>8} {'send':>8} {'see':>7} {'act':>7} {'total':>8}")
        for s in result["steps"]:
            line = s["line"]
            if len(line) > 46:
                line = line[:43] + "..."
            print(
                f"{s['index']:>2}  {line:<46} {str(s['status']):<7} {_ms(s['think']):>8} "
                f"{_ms(s['send']):>8} {_ms(s['see']):>7} {_ms(s['act']):>7} {_ms(s['step_total']):>8}"
            )
        med = result["medians_ms"]
        print(
            f"\nmedian ms:   think {_ms(med['think'])} | send {_ms(med['send'])} | see {_ms(med['see'])} | "
            f"act {_ms(med['act'])} | model(think+send) {_ms(med['model_total'])} | step {_ms(med['step_total'])}"
        )
    else:
        print("no steps in the selected task")
    print("\nchecks:")
    for key, value in result["checks"].items():
        mark = "n/a" if value is None else ("ok" if value else "FAIL")
        print(f"  {key:<16} {mark}")
    if result["reasons"]:
        print("\nreasons:")
        for reason in result["reasons"]:
            print(f"  - {reason}")
    if baseline_path is not None:
        try:
            base, label = baseline_from(baseline_path)
        except (OSError, ValueError) as exc:
            print(f"\nbaseline:    cannot read {baseline_path}: {exc}")
        else:
            cur = result["medians_ms"]
            print(f"\nbaseline:    {label}")
            print(f"{'metric':<12} {'before':>10} {'after':>10} {'delta':>10} {'change':>9}")
            for key in METRICS:
                b, c = base.get(key), cur.get(key)
                if b is None or c is None:
                    print(f"{key:<12} {_ms(b):>10} {_ms(c):>10} {'-':>10} {'-':>9}")
                    continue
                delta = c - b
                pct = f"{delta / b * 100:+.1f}%" if b else "-"
                print(f"{key:<12} {b:>10.1f} {c:>10.1f} {delta:>+10.1f} {pct:>9}")
    print()
    print("PASS" if result["pass"] else "FAIL")


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("positional", nargs="*", help="[TARGET] [HISTORY.json] in either order")
    ap.add_argument("--target", help="app name Rashy was asked to open (e.g. SafeChat)")
    ap.add_argument("--history", type=Path, default=None, help=f"history.json (default: {DEFAULT_HISTORY})")
    ap.add_argument("--recipient", default="Amma", help="recipient picked in the test target (default: Amma)")
    ap.add_argument("--message", default=None, help="expected message text (optional)")
    ap.add_argument(
        "--transcript", type=Path, default=None, help=f"SafeChat transcript log (default: {DEFAULT_TRANSCRIPT})"
    )
    ap.add_argument("--baseline", type=Path, default=None, help="before summary JSON (--json-out) or history.json")
    ap.add_argument("--json-out", type=Path, default=None, help="write the current summary JSON for --baseline")
    a = ap.parse_args(argv)
    target = a.target
    history = a.history
    for item in a.positional:
        looks_json = item.lower().endswith(".json") or Path(item).expanduser().is_file()
        if history is None and looks_json:
            history = Path(item)
        elif target is None:
            target = item
        elif history is None:
            history = Path(item)
        else:
            ap.error(f"unexpected argument: {item}")
    if target is None:
        ap.error("a target app name is required (e.g. SafeChat)")
    a.target = target
    a.history = history or DEFAULT_HISTORY
    a.history = a.history.expanduser()
    a.transcript = (a.transcript or DEFAULT_TRANSCRIPT).expanduser()
    if a.baseline is not None:
        a.baseline = a.baseline.expanduser()
    if a.json_out is not None:
        a.json_out = a.json_out.expanduser()
    return a


def main(argv: list[str] | None = None) -> int:
    a = parse_args(argv)
    result = verify(
        a.history,
        a.target,
        a.recipient,
        a.message,
        a.transcript,
        str(a.transcript) if a.transcript != DEFAULT_TRANSCRIPT else None,
    )
    print_report(result, a.baseline, None)
    if a.json_out is not None:
        a.json_out.parent.mkdir(parents=True, exist_ok=True)
        a.json_out.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"summary written: {a.json_out}")
    return 0 if result["pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
