"""Per-run bridge from the streaming planner to an acknowledging client."""

import asyncio
import base64
import math
import os
import uuid
from contextlib import suppress
from io import BytesIO

from PIL import Image
from .. import draw
from ..act.quartz import DryRunBackend
from ..act.executor import Executor, ExecResult
from ..brain.loop import STOPPED_BEFORE_SEND, Brain
from ..brain.prompt import named_target_matches
from ..clock import ActionTiming
from ..commands import (
    COORD_VERBS,
    ELEMENT_REF_VERBS,
    GUIDE_VERBS,
    MUTATING,
    Command,
    describe_command,
    element_name,
    parse_line,
)
from ..open_links import BROWSER_OPEN_CAPABILITY
from ..elements import _clean_text
from ..platforms import resolve_platform
from ..act.keys import normalize_key
from ..safety.gate import MODIFIER_KEYS, SafetyGate, _unside
from ..tasks.routines import Recording


def target(cmd, frame):
    if cmd.verb in ELEMENT_REF_VERBS:
        el = cmd.args["element"]
        return dict(x=el["x"] + el["w"] // 2, y=el["y"] + el["h"] // 2, display=frame.meta.get("display", 0))
    if cmd.verb not in COORD_VERBS:
        return None
    a = cmd.args
    return dict(
        x=a.get("x", a.get("x1")),
        y=a.get("y", a.get("y1")),
        display=frame.meta.get("display", 0),
    )


CLIPBOARD_NOTICE = "I copied a picture to your clipboard. It replaced what you had copied before."

# Windows Drive types one character per SendInput call with a 15 ms pause
# (keys.rs TYPE_GAP_MS, public #939, #1129): 1,000 characters take about 15 s,
# inside the 30 s the brain waits for a command. A longer line is refused here
# before it gets a command id, and the model is told to split it.
WINDOWS_DRIVE_TYPE_CHARS = 1_000


def type_too_long(cmd: Command, mode: str, platform: str | None) -> str | None:
    """The refusal for a Windows Drive `type` line over
    WINDOWS_DRIVE_TYPE_CHARS characters, else None."""
    if cmd.verb != "type" or mode != "drive" or resolve_platform(platform) != "windows":
        return None
    n = len(cmd.args.get("text", ""))
    if n <= WINDOWS_DRIVE_TYPE_CHARS:
        return None
    return (
        f"type of {n} characters refused: Windows Drive types at most {WINDOWS_DRIVE_TYPE_CHARS} "
        f"characters in one type line. Nothing was typed. Split the text into type lines of at most "
        f"{WINDOWS_DRIVE_TYPE_CHARS} characters each."
    )


def crop_png(frame, a):
    """`copy X Y W H`: that region of `frame` as a base64 PNG with its size,
    clipped to the frame, or None when nothing of it is inside."""
    try:
        img = Image.open(BytesIO(frame.jpeg))
        box = (max(0, a["x"]), max(0, a["y"]), min(img.width, a["x"] + a["w"]), min(img.height, a["y"] + a["h"]))
        if box[2] - box[0] < 2 or box[3] - box[1] < 2:
            return None
        crop = img.crop(box).convert("RGB")
        buf = BytesIO()
        crop.save(buf, "PNG")
    except Exception:
        return None
    return dict(png=base64.b64encode(buf.getvalue()).decode("ascii"), width=crop.width, height=crop.height)


# Coordinate lines that post no input and read the turn's own frame (the
# brain crops inspect's zoom from it before the client runs the line): a
# screen that changed since cannot make them act on the wrong thing.
READS_ITS_FRAME = frozenset({"inspect"})


def stale(cmd, frame, latest, now):
    if cmd.verb in ELEMENT_REF_VERBS:
        return False  # the client re-reads the element itself before acting
    if cmd.verb in READS_ITS_FRAME:
        return False  # posts no input; its zoom comes from the turn's own frame (public #938)
    point = target(cmd, frame)
    if not point or latest is frame or now - frame.t <= 1.5:
        return False
    if (frame.width, frame.height, frame.meta.get("display")) != (
        latest.width,
        latest.height,
        latest.meta.get("display"),
    ):
        return True
    if frame.jpeg == latest.jpeg:
        return False
    x, y = point["x"], point["y"]
    u, v = cmd.args.get("x2", x), cmd.args.get("y2", y)
    box = (min(x, u) - 8, min(y, v) - 8, max(x, u) + 9, max(y, v) + 9)

    def pixels(f):
        with Image.open(BytesIO(f.jpeg)) as im:
            return im.crop(box).tobytes()

    return pixels(frame) != pixels(latest)


# How many stale_target refusals (nothing was posted for any of them) are
# recovered before the task stops honestly: a second refusal on the same
# target, or three in a row across targets with no action succeeding in
# between. Without this a planner retries the same click with small jitter on
# an animating screen until max_turns.
STALE_TARGET_SAME_LIMIT = 2
STALE_TARGET_STREAK_LIMIT = 3
STALE_TARGET_RADIUS = 48  # frame pixels: points this close are the same target
STALE_TARGET_HINT = (
    "the screen changed around that target since your screenshot. Do not repeat the same line: "
    "plan from the new screenshot and try a different approach — an element line (press #N, "
    "click #N, type #N), the keyboard, or the fresh coordinates when the screen moved — or say "
    "what is blocking you."
)
STALE_TARGET_NOTES = {
    "click": "the screen kept changing where I needed to click",
    "double": "the screen kept changing where I needed to click",
    "el_press": "the screen kept changing where I needed to click",
    "drag": "the screen kept changing where I needed to drag",
    "scroll": "the screen kept changing where I needed to scroll",
    "type": "the screen kept changing where I needed to type",
    "el_type": "the screen kept changing where I needed to type",
    "el_focus": "the screen kept changing where I needed to type",
    "move": "the screen kept changing where I needed to point",
}
STALE_TARGET_NOTE = "the screen kept changing around the target"


def stale_target_key(cmd, frame):
    """What a stale_target refusal aimed at, for grouping repeated attempts:
    ("el", #N, role, name) for an element line, ("pt", x, y) for a
    coordinate line, None otherwise."""
    if cmd.verb in ELEMENT_REF_VERBS:
        el = cmd.args.get("element")
        if isinstance(el, dict):
            return ("el", cmd.args.get("el"), str(el.get("role") or ""), element_name(el))
        return None
    p = target(cmd, frame)
    if p and isinstance(p.get("x"), (int, float)) and isinstance(p.get("y"), (int, float)):
        return ("pt", p["x"], p["y"])
    return None


def same_stale_target(a, b, radius=STALE_TARGET_RADIUS):
    """True when two stale_target keys name the same target (coordinate
    jitter within `radius` frame pixels counts as the same point)."""
    if a is None or b is None or a[0] != b[0]:
        return False
    if a[0] == "el":
        return a == b
    return math.hypot(a[1] - b[1], a[2] - b[2]) <= radius


def _reported_name(name: str) -> str:
    """A client's held-key name as the gate names it: mouse_left -> mouse,
    ctrl -> control, alt -> option, win -> cmd, rightctrl -> control. A name
    normalize_key does not know stays as sent, lowercased."""
    k = name.strip().lower()
    if k.startswith("mouse"):
        return "mouse"
    return _unside(normalize_key(k) or k)


class WireGate(SafetyGate):
    def __init__(self, session, decider):
        self.s = session
        cfg = session.cfg
        live = session.mode != "dry-run"
        super().__init__(
            decider,
            live=live,
            confirm=self.ask,
            threshold=cfg.risk_threshold,
            timeout_s=cfg.risk_timeout_s,
            # risk_check = "off" only applies to dry runs. In background and
            # drive mode, sends, deletes, purchases, payments and credentials
            # are always risk-checked, whatever the config file says; they ask
            # first unless the user turned confirmations off in the app.
            mode=cfg.risk_check if not live else "mutating",
            confirmations=getattr(session, "confirmations", True),
            platform=getattr(session, "platform", None),
            fast_path=cfg.risk_fast_path,
        )

        self.held = session.held
        self.line = session.typed_line

    def reported_held(self) -> set[str]:
        """Keys the client says are down (client.state `held`), named as the
        gate names them (mouse_left is the mouse). The Windows and Linux
        clients send ctrl, alt and win, the gate's rules say control, option
        and cmd, so each name goes through normalize_key and loses its side
        (rightctrl is control). A report the gate cannot read counts as every
        modifier held."""
        names = self.s.state.get("held") or []
        if not isinstance(names, list) or not all(isinstance(k, str) for k in names):
            return set(MODIFIER_KEYS)
        return {_reported_name(k) for k in names}

    # The gate's own held set holds only keys it approved; the client
    # reports what is really down. After a desync (a reconnect with cmd
    # still down, the set cleared on Paused or Listening) either can miss a
    # key, so a key either one holds counts: `press delete` under a reported
    # cmd asks like `press cmd+delete`.
    def held_keys(self, held=()):
        return super().held_keys(set(held) | self.reported_held())

    def mouse_held(self, held=()):
        return super().mouse_held(set(held) | self.reported_held())

    async def ask(self, cmd, verdict):
        s = self.s
        key = uuid.uuid4().hex
        await s.label("Waiting for you")
        # A floor on the target names what the line lands on: `press space
        # (button "Delete selected")`, `press #2 (button "OK" in dialog ...)`.
        target = (
            verdict.reason.removeprefix("target is ")
            if verdict.reason.startswith("target is ")
            else (verdict.reason if verdict.reason.startswith("the focused element") else "")
        )
        what = f"{cmd.raw} ({target})" if target else describe_command(cmd)
        approved = await s.request(
            key,
            "confirm.request",
            60,
            confirm_id=key,
            cmd_id=s.cmd_id,
            summary=what + (" (held: " + ", ".join(sorted(self.held)) + ")" if self.held else ""),
            countdown_s=60,
        )
        await s.label("Working")
        return approved is True

    async def finalize(self, cmd, v):
        v = self.ordered_verdict(cmd, v)
        s = self.s
        await s.emit(
            "computer.safety.finished",
            cmd_id=s.cmd_id,
            outcome="block" if v.action == "deny" else v.action,
            risk=v.risk,
            reason=v.reason,
        )
        return await super().finalize(cmd, v)


class DryRunOnly(ValueError):
    """A scripted (fake:) planner asked to act outside dry-run."""

    MESSAGE = (
        "The Demo model is scripted and runs in dry-run only. "
        "Switch to Dry-run, or pick a real model for Background or Drive."
    )

    def __init__(self, message: str = MESSAGE):
        super().__init__(message)


# How the apps name each keyed vendor (Settings > Models).
VENDOR_NAMES = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Gemini",
    "deepseek": "DeepSeek",
    "vercel": "Vercel AI Gateway",
    "typesafe": "Typesafe",
}


class MissingKey(ValueError):
    """The chosen model needs an API key that is not set (code `missing_key`).

    The message leads with "No key for <provider>." so it survives the Mac
    overlay's 40 characters."""

    def __init__(self, vendor: str, env: str, platform: str | None = None):
        """`platform`: the client's, from session.create (the Mac app sends none)."""
        self.vendor, self.env = vendor, env
        name = VENDOR_NAMES.get(vendor, vendor)
        if os.environ.get("RASHY_APP_KEYS") is not None:
            # Rashy.app started this brain (cli.APP_KEYS_ENV) and strips
            # inherited keys from it: a variable would never reach it.
            super().__init__(f"No key for {name}. Paste it in Settings > Models.")
        elif platform == "windows":
            # The Windows client has no settings screen. The brain keeps the
            # user's environment, and setx keeps the key for every later start.
            super().__init__(f"No key for {name}. Run setx {env} <your key> in a terminal, then start Rashy again.")
        elif platform == "linux":
            super().__init__(f"No key for {name}. Run export {env}=<your key>, then start Rashy from that terminal.")
        else:
            super().__init__(f"No key for {name}. Add it in Settings > Models, or export {env}=<your key>.")


SCRIPTED_VENDORS = {"fake"}


def scripted(spec: str | None) -> bool:
    """True for providers that replay a fixed script instead of looking at the screen."""
    return (spec or "").partition(":")[0].strip().lower() in SCRIPTED_VENDORS


class WireSink(Executor):
    def __init__(self, session, scripted=False):
        super().__init__(DryRunBackend(), session.clock)
        self.s = session
        # Set when a scripted planner drives this sink: its lines never leave dry-run.
        self.scripted = scripted
        self.clipboard_said = False
        # The brain's stop check (SessionBrain sets it): asked again after the
        # last await before a line is posted.
        self.stopping = lambda: False
        self.releasing = lambda: False

    async def execute(self, cmd, frame):
        s = self.s
        if self.scripted and not s.scripted_ok(s.mode):
            return ExecResult(cmd, error="dry_run_only")
        if s.mode == "guide" and cmd.verb not in GUIDE_VERBS:
            # The brain refuses these first; this holds even if a caller skips it.
            return ExecResult(cmd, error="guide_mode: Guide never acts")
        if (
            cmd.verb == "open"
            and cmd.args.get("browser")
            and (s.local or resolve_platform(s.platform) != "macos" or BROWSER_OPEN_CAPABILITY not in s.capabilities)
        ):
            return ExecResult(cmd, error="open_browser_unsupported")
        if cmd.verb == "say":
            await s.emit("say", text=cmd.args["text"])
        if cmd.verb == "task":
            await s.publish_tasks()
        if s.local:
            s.sent_cmd_id = s.cmd_id  # runs here, in the brain: not withdrawn
            res = await super().execute(cmd, frame)
            if cmd.verb == "scroll" and res.error is None:
                s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
            return res
        s.validate_mode(s.mode)
        if stale(cmd, frame, s.ring.newest(), s.clock.now()):
            return ExecResult(cmd, error="stale_target")
        if cmd.verb == "inspect":
            await s.emit("ink.draw", shape="rect", params=cmd.args, color="#4285ff", ttl_ms=1200)
        item = dict(
            cmd_id=s.cmd_id,
            line=cmd.raw,
            seq=frame.seq,
            frame_seq=frame.seq,
            mode=s.mode,
        )
        if point := target(cmd, frame):
            item["target"] = point
        if cmd.verb == "copy":
            # The picture is cut from the frame the model looked at, so it is
            # exactly what it asked for and nothing the client did not send.
            image = crop_png(frame, cmd.args)
            if image is None:
                return ExecResult(cmd, error="bad_command: nothing to copy in that region")
            item["image"] = image
        if cmd.verb in ELEMENT_REF_VERBS:
            if cmd.args.get("table") is None:
                return ExecResult(cmd, error="no element table")
            # The client resolves #N in this table and re-reads the element.
            item["element"] = dict(table=cmd.args["table"], n=cmd.args["el"])
            if cmd.args.get("ax_only"):
                # The line took the gate's fast path: no click or keys at the
                # element's centre if AX focus fails (ax_focus_failed).
                item["ax_only"] = True
        decided = s.clock.now()
        await s.label("Working")
        if self.stopping():
            # A stop or interrupt landed while the label went out: post nothing.
            return ExecResult(cmd, error=STOPPED_BEFORE_SEND)
        if cmd.verb != "release" and not self.releasing() and s.frame_hold(frame) is not None:
            # A hold can arrive during the gate, confirmation or label. Even
            # after recovery this line still belongs to its pre-hold frame.
            return ExecResult(cmd, error=s.held_message())
        s.sent_cmd_id = s.cmd_id
        reply = await s.request(s.cmd_id, "computer.commands", 30, cmds=[item])
        if not reply or reply.get("ok") is not True:
            return ExecResult(cmd, error=(reply or {}).get("error") or "no acknowledgement")
        if cmd.verb in MUTATING:
            acked = s.clock.now()
            s.acted.append((acked, cmd.verb, cmd.raw))
            s.action_times.append(
                dict(
                    line=cmd.raw,
                    frame_t=frame.t,
                    decided_t=decided,
                    posted_t=client_to_session(reply.get("at"), s.ring.newest()),
                    acked_t=acked,
                )
            )
        if cmd.verb == "copy" and s.mode != "dry-run" and not self.clipboard_said:
            # The picture replaced whatever the user had copied: say so, once per task.
            self.clipboard_said = True
            await s.emit("say", text=CLIPBOARD_NOTICE)
        if cmd.verb == "scroll":  # "again" / "a little more" repeat it (instant.py)
            s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
        at = reply.get("at")
        client_t = (
            float(at) if isinstance(at, (int, float)) and not isinstance(at, bool) and math.isfinite(at) else None
        )
        result = ExecResult(cmd, posted_t=s.clock.now(), posted_client_t=client_t)
        observed = reply.get("observed")
        if cmd.verb == "open" and isinstance(observed, dict) and observed.get("open") in OPEN_KINDS:
            result.opened_kind = observed["open"]
        if cmd.verb == "open" and s.mode == "drive" and isinstance(observed, dict):
            display = observed.get("opened_app")
            if isinstance(display, str) and display.isprintable() and len(display) <= 256:
                result.opened_app = display
        return result


# Client refusals the planner can work around. Nothing was posted for any of
# them, so another turn is safe. A safety denial, a failed post or anything
# unknown still stops the task, and so does every refusal in Drive mode, where
# the real pointer and keyboard are in play.
# What a client's `observed.open` may say an `open` opened (docs/PROTOCOL.md).
OPEN_KINDS = frozenset({"app", "folder", "url", "draft"})

RECOVERY_HINTS = {
    "no_target_app": 'no app is receiving input yet. Write open "App name" for the app you need, or click '
    "inside one of its windows first; system-wide shortcuts such as Spotlight do not work here.",
    "open_not_found": "no app or folder has that name on this computer. Use the exact app name, or do the job "
    "in an app that is already open.",
    "off_target_app": "this session is limited to one app, so another app or a folder cannot be opened. Do the "
    "task inside the shared app, or tell the user with say what you need them to share.",
    "open_invalid_url": 'that address is not a valid link. Check it and write open "https://..." with any '
    "spaces as %20.",
    "open_browser_not_found": "that browser is not installed on this computer. Use a browser that is listed "
    "in the prompt, or open the link without naming a browser.",
    "open_browser_requires_web_link": "only web links (http or https) can open in a named browser. Write the "
    "site link, or open the app by name without a browser.",
    "element_disabled": "that element is disabled right now. Look at the screenshot for what must happen first.",
    "off_target_element": "that element is not in the app you are working in. Use the elements listed this turn.",
    "background_focus": "focusing that element would bring its app to the front, which Background mode never "
    "does. Click it by its position, or type into it with type #N; if it really needs focus, say so with say "
    "and ask the user to switch to Drive mode.",
    "background_pointer": "Background mode cannot click, scroll, drag or hold the pointer at a screen position "
    "without moving the real pointer. Nothing was sent: use an element line (press #N, type #N), or ask the user "
    "with say to switch to Drive mode.",
    "background_app_hidden": "the app opened in Background is behind another window, so a click or scroll at that "
    "point would hit the front app. Do not click through the front app: use element lines (press #N, type #N), "
    "or ask the user with say to bring the app forward or switch to Drive mode.",
    "type_unverified": "the focused field did not show the typed text. Click the field and try again, use type #N "
    "when the field is listed in the element table, or ask the user with say to switch to Drive mode.",
}
MAX_RECOVERIES = 2  # refusals in a row before the task stops
FOCUS_REPORT_LAG_S = 1.2  # how long a report without `after_cmd` waits after a focus move
# How long a planner turn waits for the client's next focus report after a
# focus-moving line: one state timer tick (0.5 s) plus the lag above.
FOCUS_REPORT_WAIT_S = 2.0
# How long a planner turn waits for the client's next state report after a
# line that opened the app or browser the user named: one state timer tick
# plus slack to see whether it actually came to the front.
FRONT_REPORT_WAIT_S = 1.0
# Lines that cannot move keys to another app (typing text, and lines that send
# no keys): a focus report older than one of these still names the same app.
KEYS_STAY_PUT = frozenset({"type", "wait", "say", "note", "point", "inspect"})

STOP_REASONS = {
    "no_target_app": "no app was ready to receive input",
    "off_target_app": "the action was outside the shared app",
    "off_target_window": "the target was not on a visible part of the app's window",
    "off_target_element": "the element was outside the target app",
    "element_disabled": "the target control was disabled",
    "background_focus": "the app needed to come to the front; bring it forward or use Drive mode",
    "target_changed": "the target app changed while the action was running",
    "no acknowledgement": "the app did not report whether the action ran",
    "open_not_found": "no app or folder matched the requested name",
    "open_failed": "macOS could not open the requested item",
    "open_timeout": "the app took too long to open",
    "open_invalid_url": "the link or address was not valid",
    "open_scheme_refused": "only web links and mailto drafts can be opened",
    "open_browser_requires_web_link": "only web links can open in a named browser",
    "open_browser_not_found": "the requested browser is not installed",
    "stale_target": "the screen changed before the action could run",
    "bad_command": "the app refused that command as written",
    "background_pointer": "Background mode cannot send raw mouse input; use element lines or Drive mode",
    "background_app_hidden": "the app opened in Background stayed behind another window; bring it forward or use "
    "Drive mode",
    "type_unverified": "the typed text could not be confirmed in the field; click the field or use Drive mode",
    "no_post_access": "macOS has not allowed Rashy to post events (Accessibility); allow it in System Settings > "
    "Privacy & Security",
}


def _cmd_serial(cmd_id) -> int:
    """c_000000000012 -> 12; 0 for anything else (no command run yet)."""
    if isinstance(cmd_id, str) and cmd_id.startswith("c_") and cmd_id[2:].isdigit() and len(cmd_id) <= 24:
        return int(cmd_id[2:])
    return 0


def recoverable(error, mode):
    """The planner hint for a client refusal it may recover from, else None."""
    if not isinstance(error, str) or mode not in ("background", "dry-run"):
        return None
    return RECOVERY_HINTS.get(error.split(":")[0].strip())


def client_to_session(at, frame):
    """A client-clock time on the session clock, offset by the newest frame
    (its client timestamp vs when it reached the brain; on loopback the
    upload time, a few ms, is the error). None without both."""
    client_ts = frame.meta.get("client_ts") if frame is not None else None
    if not isinstance(at, (int, float)) or not isinstance(client_ts, (int, float)):
        return None
    return at + (frame.t - client_ts)


class SessionBrain(Brain):
    recording: Recording | None = None
    _recoveries = 0
    _stale_streak = 0
    _stale_same = 0
    _stale_target = None
    stops_on_refused_line = False  # _dispatch below stops or recovers on each line

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self._stale_streak = 0  # stale_target refusals since the last action that succeeded
        self._stale_same = 0  # of those, how many aimed at the same target as the last one
        self._stale_target = None  # stale_target_key of the last refusal
        if isinstance(self.executor, WireSink):
            self.executor.stopping = self._stopping
            self.executor.releasing = lambda: self._releasing

    def frontmost_app(self):
        """The client's last report (client.state); None in Private mode when
        another app is in front, or before the first report."""
        name = self.executor.s.state.get("frontmost_app")
        return name if isinstance(name, str) else None

    def notes_app(self, front=None):
        """The target app when the session has one (input goes only there),
        else the app the client reports in front."""
        return self.executor.s.target_app or (front if front is not None else self.frontmost_app())

    def clicks_keep_app(self):
        """Keys go to the target's process whatever a click hits: Background
        mode with a target app, or Private capture (Drive posts keys to the
        target's pid there). In Drive with Screen capture, or without a
        target, keys follow the app in front or the app last pointed at, and a
        click on a covered part of a window moves them."""
        s = self.executor.s
        return bool(s.target_app) and (s.mode == "background" or bool(s.private_capture))

    async def front_bundle(self):
        """The bundle id the client reports for the app input goes to
        (client.state `frontmost_bundle`: in Private mode the target's, only
        while it is in front). Trusted from a report read after the last
        command that could send keys to another app (`after_cmd` at or past
        its command): an older report may name Notes while a click or scroll
        since went to Slack. A line that keeps the app (`type`, `wait`, ...)
        does not make an earlier report stale, so typing into a browser search
        box and submitting on the next turn still knows the browser. A report
        without `after_cmd` counts while no line that may move keys to another
        app has run (and only past the focus lag before any focus move). No
        report that fresh: None, and Return asks."""
        s = self.executor.s
        bundle = s.state.get("frontmost_bundle")
        if not isinstance(bundle, str) or len(bundle) > 255:
            return None
        focus = s.state.get("ax_focus")
        if not isinstance(focus, dict) or not focus.get("role"):
            return None
        after = _cmd_serial(focus.get("after_cmd"))
        if after > s.serial:
            return None
        if not after:
            if getattr(s, "keys_moved_serial", 0):
                return None  # an older client after a line that may change the front app
            state_t = getattr(s, "state_t", 0.0)
            moved_t = getattr(s, "focus_moved_t", 0.0)
            if not getattr(s, "focus_moved_serial", 0) and state_t < moved_t + FOCUS_REPORT_LAG_S:
                return None
            return bundle
        if after < getattr(s, "keys_moved_serial", 0):
            return None
        return bundle

    def _note_focus_moved(self):
        # Kept on the session, not this brain: each task (and each Insert)
        # gets a new brain, and the client's report may predate any of them.
        super()._note_focus_moved()
        s = self.executor.s
        s.focus_moved_t = self._focus_moved_t
        s.focus_moved_serial = s.serial

    def client_focus(self):
        """The focused element of the target app (the frontmost app without
        one) from the client's last client.state `ax_focus`: {role, title,
        context?}, where context is the title and text of the dialog around
        it. Untrusted app text, read only by the safety gate.

        None when the report may predate the last line that moved focus.
        `after_cmd` names the last command the client had run when it started
        reading focus; a focus-moving line with a later id makes the report
        stale however recently it arrived (a slow read reports old focus).
        A report whose read started after the last focus-moving command ran
        (`after_cmd` at or past that command) counts at once, however soon it
        arrives: the Mac app reads focus after each command and sends state on
        change, so waiting a fixed lag rejected its only report and left the
        gate thinking focus was unknown. A report without `after_cmd` counts
        only before any line moved focus."""
        s = self.executor.s
        f = s.state.get("ax_focus")
        if not isinstance(f, dict):
            return None
        after = _cmd_serial(f.get("after_cmd"))
        if after < getattr(s, "focus_moved_serial", 0) or after > s.serial:
            # Older than the last focus move, or naming a command this
            # session never sent (c_999999999999): not a report to trust.
            return None
        if not after and getattr(s, "state_t", 0.0) < getattr(s, "focus_moved_t", 0.0) + FOCUS_REPORT_LAG_S:
            return None
        role, title, context = (_clean_text(f.get(k)) for k in ("role", "title", "context"))
        if not role:
            return None
        el = {"role": role[:64]}
        if title:
            el["title"] = title
        if context:
            el["dialog"] = context
        return el

    async def _fresh_focus(self, turn: int):
        """After a focus-moving line, give the app client a bounded moment to
        send its next client.state, so the next turn's gate knows the focus
        (typing with spaces and Return ask when focus is unknown). Only waits
        when the client has reported state before and no newer focus report
        covers the last focus move yet; older clients and dry-run never wait."""
        s = self.executor.s
        if self.cfg.dry_run or self._focus is not None or self._focus_moved_turn != turn - 1:
            return
        if self._focus_moved_turn <= 0 and not getattr(s, "focus_moved_t", 0.0):
            # No focus-moving line has run in this session yet (the initial
            # turn of a fresh task): there is no report to wait for. Before,
            # `_focus_moved_turn` started at 0, equal to turn - 1, so every
            # first planner turn waited for the next client.state tick.
            return
        if getattr(s, "state_t", 0.0) <= 0.0 or self._stopping():
            return
        if self.client_focus() is not None:
            return
        loop = asyncio.get_running_loop()
        deadline = loop.time() + FOCUS_REPORT_WAIT_S
        serial = getattr(s, "focus_moved_serial", 0)
        seen_t = s.state_t
        while loop.time() < deadline and not self._stopping():
            await asyncio.sleep(0.05)
            if self.client_focus() is not None:
                return
            if s.state_t <= seen_t:
                continue
            f = s.state.get("ax_focus")
            if isinstance(f, dict):
                if _cmd_serial(f.get("after_cmd")) >= serial:
                    return  # the latest report began after the last focus move
            elif s.state_t >= self._focus_moved_t + FOCUS_REPORT_LAG_S:
                return  # a fresh report with no focusable element

    def _front_reported_after(self, t: float) -> bool:
        """True when the client reported state after the target-open line:
        either its state arrived after `t`, or its focus report names a
        command at or past the open's command id."""
        s = self.executor.s
        if getattr(s, "state_t", 0.0) > t:
            return True
        focus = s.state.get("ax_focus")
        if not isinstance(focus, dict):
            return False
        return _cmd_serial(focus.get("after_cmd")) >= getattr(self, "_target_opened_serial", 0) > 0

    async def _fresh_front(self, turn: int):
        """After a line that opened the app or browser the user named, give
        the client a bounded moment to report its new front app, so the next
        turn checks it came to the front before acting in it. Skips when the
        latest report already names the target, when the client sends no
        state, and in modes where `open` does not bring the app front."""
        target = self._named_target
        if (
            target is None
            or not self._target_opened
            or self._target_opened_turn != turn - 1
            or self.cfg.dry_run
            or self.cfg.background
            or self.cfg.guide
            or self.cfg.private_drive
            or self._stopping()
        ):
            return
        s = self.executor.s
        if getattr(s, "state_t", 0.0) <= 0.0 or self._front_reported_after(self._target_opened_t):
            return
        if named_target_matches(target, self.frontmost_app()):
            return
        loop = asyncio.get_running_loop()
        deadline = loop.time() + FRONT_REPORT_WAIT_S
        while loop.time() < deadline and not self._stopping():
            await asyncio.sleep(0.05)
            if self._front_reported_after(self._target_opened_t):
                return

    async def _dispatch(self, cmd, timing, frame, assessment=None, plan=None):
        if cmd.verb == "point" or self.refuses(cmd):
            # Not sent to the client: the pointer lane returns lines, and each
            # one comes back through this method (cmd id, gate, client ack).
            # Guide mode refuses acting lines before they get a command id.
            return await Brain._dispatch(self, cmd, timing, frame, assessment, plan)
        s = self.executor.s
        if (self.interrupted.is_set() or self.killswitch.stopped) and not self._releasing:
            self._not_run(cmd)
            if assessment:
                assessment.cancel()
            return
        if self.refuses_draw(cmd, timing, assessment):
            return  # over a limit or not drawable on this client: no command id, the run goes on
        if self.skips_past_stroke_limit(cmd, timing, assessment):
            return  # past this turn's mouse-drawing limit: no command id, the run goes on next turn
        if self.refuses_long_type(cmd, timing, assessment):
            return  # too long for Windows Drive: no command id, the model splits it next turn
        if (why := self._off_target(cmd)) is not None:
            self._refuse_off_target(cmd, timing, assessment, why)
            return  # not the app the user named: no command id, feedback tells the planner
        if not s.local:
            self.executor.held.keys = list(s.state.get("held", []))
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        timing.extra["cmd_id"] = s.cmd_id
        # Where the line will act, so the overlay can fly there while the gate
        # decides (feedback only: nothing is posted before the gate allows it,
        # and a denied or stopped line never reaches the client).
        preview = target(cmd, frame) if cmd.verb in MUTATING and cmd.verb != "copy" and s.mode != "guide" else None
        cmd_id = s.cmd_id
        if preview:
            await s.emit("computer.safety.started", cmd_id=cmd_id, target=preview, frame_seq=frame.seq)
        else:
            await s.emit("computer.safety.started", cmd_id=cmd_id)
        try:
            await super()._dispatch(cmd, timing, frame, assessment, plan)
            if s.sent_cmd_id == cmd_id and cmd.verb not in KEYS_STAY_PUT:
                s.keys_moved_serial = s.serial
        finally:
            if preview and s.sent_cmd_id != cmd_id:
                # It showed where it would act but never went out (blocked,
                # declined, stale target, repeat guard, stopped): the client
                # takes the overlay back instead of leaving it on that target.
                with suppress(Exception):
                    await s.emit("computer.safety.finished", cmd_id=cmd_id, withdrawn=True)
        await self.report(timing)
        if timing.extra.get("repeat_skipped") or timing.extra.get("skipped"):
            # The repeat guard skipped it, or a stop landed while it was gated
            # and it was never sent: the stop or interrupt already in force
            # decides what happens next.
            return
        error = timing.extra.get("error")
        if error and (cmd.verb in draw.ALL_DRAW_VERBS or cmd.verb in READS_ITS_FRAME):
            # A drawing the client could not show (over a password field, too
            # many on screen, drawing paused), or an inspect the client failed:
            # the model gets the feedback line, nothing was acted on, the run
            # goes on. Interrupting here dropped the turn's `done` (public #938).
            return
        if error or timing.extra.get("verdict") == "deny":
            self._done_summary = None
            # A previous click may have succeeded. Its screen cannot verify the refused step.
            self._refused_turn = True
            self.interrupt("command rejected")
            if timing.extra.get("verdict") == "deny":
                why = (
                    "confirmation was not granted"
                    if timing.extra.get("not_confirmed")
                    else "the safety check blocked the action"
                )
                self.killswitch.trigger(f"{cmd.verb} did not run: {why}")
            elif error == "stale_target":
                if not await s.ring.wait_for(lambda f: f.seq > frame.seq, 5):
                    self.killswitch.trigger("no fresh frame")
                else:
                    key = stale_target_key(cmd, frame)
                    same = same_stale_target(self._stale_target, key)
                    self._stale_same = self._stale_same + 1 if same else 1
                    self._stale_target = key
                    self._stale_streak += 1
                    if self._stale_same >= STALE_TARGET_SAME_LIMIT or self._stale_streak >= STALE_TARGET_STREAK_LIMIT:
                        self._log("stale_target_stop", line=cmd.raw, streak=self._stale_streak, same=self._stale_same)
                        self.killswitch.trigger(STALE_TARGET_NOTES.get(cmd.verb, STALE_TARGET_NOTE))
                    else:
                        self.feedback.append(f"{cmd.raw} did not run (stale_target): {STALE_TARGET_HINT}")
            elif (hint := recoverable(error, s.mode)) and self._recoveries < MAX_RECOVERIES:
                # The client refused the line and posted nothing: tell the
                # planner why and let it try another way on the next turn.
                self._recoveries += 1
                self.feedback.append(f"{cmd.raw} did not run ({error.split(':')[0]}): {hint}")
            else:
                why = STOP_REASONS.get(error.split(":", 1)[0]) if isinstance(error, str) else None
                self.killswitch.trigger(f"{cmd.verb} failed: {why or 'the app could not complete the action'}")
        elif cmd.verb == "note":
            await s.publish_tasks()
        elif cmd.verb in MUTATING:
            self._recoveries = 0
            self._stale_streak = 0
            self._stale_same = 0
            self._stale_target = None
            if self.recording is not None and timing.extra.get("verdict") in ("allow", "confirm"):
                hit = None
                if cmd.verb in COORD_VERBS:
                    x, y = ("x1", "y1") if cmd.verb == "drag" else ("x", "y")
                    hit = self._hit(cmd.args[x], cmd.args[y])
                self.recording.acknowledge(cmd, hit)

    def refuses_long_type(self, cmd, timing, assessment) -> bool:
        """A Windows Drive `type` line over WINDOWS_DRIVE_TYPE_CHARS is refused
        before it gets a command id or reaches the gate. The rest of the turn
        is skipped (a Return after it must not submit half a text) and the
        model is told to split the line; refused too often in a row, the task
        stops, as for a client refusal."""
        s = self.executor.s
        why = type_too_long(cmd, s.mode, s.platform)
        if why is None:
            return False
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["type_too_long"] = True
        self.confirmed.append(f"type ({len(cmd.args['text'])} characters) (refused: too long for Windows Drive)")
        self.print(f"  REFUSED type of {len(cmd.args['text'])} characters: over {WINDOWS_DRIVE_TYPE_CHARS}")
        self._log("type_too_long", chars=len(cmd.args["text"]))
        self._finish_timing(timing)
        self._done_summary = None
        self._refused_turn = True
        self.interrupt("command rejected")
        if self._recoveries < MAX_RECOVERIES:
            self._recoveries += 1
            self.feedback.append(why)
        else:
            self.killswitch.trigger("command failed or denied")
        return True

    async def report(self, timing):
        cmd_id = timing.extra.get("cmd_id")
        if cmd_id is None:
            # Refused in the brain before it got a command id (a system
            # shortcut in Background mode, guide mode, a drawing past its
            # limit): the client never ran it, so there is nothing to time.
            # Outside dry-run such a line still gets an app-response watcher,
            # and report_updates used to crash the task here (public #1226).
            return
        c = timing.clocks()
        await self.executor.s.emit(
            "clock.report",
            cmd_id=cmd_id,
            obs=c["observation"],
            net=c["transport"],
            inf=c["inference"],
            line=c["line"],
            disp=c["dispatch"],
            app=c["app_response"],
            fb=c["feedback"],
        )

    async def report_updates(self):
        """Re-send clocks that gained app response or feedback since."""
        for t in self.timings:
            if t.app_response_t is not None and t.extra.get("reported") != (
                t.app_response_t,
                t.feedback_t,
            ):
                await self.report(t)
                t.extra["reported"] = (t.app_response_t, t.feedback_t)

    async def _turn(self, turn):
        result = await super()._turn(turn)
        await self.report_updates()
        return result

    async def run(self, task):
        result = await super().run(task)
        await self.report_updates()
        return result

    async def raw(self, lines):
        frame = self.ring.newest()
        if not frame or not lines:
            raise ValueError("need a frame and at least one command")
        # The table read for this frame, as a planner turn waits for it
        # (BrainLoop._turn): the client sends it just after the frame.
        table = await self.elements.wait_for(frame.seq, frame.width, frame.height) if self.elements else None
        commands = [parse_line(line, width=frame.width, height=frame.height, elements=table) for line in lines]
        if any(not isinstance(c, Command) or "\n" in line or "\r" in line for c, line in zip(commands, lines)):
            raise ValueError("invalid command batch")
        self.task = "Direct commands"
        self._named_target = None
        self._target_opened = False
        self._target_opened_serial = 0
        # Keys an earlier act holds down turn these lines into chords, as in a turn.
        self._planned_held = set(self.gate.held)
        with self.acting():
            try:
                for i, cmd in enumerate(commands, 1):
                    if self.elements:
                        # The gate names what a pixel click lands on from this
                        # table (`_plan`, then the name and dialog floors). A
                        # direct command has no task words for the offline
                        # decider to score, so without it a click on Send ran
                        # as an ordinary click (public #1573). Each line reads
                        # the table for the newest frame: an earlier line of
                        # the batch may have opened a dialog.
                        newest = self.ring.newest() or frame
                        self.table = await self.elements.wait_for(newest.seq, frame.width, frame.height)
                    t = self.clock.now()
                    await self._dispatch(cmd, ActionTiming(1, i, cmd.raw, frame.t, t, t, t, t), frame)
                    last = self.timings[-1].extra
                    if self.interrupted.is_set() or last["verdict"] == "deny" and not last.get("soft"):
                        break
            finally:
                # MCP act, Live act and Insert end here, and the caller then goes
                # back to Listening: never leave the mouse button down.
                await self._let_go_bounded("direct commands ended")
        return self.confirmed

    async def _release_after_stalled_move(self):
        """The move back stalled: send `release mouse` without waiting for
        its acknowledgement. The client runs lines in order, so the button
        goes up after the move, where it went down."""
        s = self.executor.s
        frame = self.ring.newest()
        if s.local or frame is None:
            return
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        item = dict(cmd_id=s.cmd_id, line="release mouse", seq=frame.seq, frame_seq=frame.seq, mode=s.mode)
        await s.emit("computer.commands", cmds=[item])
