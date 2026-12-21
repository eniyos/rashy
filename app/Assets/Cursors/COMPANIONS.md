# Original companion characters

Alongside the supplied Lufy cursor pack (see `README.md` in this folder), the
Mac app ships four original pixel-art companions in the **Settings >
Companion** marketplace (the Companion pane in the left sidebar). The
in-use companion gets a live-preview hero, and every character has a card
showing its resting, acting and thinking poses and an explicit **Use** button.
**Lufy stays the default**, so an existing install looks unchanged until
someone switches.

These four are **original art drawn in-repo for Rashy** by
`app/scripts/generate_companion_cursors.py` (pixel grids and palettes are
inline in that script). No third-party artwork was copied or traced, and no
third-party licence applies: the art is part of this project under the
repository's licence.

| Slug | Name | Theme | Resting hotspot | Acting hotspot | Thinking hotspot |
|---|---|---|---|---|---|
| `pip` | Pip | Mint robot with a glowing antenna and cyan pointer arrow | (0, 0) arrow tip | (3, 27) cyan arrow tip | (16, 29) feet |
| `mochi` | Mochi | Strawberry-pink bunny with a strawberry clip and oversized pencil | (0, 0) arrow tip | (5, 30) pencil lead | (16, 29) feet |
| `fenn` | Fenn | Amber fox wizard in a violet star hat with a sparkling wand | (0, 0) arrow tip | (4, 30) star bottom tip | (16, 29) feet |
| `nori` | Nori | Night-blue moon owl with a golden crescent moon | (0, 0) arrow tip | (5, 30) crescent bottom tip | (16, 29) feet |

## Format

- 32×32 pixels, RGBA PNG, exact 1-bit alpha (every pixel is 0 or 255), small
  fixed palette per character (13–15 colours), drawn nearest-neighbour at
  32 pt like the Lufy frames.
- Every character has the same three poses × 2 animation frames:
  - **resting** — face parked at the pointer tip; frame 1 blinks and moves the
    antenna/ears/hat/strawberry;
  - **acting** — hand/implement (arrow, pencil, star wand, crescent moon)
    landing on the target; frame 1 animates the implement paw, face and
    sparkles;
  - **thinking** — full body with arms/wings up; frame 1 waves and cheers.
- Frame timing follows the Lufy pack's feel: resting is slow (50 jiffies =
  833 ms per frame), acting and thinking are fast (20 jiffies = 333 ms).
  Paused and Reduce Motion hold frame 0 (see `CursorSprite.frameIndex`).
- Hotspots are in sprite pixels from the top-left; each lands on an opaque
  pixel in both frames (pointer tip, implement tip, or feet).

## Frames and manifest

Regenerate the bundled PNGs and manifest metadata with the standard-library
generator (deterministic; a second run writes byte-identical files):

```sh
python3 app/scripts/decode_cursors.py              # Lufy .ani frames + base manifest
python3 app/scripts/generate_companion_cursors.py  # four originals + characters manifest
# optional labeled contact sheet:
python3 app/scripts/generate_companion_cursors.py --contact-sheet /tmp/companions.png
```

`decode_cursors.py` writes the `cursors` section for the three supplied
`.ani` files; `generate_companion_cursors.py` leaves that section and the
supplied `.ani` files/Lufy frames untouched, writes 24 PNGs named
`cursor-<slug>-<face>-<frame>.png`, and adds to
`app/Sources/RashyClient/Resources/Cursors/manifest.json`:

- `"characters"` — all five pickable companions keyed by slug
  (`luffy` + the four originals). Lufy's entry links back to the decoded
  cursor ids (`1162`, `1156`, `1155`) and their frame files; each original
  entry records `name`, `theme`, `origin: "original"`, `provenance`, and per
  face `width`, `height`, `hotspot`, `rateJiffies` and `frames`.
- `"defaultCharacter": "luffy"`.

Run `decode_cursors.py` first when rebuilding from scratch: it rewrites the
manifest with only the decoded `cursors` section, so run the companion
generator after it.

The app's Swift table (`CursorSprite.spec(for:character:)`) and
`CursorCharacter` roster are kept in step with this manifest by
`app/Tests/RashyClientTests/CursorSpriteTests.swift`.
