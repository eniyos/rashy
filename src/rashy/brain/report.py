"""Structured end-of-task report: RESULT / STEPS / EVIDENCE / UNVERIFIED-ISSUES."""

from __future__ import annotations

from urllib.parse import urlsplit

from ..commands import MUTATING, Command
from ..redact import redact

RUNG_CLI = "CLI/URI"
RUNG_KEYBOARD = "keyboard"
RUNG_ACCESS = "accessibility"
RUNG_COORDS = "vision/coords"

# Commands that are actions taken (not replies, notes, waits, or drawings).
STEP_VERBS = set(MUTATING)


def rung_of(cmd: Command | str) -> str:
    """The action-ladder rung a command belongs to (user playbook)."""
    verb = cmd if isinstance(cmd, str) else cmd.verb
    if verb == "open":
        return RUNG_CLI
    if verb in ("press", "type", "hold", "release"):
        if not isinstance(cmd, str) and cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse":
            return RUNG_COORDS
        return RUNG_KEYBOARD
    if verb in ("el_press", "el_type", "el_focus"):
        return RUNG_ACCESS
    if verb in ("click", "double", "drag", "scroll", "move", "copy", "point"):
        return RUNG_COORDS
    return "other"


def _shape_url(text: str) -> str:
    """Scheme, host and path only: query values and fragments can hold the
    user's search terms or personal data, so they are elided."""
    raw = text.strip()
    try:
        parts = urlsplit(raw)
    except ValueError:
        return "link"
    if parts.scheme.lower() == "mailto":
        return "mailto draft"
    if not parts.scheme or not parts.netloc:
        return "link"
    path = parts.path if len(parts.path) <= 40 else parts.path[:37] + "..."
    query = "?…" if parts.query else ""
    return f"{parts.netloc}{path}{query}"


def action_label(cmd: Command) -> str:
    """A privacy-safe one-line description of an action: typed text, point
    instructions and URL query values are never included."""
    verb = cmd.verb
    if verb in ("type", "el_type"):
        return "type [redacted]"
    if verb == "point":
        return "point"
    if verb == "open":
        text = str(cmd.args.get("text") or "")
        if "://" in text or text.lower().startswith("mailto:"):
            return f"open {_shape_url(text)}"
        return f"open {text[:60]}".strip()
    if verb == "el_press":
        el = cmd.args.get("element") or {}
        role = str(el.get("role") or "element")
        return f"{cmd.as_written} ({role})"
    if verb == "el_focus":
        el = cmd.args.get("element") or {}
        role = str(el.get("role") or "element")
        return f"focus #{cmd.args.get('el')} ({role})"
    if verb == "press":
        return "press " + "+".join(cmd.args.get("keys") or [])
    if verb in ("hold", "release"):
        return f"{verb} {cmd.args.get('key') or 'key'}"
    if verb in ("click", "double", "move"):
        extra = cmd.args.get("button")
        suffix = f" {extra}" if extra and extra != "left" else ""
        return f"{verb} {cmd.args.get('x')} {cmd.args.get('y')}{suffix}"
    if verb == "drag":
        return f"drag {cmd.args.get('x1')} {cmd.args.get('y1')} {cmd.args.get('x2')} {cmd.args.get('y2')}"
    if verb == "scroll":
        return f"scroll {cmd.args.get('x')} {cmd.args.get('y')} {cmd.args.get('dx')} {cmd.args.get('dy')}"
    if verb == "copy":
        return "copy region"
    return cmd.as_written[:80]


def _safe(text: object, limit: int = 200) -> str:
    line = " ".join(redact(str(text or "")).split())
    return line if len(line) <= limit else line[: limit - 1] + "…"


def _step_ok(timing) -> bool:
    extra = timing.extra
    if extra.get("verdict") == "deny" or extra.get("error"):
        return False
    if extra.get("skipped") or extra.get("repeat_skipped"):
        return False
    return True


def steps_from_timings(timings) -> list[dict]:
    """One entry per executed action command, in order: action + rung."""
    out: list[dict] = []
    for t in timings:
        extra = t.extra
        step = extra.get("step")
        if not isinstance(step, dict):
            continue
        ok = _step_ok(t)
        entry = {"action": step.get("action", ""), "rung": step.get("rung", "other"), "ok": ok}
        if extra.get("error"):
            entry["error"] = _safe(extra["error"], 80)
        elif extra.get("verdict") == "deny":
            entry["blocked"] = True
        out.append(entry)
    return out


def steps_line(steps: list[dict]) -> str:
    if not steps:
        return "none"
    parts = []
    for s in steps:
        mark = "" if s.get("ok", True) else " (not run)" if s.get("blocked") else " (failed)"
        parts.append(f"{s['action']} [{s['rung']}]{mark}")
    return "; ".join(parts)


def format_report(report: dict) -> str:
    result = report.get("result") or "unknown"
    steps = report.get("steps") or []
    evidence = report.get("evidence") or []
    issues = report.get("unverified") or []
    return "\n".join(
        [
            f"RESULT: {result}",
            f"STEPS: {steps_line(steps)}",
            "EVIDENCE: " + ("; ".join(evidence) if evidence else "none"),
            "UNVERIFIED / ISSUES: " + ("; ".join(issues) if issues else "none"),
        ]
    )


def build_report(
    *,
    status: str,
    summary: str,
    error: str | None,
    verified_p: float | None,
    timings,
    turns: int,
    dry_run: bool = False,
    app: str = "",
    screen_changed: bool = False,
) -> dict:
    """Assemble the structured end-of-task report from what actually happened."""
    steps = steps_from_timings(timings)
    ran = [s for s in steps if s.get("ok")]
    failed = [s for s in steps if not s.get("ok")]
    evidence: list[str] = []
    issues: list[str] = []

    if status == "done":
        line = _safe(summary or "done", 200)
        if verified_p is not None:
            evidence.append(f"verifier step_done p={verified_p:.2f} accepted the done claim")
        elif dry_run:
            issues.append("dry-run: commands were recorded, not executed")
        else:
            issues.append("the done claim was not checked by the verifier")
        if ran:
            evidence.append(f"{len(ran)} action(s) ran without error")
        if screen_changed:
            evidence.append("the screen changed after an action")
        if summary:
            evidence.append(f"summary: {_safe(summary, 160)}")
        if not ran and not verified_p:
            evidence.append("no mutating action ran")
        if app:
            evidence.append(f"app: {_safe(app, 60)}")
    elif status == "asked":
        line = f"asked the user: {_safe(summary, 160)}" if summary else "asked the user"
        issues.append("waiting for the user to answer")
    else:
        reason = _safe(error or summary or status, 220)
        line = f"not finished ({status})" + (f": {reason}" if reason else "")
        if error:
            issues.append(_safe(error, 220))
        elif status == "max_turns":
            issues.append(f"stopped after {turns} turn(s) without finishing")
        elif status == "timeout":
            issues.append("task exceeded its time limit")
        elif status == "stopped":
            issues.append("task was stopped")
        else:
            issues.append(f"task ended as {status}")
        if ran:
            evidence.append(f"{len(ran)} action(s) ran without error")
        if screen_changed:
            evidence.append("the screen changed after an action")
        if failed:
            evidence.append(f"{len(failed)} action(s) failed or were blocked")
        if not steps:
            evidence.append("no mutating action ran")
        if verified_p is not None:
            evidence.append(f"verifier step_done p={verified_p:.2f}")
        if app:
            evidence.append(f"app: {_safe(app, 60)}")

    return {
        "result": line,
        "steps": steps,
        "evidence": evidence,
        "unverified": issues,
        "status": status,
        "turns": turns,
        "verified_p": verified_p,
    }
