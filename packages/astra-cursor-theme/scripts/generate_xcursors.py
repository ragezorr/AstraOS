#!/usr/bin/env python3
"""Generate standard Freedesktop multi-size XCursor binaries from AstraOS cursor SVGs.

Uses only Python stdlib + `rsvg-convert` (librsvg). Produces spec-compliant `Xcur`
binaries (24 / 36 / 48 nominal sizes -> 32x32 / 48x48 / 64x64 premultiplied ARGB8888)
plus standard Wayland, X11, toolkit, and CSS cursor symlink aliases.
"""

from __future__ import annotations

import shutil
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

PKG_DIR = Path(__file__).resolve().parent.parent
REPO_DIR = PKG_DIR.parent.parent
SVG_DIR = REPO_DIR / "crates" / "astra-ui" / "assets" / "cursors"
CURSORS_OUT = PKG_DIR / "AstraOS" / "cursors"

XCUR_MAGIC = b"Xcur"
XCUR_HEADER_SIZE = 16
XCUR_VERSION = 0x00010000
XCUR_IMAGE_TYPE = 0xFFFD0002
XCUR_IMAGE_HEADER_SIZE = 36
XCUR_IMAGE_VERSION = 1

# (canonical_name, logical_hx_in_32, logical_hy_in_32, aliases)
CURSOR_SPECS: list[tuple[str, int, int, tuple[str, ...]]] = [
    ("default", 6, 4, ("left_ptr", "arrow", "top_left_arrow", "right_ptr")),
    (
        "pointer",
        12,
        4,
        (
            "hand",
            "hand1",
            "hand2",
            "pointing_hand",
            "9d800788f1b08800ae810202380a0822",
            "e29285e634086352946a0e7090d73106",
        ),
    ),
    ("text", 16, 16, ("xterm", "ibeam", "vertical-text")),
    ("grab", 16, 15, ("openhand",)),
    ("grabbing", 16, 16, ("closedhand", "dnd-move")),
    ("move", 16, 16, ("fleur", "size_all", "all-scroll", "all-resize")),
    (
        "ew-resize",
        16,
        16,
        (
            "e-resize",
            "w-resize",
            "col-resize",
            "sb_h_double_arrow",
            "size_hor",
            "left_side",
            "right_side",
            "split_h",
            "h_double_arrow",
        ),
    ),
    (
        "ns-resize",
        16,
        16,
        (
            "n-resize",
            "s-resize",
            "row-resize",
            "sb_v_double_arrow",
            "size_ver",
            "top_side",
            "bottom_side",
            "split_v",
            "v_double_arrow",
        ),
    ),
    (
        "nwse-resize",
        16,
        16,
        ("nw-resize", "se-resize", "bd_double_arrow", "size_fdiag", "top_left_corner", "bottom_right_corner"),
    ),
    (
        "nesw-resize",
        16,
        16,
        ("ne-resize", "sw-resize", "fd_double_arrow", "size_bdiag", "top_right_corner", "bottom_left_corner"),
    ),
    ("crosshair", 16, 16, ("cross", "cell", "tcross", "plus")),
    (
        "not-allowed",
        16,
        16,
        ("no-drop", "crossed_circle", "forbidden", "circle", "dnd-no-drop", "03b6e0fcb3499374a867c041f52298f0"),
    ),
    (
        "progress",
        6,
        4,
        ("left_ptr_watch", "half-busy", "08e8e1c95fe2fc01f976f1e063a24ccd", "3ecb610c1bf2410f44200f48c40d3599"),
    ),
    ("wait", 16, 16, ("watch",)),
    (
        "copy",
        6,
        4,
        ("dnd-copy", "alias", "dnd-link", "dnd-ask", "1081e37283d90000800003c07f3ef6bf", "6407b0e94181790501fd1e167b474872"),
    ),
    ("help", 6, 4, ("question_arrow", "whats_this", "left_ptr_help", "d9ce0ab605698f320427677b458ad60b")),
    ("context-menu", 6, 4, ()),
]

# (nominal_size, canvas_px)
SIZES: list[tuple[int, int]] = [(24, 32), (36, 48), (48, 64)]


def decode_rgba_png(path: Path) -> tuple[int, int, bytes]:
    """Minimal stdlib decoder for 8-bit non-interlaced RGBA PNGs produced by rsvg-convert."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"Not a PNG file: {path}")

    pos = 8
    width = height = 0
    idat = bytearray()
    while pos < len(data):
        length, ctype = struct.unpack_from(">I4s", data, pos)
        payload = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(">IIBBBBB", payload)
            if (bit_depth, color_type, comp, filt, interlace) != (8, 6, 0, 0, 0):
                raise ValueError(f"Unsupported PNG format in {path}: {(bit_depth, color_type, interlace)}")
        elif ctype == b"IDAT":
            idat.extend(payload)
        elif ctype == b"IEND":
            break

    raw = zlib.decompress(bytes(idat))
    bpp = 4
    stride = width * bpp
    recon = bytearray(height * stride)
    prev = bytes(stride)

    def paeth(a: int, b: int, c: int) -> int:
        p = a + b - c
        pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
        if pa <= pb and pa <= pc:
            return a
        return b if pb <= pc else c

    idx = 0
    for y in range(height):
        ftype = raw[idx]
        idx += 1
        row = bytearray(raw[idx : idx + stride])
        idx += stride
        if ftype == 1:
            for x in range(bpp, stride):
                row[x] = (row[x] + row[x - bpp]) & 0xFF
        elif ftype == 2:
            for x in range(stride):
                row[x] = (row[x] + prev[x]) & 0xFF
        elif ftype == 3:
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                row[x] = (row[x] + ((left + prev[x]) >> 1)) & 0xFF
        elif ftype == 4:
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev[x]
                up_left = prev[x - bpp] if x >= bpp else 0
                row[x] = (row[x] + paeth(left, up, up_left)) & 0xFF
        elif ftype != 0:
            raise ValueError(f"Unknown PNG filter {ftype}")
        recon[y * stride : (y + 1) * stride] = row
        prev = bytes(row)

    # Convert straight-alpha RGBA -> premultiplied little-endian ARGB8888 ([B, G, R, A])
    out = bytearray(len(recon))
    for i in range(0, len(recon), 4):
        r, g, b, a = recon[i], recon[i + 1], recon[i + 2], recon[i + 3]
        if a == 0:
            continue
        if a == 255:
            out[i] = b
            out[i + 1] = g
            out[i + 2] = r
            out[i + 3] = 255
        else:
            out[i] = (b * a + 127) // 255
            out[i + 1] = (g * a + 127) // 255
            out[i + 2] = (r * a + 127) // 255
            out[i + 3] = a
    return width, height, bytes(out)


def write_xcursor(out_path: Path, frames: list[tuple[int, int, int, int, int, bytes]]) -> None:
    """Write a multi-size XCursor file. Each frame is (nominal, w, h, xhot, yhot, argb_premul)."""
    ntoc = len(frames)
    header = struct.pack("<4sIII", XCUR_MAGIC, XCUR_HEADER_SIZE, XCUR_VERSION, ntoc)
    toc = bytearray()
    chunks = bytearray()
    chunk_offset = XCUR_HEADER_SIZE + ntoc * 12

    for nominal, w, h, xhot, yhot, pixels in frames:
        toc.extend(struct.pack("<III", XCUR_IMAGE_TYPE, nominal, chunk_offset))
        chunk_hdr = struct.pack(
            "<IIIIIIIII",
            XCUR_IMAGE_HEADER_SIZE,
            XCUR_IMAGE_TYPE,
            nominal,
            XCUR_IMAGE_VERSION,
            w,
            h,
            xhot,
            yhot,
            50,
        )
        chunks.extend(chunk_hdr)
        chunks.extend(pixels)
        chunk_offset += len(chunk_hdr) + len(pixels)

    out_path.write_bytes(header + bytes(toc) + bytes(chunks))


def main() -> None:
    if shutil.which("rsvg-convert") is None:
        raise RuntimeError("rsvg-convert is required (Arch package: librsvg)")
    if CURSORS_OUT.exists():
        shutil.rmtree(CURSORS_OUT)
    CURSORS_OUT.mkdir(parents=True)

    with tempfile.TemporaryDirectory(prefix="astra-xcur-") as tmpdir:
        tmp = Path(tmpdir)
        for name, hx, hy, aliases in CURSOR_SPECS:
            svg_path = SVG_DIR / f"{name}.svg"
            if not svg_path.is_file():
                raise FileNotFoundError(f"Missing cursor SVG: {svg_path}")
            frames = []
            for nominal, px in SIZES:
                png_path = tmp / f"{name}-{px}.png"
                subprocess.run(
                    ["rsvg-convert", "-w", str(px), "-h", str(px), "-o", str(png_path), str(svg_path)],
                    check=True,
                )
                w, h, pixels = decode_rgba_png(png_path)
                scale = px / 32.0
                frames.append((nominal, w, h, round(hx * scale), round(hy * scale), pixels))
            write_xcursor(CURSORS_OUT / name, frames)
            for alias in aliases:
                link = CURSORS_OUT / alias
                if link.exists() or link.is_symlink():
                    link.unlink()
                link.symlink_to(name)

    total = len(list(CURSORS_OUT.iterdir()))
    print(f"Generated {len(CURSOR_SPECS)} multi-size XCursor binaries ({total} total entries with aliases) in {CURSORS_OUT}")


if __name__ == "__main__":
    main()
