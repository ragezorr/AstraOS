#!/usr/bin/env python3
"""Generate all AstraOS Plymouth (`two-step`) and GRUB theme PNG assets reproducibly.

Uses `crates/astra-ui/assets/brand/astraos-logo.svg` as the single source of truth
and rasterizes vector assets via `rsvg-convert` (librsvg).
"""

from __future__ import annotations

import math
import shutil
import subprocess
import tempfile
from pathlib import Path

PKG_DIR = Path(__file__).resolve().parent.parent
REPO_DIR = PKG_DIR.parent.parent
LOGO_SVG = REPO_DIR / "crates" / "astra-ui" / "assets" / "brand" / "astraos-logo.svg"
PLYMOUTH_DIR = PKG_DIR / "astraos"
GRUB_DIR = PKG_DIR / "grub" / "astraos"

THROBBER_FRAMES = 36


def rasterize_svg(svg_text: str, out_png: Path, width: int, height: int) -> None:
    out_png.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("w", suffix=".svg", delete=False, encoding="utf-8") as tmp:
        tmp.write(svg_text)
        tmp_path = Path(tmp.name)
    try:
        subprocess.run(
            ["rsvg-convert", "-w", str(width), "-h", str(height), "-o", str(out_png), str(tmp_path)],
            check=True,
        )
    finally:
        tmp_path.unlink(missing_ok=True)


def generate_watermark() -> None:
    if not LOGO_SVG.is_file():
        raise FileNotFoundError(f"Canonical logo SVG not found: {LOGO_SVG}")
    out_png = PLYMOUTH_DIR / "watermark.png"
    out_png.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        ["rsvg-convert", "-w", "168", "-h", "168", "-o", str(out_png), str(LOGO_SVG)],
        check=True,
    )


def build_throbber_frame_svg(angle_deg: float) -> str:
    """Delicate 32x32 AstraOS comet-arc spinner frame."""
    cx, cy, r = 16.0, 16.0, 11.5
    stroke_w = 2.4
    segments = 24
    arc_span_deg = 225.0
    step_deg = arc_span_deg / segments

    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">',
        f'  <circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="#F3F6FC" stroke-opacity="0.11" stroke-width="{stroke_w}"/>',
    ]

    # Draw smooth fading comet tail segments from faint tail -> luminous head.
    for i in range(segments):
        t0 = i / segments
        t1 = (i + 1) / segments
        a0 = math.radians(angle_deg - arc_span_deg + i * step_deg)
        a1 = math.radians(angle_deg - arc_span_deg + (i + 1) * step_deg + 1.5)
        x0 = cx + r * math.cos(a0)
        y0 = cy + r * math.sin(a0)
        x1 = cx + r * math.cos(a1)
        y1 = cy + r * math.sin(a1)

        t_mid = (t0 + t1) * 0.5
        opacity = (t_mid ** 1.65) * 0.92
        # Smooth color transition: AstraOS accent #89AFFF -> luminous starlight #F3F6FC at head
        cr = round(137 + (243 - 137) * (t_mid ** 1.3))
        cg = round(175 + (246 - 175) * (t_mid ** 1.3))
        cb = round(255 + (252 - 255) * (t_mid ** 1.3))
        color = f"#{cr:02X}{cg:02X}{cb:02X}"
        cap = "round" if i == segments - 1 else "butt"
        parts.append(
            f'  <path d="M {x0:.3f} {y0:.3f} A {r} {r} 0 0 1 {x1:.3f} {y1:.3f}" '
            f'fill="none" stroke="{color}" stroke-opacity="{opacity:.3f}" '
            f'stroke-width="{stroke_w}" stroke-linecap="{cap}"/>'
        )

    parts.append("</svg>\n")
    return "\n".join(parts)


def generate_throbber() -> None:
    for idx in range(1, THROBBER_FRAMES + 1):
        angle = (idx - 1) * (360.0 / THROBBER_FRAMES) - 90.0
        svg = build_throbber_frame_svg(angle)
        rasterize_svg(svg, PLYMOUTH_DIR / f"throbber-{idx:04d}.png", 32, 32)


def generate_dialog_assets() -> None:
    """AstraOS dark-theme LUKS password prompt controls for two-step."""
    # lock.png (36x36): left cap of unified password pill, flush on right edge x=36
    lock_svg = """<svg xmlns="http://www.w3.org/2000/svg" width="36" height="36" viewBox="0 0 36 36">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="36" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#212D43"/>
      <stop offset="100%" stop-color="#182132"/>
    </linearGradient>
  </defs>
  <!-- Left rounded body flush with right seam -->
  <path d="M 10 0.75 L 36 0.75 L 36 35.25 L 10 35.25 A 9.25 9.25 0 0 1 0.75 26 L 0.75 10 A 9.25 9.25 0 0 1 10 0.75 Z" fill="url(#bg)"/>
  <!-- Continuous focus border (top, left, bottom; open on right seam) -->
  <path d="M 36 0.75 L 10 0.75 A 9.25 9.25 0 0 0 0.75 10 L 0.75 26 A 9.25 9.25 0 0 0 10 35.25 L 36 35.25" fill="none" stroke="#89AFFF" stroke-opacity="0.72" stroke-width="1.5"/>
  <!-- Subtle inner divider between lock icon and text entry -->
  <line x1="35.5" y1="8" x2="35.5" y2="28" stroke="#36445D" stroke-opacity="0.7" stroke-width="1"/>
  <!-- Crisp lock symbol -->
  <g fill="none" stroke="#DCE7FA" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
    <rect x="12.25" y="16.75" width="11.5" height="9" rx="2.2" fill="#DCE7FA" fill-opacity="0.16"/>
    <path d="M 14.75 16.75 V 14.1 A 3.25 3.25 0 0 1 21.25 14.1 V 16.75"/>
  </g>
  <circle cx="18" cy="21.1" r="1.2" fill="#DCE7FA"/>
</svg>
"""
    rasterize_svg(lock_svg, PLYMOUTH_DIR / "lock.png", 36, 36)

    # entry.png (284x36): flush right body of unified password pill
    entry_svg = """<svg xmlns="http://www.w3.org/2000/svg" width="284" height="36" viewBox="0 0 284 36">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="36" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#212D43"/>
      <stop offset="100%" stop-color="#182132"/>
    </linearGradient>
  </defs>
  <path d="M 0 0.75 L 274 0.75 A 9.25 9.25 0 0 1 283.25 10 L 283.25 26 A 9.25 9.25 0 0 1 274 35.25 L 0 35.25 Z" fill="url(#bg)"/>
  <path d="M 0 0.75 L 274 0.75 A 9.25 9.25 0 0 1 283.25 10 L 283.25 26 A 9.25 9.25 0 0 1 274 35.25 L 0 35.25" fill="none" stroke="#89AFFF" stroke-opacity="0.72" stroke-width="1.5"/>
</svg>
"""
    rasterize_svg(entry_svg, PLYMOUTH_DIR / "entry.png", 284, 36)

    # bullet.png (10x10): crisp starlight password dot
    bullet_svg = """<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10">
  <circle cx="5" cy="5" r="3.4" fill="#F3F6FC"/>
</svg>
"""
    rasterize_svg(bullet_svg, PLYMOUTH_DIR / "bullet.png", 10, 10)

    # capslock.png (24x28): AstraOS accent Caps Lock warning glyph
    capslock_svg = """<svg xmlns="http://www.w3.org/2000/svg" width="24" height="28" viewBox="0 0 24 28">
  <path d="M 12 4.5 L 19.5 13 H 15.2 V 18.2 H 8.8 V 13 H 4.5 Z" fill="#89AFFF" stroke="#89AFFF" stroke-width="1.2" stroke-linejoin="round"/>
  <rect x="8.3" y="21.2" width="7.4" height="2.6" rx="1.2" fill="#89AFFF"/>
</svg>
"""
    rasterize_svg(capslock_svg, PLYMOUTH_DIR / "capslock.png", 24, 28)


def generate_grub_slices() -> None:
    """Generate 9-slice transparent item_*.png and rounded AstraOS cobalt select_*.png for GRUB."""
    GRUB_DIR.mkdir(parents=True, exist_ok=True)
    # 1. Transparent 9-slice tiles for unselected items (exact 8px borders matching select_*.png)
    item_specs = {
        "item_nw.png": (8, 8),
        "item_n.png": (1, 8),
        "item_ne.png": (8, 8),
        "item_w.png": (8, 1),
        "item_c.png": (1, 1),
        "item_e.png": (8, 1),
        "item_sw.png": (8, 8),
        "item_s.png": (1, 8),
        "item_se.png": (8, 8),
    }
    for name, (w, h) in item_specs.items():
        svg = f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"/>\n'
        rasterize_svg(svg, GRUB_DIR / name, w, h)

    # 2. Rounded 8px-radius AstraOS cobalt highlight pill (#2357C7 with subtle 1px top highlight #3D73E6)
    # Full conceptual pill: 24x24 with rx=8; corners are 8x8 slices, edges are 1x8 / 8x1, center 1x1.
    fill = "#2357C7"
    top_hi = "#3E75E8"
    select_svgs = {
        "select_nw.png": (
            8,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8">'
            f'<path d="M 8 0 A 8 8 0 0 0 0 8 L 8 8 Z" fill="{fill}"/>'
            f'<path d="M 8 0.5 A 7.5 7.5 0 0 0 0.5 8" fill="none" stroke="{top_hi}" stroke-width="1"/>'
            f"</svg>",
        ),
        "select_n.png": (
            1,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="8" viewBox="0 0 1 8">'
            f'<rect width="1" height="8" fill="{fill}"/>'
            f'<rect width="1" height="1" fill="{top_hi}"/>'
            f"</svg>",
        ),
        "select_ne.png": (
            8,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8">'
            f'<path d="M 0 0 A 8 8 0 0 1 8 8 L 0 8 Z" fill="{fill}"/>'
            f'<path d="M 0 0.5 A 7.5 7.5 0 0 1 7.5 8" fill="none" stroke="{top_hi}" stroke-width="1"/>'
            f"</svg>",
        ),
        "select_w.png": (
            8,
            1,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="1" viewBox="0 0 8 1">'
            f'<rect width="8" height="1" fill="{fill}"/></svg>',
        ),
        "select_c.png": (
            1,
            1,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1" viewBox="0 0 1 1">'
            f'<rect width="1" height="1" fill="{fill}"/></svg>',
        ),
        "select_e.png": (
            8,
            1,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="1" viewBox="0 0 8 1">'
            f'<rect width="8" height="1" fill="{fill}"/></svg>',
        ),
        "select_sw.png": (
            8,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8">'
            f'<path d="M 0 0 A 8 8 0 0 0 8 8 L 8 0 Z" fill="{fill}"/></svg>',
        ),
        "select_s.png": (
            1,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="8" viewBox="0 0 1 8">'
            f'<rect width="1" height="8" fill="{fill}"/></svg>',
        ),
        "select_se.png": (
            8,
            8,
            f'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8">'
            f'<path d="M 8 0 A 8 8 0 0 1 0 8 L 0 0 Z" fill="{fill}"/></svg>',
        ),
    }
    for name, (w, h, svg) in select_svgs.items():
        rasterize_svg(svg, GRUB_DIR / name, w, h)


def main() -> None:
    if shutil.which("rsvg-convert") is None:
        raise RuntimeError("rsvg-convert is required (Arch package: librsvg)")
    generate_watermark()
    generate_throbber()
    generate_dialog_assets()
    generate_grub_slices()
    print(f"Generated Plymouth assets in {PLYMOUTH_DIR} and GRUB slices in {GRUB_DIR}")


if __name__ == "__main__":
    main()
