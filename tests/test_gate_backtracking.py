"""The deny patterns stay linear on adversarial input (review of #321).

Every prefix with every unit of clients/brain/gate/tests/fixtures/backtracking.json
(pieces of each alternative of the deny patterns) is repeated n times and to
the 2,000-character `type` cap. A search must not grow faster than linear and
must finish well under 30 ms at the cap. clients/brain/gate/tests/backtracking.rs
runs the same list on the Rust engine.
"""

import json
import os
import queue
import subprocess
import sys
import threading
import time
from pathlib import Path

from rashy.safety import gate as g

DATA = json.loads(
    (Path(__file__).resolve().parents[1] / "clients/brain/gate/tests/fixtures/backtracking.json").read_text(
        encoding="utf-8"
    )
)
CHECKS = {
    "deny": lambda t: g.DENY_TEXT.search(g.normalize_for_deny(t)),
    "windows": g.windows_deny,
    "windows_ask": g.windows_asks,
}
# Below this a best-of timing is mostly noise, so a bigger text is only
# judged once its own time clears it.
FLOOR_MS = 0.5
# Timer granularity and first-call jitter at sub-millisecond scale.
MIN_MS = 0.05
# Linear growth follows the input's size ratio. Allow twice the linear
# expectation: a 4x longer text may take 8x as long, which a doubled linear
# cost already trips, while scheduler jitter stays far under it.
LINEAR_TOLERANCE = 2.0
# Python 3.11 to 3.13 on an M-series Mac: the slowest unit takes about 2.5 ms
# at the cap, and a loaded runner adds to that; only a real regression (growth
# past the tolerance above, or seconds here) should fail.
CAP_MS = 30.0
# A search this slow at a small size is exponential: fail before larger ones.
ABORT_MS = 200.0


def _ms(check, text: str, runs: int = 5) -> float:
    best = float("inf")
    for _ in range(runs):
        start = time.perf_counter()
        check(text)
        best = min(best, time.perf_counter() - start)
    return best * 1000


# Best-of runs for each try: a pair or a cap time fails only when every try
# fails (other work on the machine makes single timings noisy).
TRIES = (5, 15, 31)


def _grows(check, small: str, big: str):
    """The two timings when the bigger text grows past the linear expectation on every try."""
    span = len(big) / len(small)
    # Comparing two sizes that differ 4x keeps the linear signal clear of
    # jitter: linear is 4x, quadratic is 16x, and the line is at 8x.
    allowed = LINEAR_TOLERANCE * span
    last = None
    for runs in TRIES:
        s, b = _ms(check, small, runs), _ms(check, big, runs)
        if not (b > FLOOR_MS and b > allowed * s + MIN_MS):
            return None
        last = (s, b)
    return last


def _whole(prefix: str, unit: str, length: int) -> str:
    """The prefix and as many whole units as fit in length characters (a cut
    unit can end in a match, which answers early and hides the growth)."""
    return prefix + unit * max(1, (length - len(prefix)) // len(unit))


# Python cannot interrupt a running regex, so the sweep runs in a child
# process. The child says "ready" once it has imported the gate (a cold start
# on a CI runner takes seconds and is not a case), names each case before it
# starts and times it itself: a case over CASE_S fails with its time. A case
# that never answers is exponential: after STALL_S of silence the test stops
# the child and fails with that case. Labels are ASCII (`!a`), so the pipe's
# encoding cannot crash the child (Windows writes pipes in the ANSI code page).
STARTUP_S = 120.0
CASE_S = 10.0
STALL_S = 120.0


def _sweep(say) -> None:
    say("ready")
    for prefix in DATA["prefixes"]:
        for unit in DATA["units"]:
            for name, check in CHECKS.items():
                label = f"{name} {prefix!a} + {unit!a}"
                say(f"case {label}")
                start = time.perf_counter()
                # A single run can pause on a loaded CI runner; an exponential case stays slow every run.
                aborted = next((n for n in DATA["sizes"] if _ms(check, prefix + unit * n, 3) > ABORT_MS), None)
                if aborted is not None:
                    say(f"slow {label} x {aborted}: over {ABORT_MS} ms")
                    continue
                quarter_text = _whole(prefix, unit, DATA["cap"] // 4)
                cap_text = _whole(prefix, unit, DATA["cap"])
                # Only runs with the same answer compare: a match ends early.
                if bool(check(quarter_text)) == bool(check(cap_text)):
                    pairs = [(quarter_text, cap_text, "quarter cap to cap")]
                else:
                    small_n, big_n = DATA["sizes"][-2:]
                    pairs = [(prefix + unit * small_n, prefix + unit * big_n, "x 40 to x 80")]
                for small, big, what in pairs:
                    grown = _grows(check, small, big)
                    if grown:
                        say(f"slow {label}: {what} {grown[0]:.2f} -> {grown[1]:.2f} ms")
                if all(_ms(check, cap_text, runs) > CAP_MS for runs in TRIES):
                    say(f"slow {label}: over {CAP_MS} ms at the cap")
                took = time.perf_counter() - start
                if took > CASE_S:
                    say(f"slow {label}: the case took {took:.1f} s")
    say("done")


def test_every_deny_pattern_stays_linear_on_adversarial_repeats():
    child = subprocess.Popen(
        [sys.executable, __file__],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "PYTHONIOENCODING": "utf-8"},
    )
    lines: queue.Queue = queue.Queue()

    def read() -> None:
        for line in child.stdout:
            lines.put(line)
        lines.put(None)  # end of output: the child exited

    threading.Thread(target=read, daemon=True).start()
    slow, other, current, ready, finished = [], [], "start", False, False
    try:
        while not finished:
            try:
                line = lines.get(timeout=STALL_S if ready else STARTUP_S)
            except queue.Empty:
                wait = f"no answer in {STALL_S:.0f} s (exponential)" if ready else f"not ready in {STARTUP_S:.0f} s"
                slow.append(f"{current}: {wait}")
                break
            if line is None:
                break
            line = line.rstrip("\n")
            if line == "ready":
                ready = True
            elif line.startswith("case "):
                current = line[5:]
            elif line.startswith("slow "):
                slow.append(line[5:])
            elif line == "done":
                finished = True
            else:
                other.append(line)
    finally:
        child.kill()
        child.wait()
    output = "\n".join(other[-30:])
    assert finished or slow, f"the sweep stopped at {current} (exit {child.returncode}):\n{output}"
    assert not slow, "\n".join(slow)


if __name__ == "__main__":
    _sweep(lambda line: print(line, flush=True))
