# Rashy operating manual (playbook)

Rashy's acting planner follows the user-supplied operating manual (2026-12-21):
perfection and speed on routine tasks, never click blindly, use the most
deterministic method available, and call a task done only after seeing proof.

The manual has two homes:

- **Every turn (compact):** `src/rashy/brain/doctrine.py` holds the terse
  doctrine composed into `system_prompt()` by `src/rashy/brain/prompt.py`.
  The model receives it on every planner request (acting modes; Guide mode
  never acts and keeps its teaching prompt).
- **For contributors (long form):** this file explains the rules, how they map
  onto Rashy's real command vocabulary, and which pieces another seam owns.

Tests: `tests/test_planner_doctrine.py` asserts every section/key rule reaches
the prompt, that existing prompt guidance is preserved, and that the acting
prompt stays under the 10,000-character hard cap (`PROMPT_HARD_CAP`).

## Prompt size

Measured with `len(system_prompt(platform="macos", app_client=True))` — the
configuration RASH-51 measured at 10,056 characters:

| Prompt | Before | After |
|---|---|---|
| macOS app client (measured default) | 10,056 | 9,959 |
| macOS terminal runner | 8,327 | 9,575 |
| Windows | 8,416 | 9,941 |
| Linux | 8,295 | 9,820 |
| macOS app client + browser + elements + pointer + draw.visible | 11,273 | 10,939 |
| Guide mode (macOS) | 2,655 | 2,655 (unchanged) |

The doctrine block itself is 7,101 characters. The hard cap is met (10,000);
the aspirational ~9,000 target is not yet reached — RASH-50 owns further
trimming. The fully loaded optional variant is 10,939 characters, so optional
notes (`ELEMENT_PROMPT`, `POINT_PROMPT`, `DRAW_VISIBLE_NOTE`, `OPEN_BROWSER_LINE`)
are the first place to trim next.

## Command vocabulary mapping

Rashy emits one command per line; the planner prompt lists the grammar
(`move`, `click`, `double`, `drag`, `scroll`, `type`, `press`, `hold`/`release`,
`inspect`, `wait`, `say`, `note`, `task`, `done`, plus `open`, `copy` and
element commands `press #N`, `click #N`, `type #N`, `focus #N` on the macOS app
client). Deep links and app names go through the same `open` line.

### Action ladder

1. **DIRECT API/URI/CLI** — `open "Name"` (app/folder/switch, macOS app
   client), `open "https://..."` / `open "mailto:..."`, deep links, and the
   instant lane's deterministic fast paths. Shell commands (`open -a`,
   `open -b`) are not in the line grammar; `open "Name"` is the equivalent
   rung-1 move. Linux/Windows prompts use the OS launcher instead.
2. **SCRIPTING** — AppleScript/JXA/Shortcuts are not exposed to the planner;
   the prompt marks the rung `n/a` and tells the model to prefer
   open/URL/keyboard/element commands.
3. **KEYBOARD** — `press KEY[+KEY]`, `hold`/`release`, media keys in web
   players.
4. **ACCESSIBILITY TREE** — element lines by `#N` from the turn's element
   table (`press #N`, `click #N`, `type #N`, `focus #N`). Prefer them whenever
   listed; `ELEMENT_PROMPT` is only added when the table exists.
5. **VISION LOCATE** — `inspect X Y W H` to crop/zoom, then click the centre;
   the optional pointer lane (`point "..."`) is a one-step locator.
6. **RAW COORDINATES** — last resort, only after re-checking the scale.

If a rung fails twice, move down one; never repeat the same failing action a
third time. Never click blindly: deterministic method first, act, then verify
with evidence.

### Universal action loop

OBSERVE fresh screenshot (never act on a stale one) → TARGET the exact element
and why → PRECONDITION app frontmost, window focused, not mid-animation → ACT
once → SETTLE until the UI stops changing (about 3 s; never a blind sleep as
proof) → VERIFY the expected result on the new screenshot → LOG.

Rashy streams commands and receives a fresh screenshot next turn, so the turn
boundary is the natural settle point: emit at most 6 confident commands, most
useful first, end the turn after big changes (app open, page load, dialog), and
never chain two unverified actions. A failed stage gets one different retry,
then `say "..."` naming the failed part and stop instead of `done`.

### Click accuracy

- **Scale:** screenshot pixels are not screen points on Retina. The context
  `Screenshot:` line gives both sizes; the prompt formula is
  `scale px<->pt = shot_px/display_pt`. The brain/client converts screenshot
  pixels to screen points (`commands.grid_to_px`, `act/mapping.py`); on the
  `norm1000` grid `grid_to_frame` maps 0-1000 to the frame. Never mix units;
  re-check after any display change.
- **Centre:** click the geometric centre of the target's box, never an edge or
  a guess outside the screenshot.
- **Zoom to confirm:** `inspect` crops/zooms 2-3x on small or crowded targets.
- **Focus first:** a first click may only activate the app; focus it first.
- **Move, then click:** hover about 100 ms where an element needs it.
- **Wait for load:** never click while spinners, skeletons or transitions show.
- **Scroll into view:** scroll the target fully into view, then re-locate
  (coordinates change after scrolling).
- **Re-observe** after any window move or resize.
- **After-click proof:** success is the screen changing as expected; "I
  clicked" is not proof.
- **Wrong-click recovery:** undo safely (`Escape`, close dialog, back),
  re-observe, never stack clicks on an unknown state.
- **Retry ladder:** retry 1 re-locate and re-click; retry 2 switch rung
  (element or keyboard); retry 3 is forbidden — stop and say what failed with
  evidence.

### Dock and app launching

macOS app client order (terminal runner has no `open`, so it uses Spotlight
first):

1. `open "Name"` — opens or switches an app/folder. If already running, bring
   it to front instead of a second instance; if it has no window, `press cmd+n`.
2. Spotlight (terminal runner without `open`): `press cmd+space`, type the
   exact app name, verify the top result is that app, press return.
3. Accessibility: press the Dock item by its AX title via an element line.
4. Dock pixel click last resort (auto-hide: move to the dock edge, wait,
   re-observe, zoom, click the icon centre).

The app is open only when it is frontmost, its window is visible, and its title
or content matches expectations. Handle first-run/permission prompts
explicitly; stop and ask when credentials, payments or permissions are involved.
Windows/Linux use `press win` (Start/app search), taskbar AX title, then
taskbar pixel click.

### Video and media control

Player keys (with focus in the player, not the search/comment/address box):

- `k` play/pause (or Space), `j`/`l` back/forward 10 s, Left/Right 5 s
- `0`-`9` jump to N0%, `Home`/`End` start/end
- `,` `.` frame step when paused, `Shift+,` `Shift+.` speed
- `f` fullscreen, `m` mute, `c` captions

Prefer a URL time parameter (`&t=<seconds>s`) over dragging the scrub bar.
Verify with the play/pause icon state, a changing timestamp between screenshots,
or the progress bar. Skip ads only via the visible Skip button (element or
vision), confirmed by timestamp/label. Songs: search in the app or by URI, read
title and artist off screen, and play the first match only when they match the
request; if ambiguous, ask.

System-wide media (Spotify, Music): the playbook asks for media keys or app
shortcuts before clicking UI. Rashy has no raw `playpause`/`nexttrack` key name
today (`act/keys.py` knows `volumeup`, `volumedown`, `mute`), so the prompt says
to use app shortcuts or on-screen controls; adding system media keys belongs to
RASH-56/57.

### Messaging

Recipient resolution is a verified step: if a name matches more than one
contact/chat, stop and ask; never pick the closest. Open the thread by the
highest rung available:

- WhatsApp: `https://wa.me/<number>?text=<urlencoded>` or
  `whatsapp://send?phone=<number>`
- iMessage: `imessage://<number|email>` or `sms:<number>`
- Telegram: `tg://resolve?domain=<username>`
- otherwise app search, then pick the result

Verify the chat header matches the intended name/number; a mismatch means back
out without typing. Focus the composer (caret in the message box, not the
search bar); paste or type long/non-ASCII text; screenshot and confirm the
composer holds exactly the intended text (no truncation, autocorrect or
duplication). Send only when the user explicitly asked — Return or the visible
Send button (some apps use `cmd`/`ctrl`+Return). "Draft"/"write" stops before
sending and shows the draft. Confirm the sent/delivered bubble and report what
you saw. For a specific message in a chat: search within the chat or use a
message link, scroll it into view, confirm its text first.

**Base-state gap (RASH-56):** `open_links.link_error` currently accepts only
`http`, `https` and `mailto`, so `whatsapp://`, `imessage://`, `sms:` and
`tg://` are refused with `open_scheme_refused` until RASH-56 lands the scheme
allow-list. The prompt lists the canonical links and its fallback is app
search; the model is told the ladder drops a rung on failure.

### Email

Prefer `open "mailto:addr?subject=...&body=..."` (URL-encoded draft, never
sends) or compose in the mail app. Verify To, Cc, Subject and Body on screen;
check the address character by character; never guess an address. Clear
subject, greeting, short body, sign-off; match the user's tone; invent no
facts, dates or commitments. Send only on explicit instruction; otherwise
leave a verified draft and say so. After sending, verify it in Sent or by the
compose window closing.

### Browser and URLs

Navigate by URL, not by clicking links: `cmd+l` (macOS) / `ctrl+l`
(Windows/Linux), paste the full URL, press return. Normalize: add `https://`,
encode the query, strip tracking junk when safe.

- YouTube search: `https://www.youtube.com/results?search_query=<q>`
- Google search: `https://www.google.com/search?q=<q>`

For a site search box without a URL pattern, the existing staged flow still
applies: click the visible search box, end the turn, type the query next turn,
submit with Return or the visible Search/Go button. Verify the landing title
and URL match intent; handle redirects, login walls, consent banners and
CAPTCHA explicitly or escalate. Wait for the page to load before clicking.
Feeds (YouTube, X): scroll in measured steps, re-observe each step, stop when
the target is found, and cap the steps.

### Social and posts

- X: tweet `https://x.com/<user>/status/<id>`, profile
  `https://x.com/<user>`, text-only search
  `https://x.com/search?q=<urlencoded>&f=live` and confirm author + text.
- YouTube: `https://www.youtube.com/watch?v=<id>` with `&t=<seconds>s`.
- Instagram/LinkedIn/Reddit: canonical post URL when available, otherwise site
  search; verify author, text and date before liking, replying or reposting.
- Engaging actions (like, repost, reply, follow) are public and hard to undo:
  verify identity and confirm the exact post first.

### Delegation and VERIFIER

Rashy's brain is a single planner loop; it cannot spawn literal subagents. The
playbook roster is therefore a checklist the model plays in turn:

- **LAUNCHER** opens/focuses apps, **LOCATOR** turns a screenshot + target into
  a box centre and confidence (never clicks), **NAVIGATOR** handles URL/search,
  **MEDIA** video/music, **MESSENGER** messaging, **MAILER** email, **SOCIAL**
  posts/feeds, **VERIFIER** checks the expected outcome on a fresh screenshot
  and returns PASS/FAIL with evidence.
- The **VERIFIER** is Rashy's existing independent `step_done` check
  (`src/rashy/decide/base.py`, called from `Brain._verify_done` in
  `src/rashy/brain/loop.py`) plus the safety decider in `safety/gate.py` — the
  actor model never approves its own result.
- Each subtask brief: GOAL (one sentence), EXPECTED OUTCOME (what the screen
  must show), INPUTS (app, target, text), LIMITS (max 8 actions, max 2 retries
  per step), and "return BLOCKED with a reason if you cannot".
- Subagent return shape: ACTIONS (with rung), EVIDENCE, STATUS
  (PASS/FAIL/BLOCKED), UNVERIFIED. High-stakes results are re-checked with the
  VERIFIER before reporting.

### Failure handling and learning

- **Loop guard:** the same action with the same target twice in a row is a
  loop — change method (move down a rung) or escalate.
- **Hard caps:** max 8 actions per sub-task, max 2 retries per step, then stop
  and report; never spin.
- **Unexpected state** (popups, permission dialogs, update prompts, login
  screens): handle explicitly if safe and clearly dismissible; if credentials,
  payments or permissions are involved, stop and ask. Never type passwords,
  codes or payment details on your own initiative.
- **Failure capture:** task, app, rung used, expected vs actual screenshot,
  suspected cause class — `WRONG_TARGET`, `STALE_SCREENSHOT`, `SCALE_MISMATCH`,
  `FOCUS_LOST`, `NOT_LOADED`, `WRONG_RECIPIENT`, `AMBIGUOUS_INPUT`,
  `POPUP_BLOCKED`, `LOOP`. In the prompt the model records these with
  `note "..."`; there is no persistent regression ledger in the brain yet (see
  gaps).
- **Known-good playbooks:** remember the app + method that worked (for example
  `note "app: method OK"`) and try it first next time.

### Safety gates

Confirm before sending money, deleting anything, posting publicly when the
user did not ask, sending to a recipient that could not be verified, or any
unrecoverable action. A message or email the user explicitly asked to send
does **not** need extra confirmation from the model, but recipient and content
verification remain mandatory. Never send, delete, buy, post or submit anything
the user did not clearly ask for. This is prompt-side guidance; the code safety
gate (`src/rashy/safety/gate.py`) is unchanged and still confirms/denies
mutating commands independently.

### Final report

End every task with the `done` summary carrying:

- `RESULT:` one line
- `STEPS:` actions taken and the method rung used
- `EVIDENCE:` what was seen that proves each outcome (title, header name,
  timestamp, sent indicator)
- `UNVERIFIED / ISSUES:` anything not confirmed

Example:
`done "RESULT: Opened the Tamil songs results. STEPS: open YouTube (URL), press k (keyboard). EVIDENCE: title YouTube — Tamil songs; play icon shows pause. UNVERIFIED / ISSUES: none"`

## What lives in the prompt today

`system_prompt()` composes, in order:

1. Identity + reply format + command grammar + `DRAW_SECTION` (overlay commands).
2. `How to work:` → `doctrine(platform, app_client)`: loop, ladder, staged
   search, verbatim typing, say/link rules, click accuracy, apps, media keys,
   messages, email, browser, posts, delegation/VERIFIER, failure & learning,
   safety gates, final report, untrusted data/language.
3. Platform shortcuts, screenshot guidance, `DRAW_IN_APP`, site URL hint,
   `NO_ELEMENTS_NOTE`/`ELEMENT_PROMPT` (+ optional `POINT_PROMPT`,
   `DRAW_VISIBLE_NOTE`, language hint).

Existing task-specific guards (verbatim typing, staged search completion,
D2 screenshot honesty/Background refusal, element-table precedence, draw
signature/stroke limits) keep their exact asserted wording.

## Gaps owned by other seams

- **RASH-56 (deterministic rungs):** `open -a`/bundle-id launch, hosting the
  deep-link scheme allow-list (`wa.me` is https, but `whatsapp://`,
  `imessage://`, `sms:`, `tg://` are refused on base), search/watch/post URL
  fast paths, app reuse/frontmost verification, system media keys, menu
  shortcuts. Prompt already names the canonical URL forms and frames absent
  scripting as `n/a`.
- **RASH-57 (loop/gate mechanics):** enforcing retry ladder / loop guard /
  8-action & 2-retry caps in code, settle + wrong-click feedback, persistent
  failure capture and known-good playbook store (today only `note`), structured
  final-report fields in the task record, explicit-send gate path. The prompt
  tells the model to record failure fields and the report in `done`/`note`.
- **RASH-50 (speed/prompt shrink):** prompt is 9,959 chars on the measured
  macOS app-client config (10,000 hard cap; ~9,000 aim not yet met). Trim
  candidates: shared screenshot/typing wording, site hint, and dedup between
  doctrine bullets and command help.
- **RASH-53/54 (stale target / targeting):** stale-frame detection and click
  targeting mechanics; doctrine states the fresh-screenshot/re-observe rule.
