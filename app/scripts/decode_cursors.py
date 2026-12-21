#!/usr/bin/env python3
"""Decode the user's Windows animated cursor (.ani) files to 32x32 RGBA PNGs.

Source ANI files live in app/Assets/Cursors/ (see README.md there for
provenance). Output goes to app/Sources/RashyClient/Resources/Cursors/:
  cursor-<ani id>-<frame>.png   nearest-crisp 32x32, exact 1-bit alpha
  manifest.json                 decoded facts (hotspot, rates, frame files)

Pure standard library (zlib + struct): no Pillow or other dependencies.

Format (RIFF ACON, embedded CUR frames; "Lufy" by I.Kano):
  anih          36 bytes  header: cFrames, cSteps, cx, cy, bitCount, JifRate, flags
  rate          cSteps u32 durations in jiffies (1/60 s); wins over anih.JifRate
  LIST fram     'icon' chunks; each is a .ico/.cur file. Type 2 (CUR) carries
                the hotspot in the directory entry's two reserved fields.
  BITMAPINFOHEADER 8-bit paletted 32x32: 256-entry BGRA palette, 32x32 XOR
                indices bottom-up, then 32 rows of 4-byte 1bpp AND mask
                (bit 1 = transparent).

Usage: python3 app/scripts/decode_cursors.py [--source DIR] [--out DIR]
"""

import argparse
import hashlib
import json
import os
import struct
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.dirname(HERE)
DEFAULT_SOURCE = os.path.join(APP, "Assets", "Cursors")
DEFAULT_OUT = os.path.join(APP, "Sources", "RashyClient", "Resources", "Cursors")
EXPECTED_IDS = ["1162", "1156", "1155"]


def read_chunks(data, start, end):
    """Yield (fourcc, payload) for one RIFF chunk list."""
    pos = start
    end = min(end, len(data))
    while pos + 8 <= end:
        fourcc = data[pos : pos + 4]
        size = struct.unpack("<I", data[pos + 4 : pos + 8])[0]
        if pos + 8 + size > end:
            raise ValueError("truncated chunk %r" % fourcc)
        payload = data[pos + 8 : pos + 8 + size]
        yield fourcc, payload
        pos += 8 + size + (size & 1)


def parse_ani(data):
    if data[:4] != b"RIFF" or data[8:12] != b"ACON":
        raise ValueError("not a RIFF ACON file")
    meta = {"header": None, "rate": [], "icons": [], "info": {}}
    # Some authoring tools write the RIFF size including the 8-byte header;
    # clamp to the real file length.
    for fourcc, payload in read_chunks(data, 12, min(8 + struct.unpack("<I", data[4:8])[0], len(data))):
        if fourcc == b"anih":
            meta["header"] = struct.unpack("<9I", payload[:36])
        elif fourcc == b"rate":
            meta["rate"] = list(struct.unpack("<%dI" % (len(payload) // 4), payload))
        elif fourcc == b"seq ":
            meta["seq"] = list(struct.unpack("<%dI" % (len(payload) // 4), payload))
        elif fourcc == b"LIST":
            list_type = payload[:4]
            for key, body in read_chunks(payload, 4, len(payload)):
                if list_type == b"fram" and key == b"icon":
                    meta["icons"].append(body)
                elif list_type == b"INFO":
                    meta["info"][key.decode("latin1")] = body.rstrip(b"\x00").decode("latin1")
    h = meta["header"]
    if h is None:
        raise ValueError("missing anih chunk")
    # (cbSize, cFrames, cSteps, cx, cy, cBitCount, cPlanes, JifRate, flags)
    meta["frames"] = h[1]
    meta["steps"] = h[2]
    meta["width"] = h[3] or 32
    meta["height"] = h[4] or 32
    meta["header_rate"] = h[7]
    meta["flags"] = h[8]
    if not meta["rate"]:
        meta["rate"] = [meta["header_rate"]] * meta["steps"]
    return meta


def decode_cur(icon):
    reserved, kind, count = struct.unpack("<HHH", icon[:6])
    if kind != 2:
        raise ValueError("embedded icon is not a CUR (type %d)" % kind)
    if count != 1:
        raise ValueError("expected one image per frame, got %d" % count)
    w, h, _colors, _res, hot_x, hot_y, _size, offset = struct.unpack("<BBBBHHII", icon[6:22])
    width = w or 256
    height = h or 256
    header = struct.unpack("<IiiHHIIiiII", icon[offset : offset + 40])
    bi_size, bi_w, bi_h, _planes, bits, compression, _img, _xp, _yp, clr_used, _imp = header
    if bits != 8 or compression != 0 or bi_w != width or bi_h != height * 2:
        raise ValueError(
            "unsupported frame: %dx%d height %d, %d-bit, compression %d" % (bi_w, height, bi_h, bits, compression)
        )
    colors = clr_used or 256
    pal_at = offset + bi_size
    palette = icon[pal_at : pal_at + colors * 4]
    xor_at = pal_at + colors * 4
    xor = icon[xor_at : xor_at + width * height]
    and_at = xor_at + width * height
    row_bytes = ((width + 31) // 32) * 4
    mask = icon[and_at : and_at + row_bytes * height]
    if len(mask) != row_bytes * height:
        raise ValueError("truncated AND mask")
    rgba = bytearray(width * height * 4)
    for y in range(height):
        src_row = height - 1 - y  # DIB rows are bottom-up
        for x in range(width):
            idx = xor[src_row * width + x]
            b, g, r, _ = palette[idx * 4 : idx * 4 + 4]
            transparent = (mask[src_row * row_bytes + x // 8] >> (7 - (x % 8))) & 1
            o = (y * width + x) * 4
            rgba[o : o + 4] = bytes((r, g, b, 0 if transparent else 255))
    return {"width": width, "height": height, "hotspot": [hot_x, hot_y], "rgba": bytes(rgba)}


def write_png(path, width, height, rgba):
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF)

    rows = bytearray()
    stride = width * 4
    for y in range(height):
        rows.append(0)  # filter: none, so pixels stay exact
        rows.extend(rgba[y * stride : (y + 1) * stride])
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--source", default=DEFAULT_SOURCE)
    ap.add_argument("--out", default=DEFAULT_OUT)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)

    manifest = {"source": "user-supplied", "format": "RIFF ACON (Windows animated cursor)", "cursors": {}}
    for ani_id in EXPECTED_IDS:
        name = "ani%s.ani" % ani_id
        path = os.path.join(args.source, name)
        if not os.path.exists(path):
            sys.exit("missing %s" % path)
        data = open(path, "rb").read()
        meta = parse_ani(data)
        frames = [decode_cur(icon) for icon in meta["icons"]]
        if len(frames) != meta["frames"]:
            raise ValueError("%s: header says %d frames, found %d" % (name, meta["frames"], len(frames)))
        if len(meta["rate"]) != len(frames):
            raise ValueError("%s: %d rates for %d frames" % (name, len(meta["rate"]), len(frames)))
        hotspots = {tuple(f["hotspot"]) for f in frames}
        if len(hotspots) != 1:
            raise ValueError("%s: per-frame hotspots differ: %r" % (name, hotspots))
        files = []
        for i, frame in enumerate(frames):
            if (frame["width"], frame["height"]) != (meta["width"], meta["height"]):
                raise ValueError("%s frame %d: size mismatch" % (name, i))
            file_name = "cursor-%s-%d.png" % (ani_id, i)
            write_png(os.path.join(args.out, file_name), frame["width"], frame["height"], frame["rgba"])
            files.append(file_name)
        manifest["cursors"][ani_id] = {
            "ani": name,
            "sha256": hashlib.sha256(data).hexdigest(),
            "title": meta["info"].get("INAM"),
            "author": meta["info"].get("IART"),
            "width": meta["width"],
            "height": meta["height"],
            "hotspot": list(hotspots)[0],
            "rateJiffies": meta["rate"],
            "headerJifRate": meta["header_rate"],
            "frames": files,
        }
        print(
            "ani%s: %dx%d, %d frames, hotspot %s, rate %s jiffies (%.3f s/frame)"
            % (
                ani_id,
                meta["width"],
                meta["height"],
                len(frames),
                list(hotspots)[0],
                meta["rate"],
                meta["rate"][0] / 60.0,
            )
        )
    with open(os.path.join(args.out, "manifest.json"), "w") as f:
        json.dump(manifest, f, indent=2, sort_keys=True)
        f.write("\n")
    print(
        "wrote %d PNGs + manifest.json to %s" % (sum(len(c["frames"]) for c in manifest["cursors"].values()), args.out)
    )


if __name__ == "__main__":
    main()
