# Animated cursors (source assets)

These three Windows animated-cursor files were supplied by the Rashy user
(Eniyan Yosuva) on 2026-12-21 for the Mac app's on-screen companion, replacing
the green Drop cursor. They are kept here unmodified as the source of truth for
the decoded PNG frames the app bundles.

| File | SHA-256 | Size | Hotspot | Frames × rate | Cursor | Author metadata |
|---|---|---|---|---|---|---|
| `ani1162.ani` | `05c4453de5fd3484f4472061daa4ca9b8ceab19d90d2ba240dcc2bf31dec9e30` | 32×32, 8-bit | (0, 0) top-left arrow tip | 2 × 50 jiffies (833 ms/frame) | Resting / pointer face | `INAM Lufy`, `IART I.Kano` |
| `ani1156.ani` | `8aefa0d2106e6854a7f4f2f451f2373c9fae33b0a0cfd81b0d841e6e916c6e19` | 32×32, 8-bit | (8, 24) hand/item | 2 × 20 jiffies (333 ms/frame) | Acting / pointing face | `INAM Lufy`, `IART I.Kano` |
| `ani1155.ani` | `13957386f94891803a319a4f20cd6659f09d7ed0f131e1d5f9f489e247a925fc` | 32×32, 8-bit | (15, 25) feet | 2 × 20 jiffies (333 ms/frame) | Thinking / arms-up face | no INFO chunk |

All three are RIFF ACON files (`Lufy` character art), each holding two embedded
CUR frames: 32×32 with an 8-bit palette, 1-bit AND mask (binary alpha) and the
hotspot in the CUR directory entry. The files' `anih` header carries a default
`JifRate` of 10, but each file's `rate` chunk (which Windows uses and which
takes precedence) sets 50, 50 for `ani1162` and 20, 20 for the other two.

**Provenance / licence:** user-supplied cursor pack (attached in the Capy
thread, 2026-12-21). No separate licence file came with the attachments; the
embedded metadata names the character "Lufy" by I.Kano. Treat as user-provided
artwork for this project; do not redistribute separately without the user's
confirmation.

## Decoding

The app bundles PNGs, not ANI files. Regenerate them with the repository's
dependency-free decoder (Python 3 standard library only):

```sh
python3 app/scripts/decode_cursors.py
```

It reads `app/Assets/Cursors/ani*.ani` and writes:
- `app/Sources/RashyClient/Resources/Cursors/cursor-<id>-<frame>.png` —
  exact 32×32 RGBA pixels, 1-bit alpha (no matte, no scaling);
- `app/Sources/RashyClient/Resources/Cursors/manifest.json` — decoded facts
  (hotspot, native rates, frame filenames, SHA-256) that tests cross-check
  against the Swift mapping.

The decoder checks the RIFF/ACON structure, CUR type, 32×32/8-bit frames,
frame count vs `anih`, and that every frame shares one hotspot. The PNGs are
drawn with SwiftUI's `.interpolation(.none)` at 32 pt, so Retina screens show
2×2 device-pixel blocks with no smoothing.

## Original companions added alongside Lufy

Four original pixel-art companions (Pip, Mochi, Fenn and Nori) now live in the
same resources folder and are pickable in the Settings > Companion marketplace
(the Companion pane in the settings sidebar); Lufy remains the default. They
are not derived from the `.ani` files above: see
`COMPANIONS.md` in this folder for their roster, hotspots, provenance (original
art drawn in-repo for Rashy, no third-party licence) and the deterministic
generator (`app/scripts/generate_companion_cursors.py`).
