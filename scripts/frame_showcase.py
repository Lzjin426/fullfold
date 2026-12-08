#!/usr/bin/env python3
"""
Compose Quiet-style promotional screenshots for Fullfold:
centers a captured Fullfold macOS window over `docs/images/showcase-wallpaper.webp`
with breathing margins, macOS rounded window corners, and a realistic soft drop shadow,
then exports a crisp Retina `.webp` image.

Usage:
  python3 scripts/frame_showcase.py <window-screenshot.png> <output.webp> [--wallpaper docs/images/showcase-wallpaper.webp]
"""

import argparse
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter


def round_mask(size: tuple[int, int], radius: int) -> Image.Image:
    w, h = size
    # Draw at 2x for smooth anti-aliased corners
    mask = Image.new("L", (w * 2, h * 2), 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle([0, 0, w * 2 - 1, h * 2 - 1], radius=radius * 2, fill=255)
    return mask.resize((w, h), Image.Resampling.LANCZOS)


def frame_screenshot(
    shot_path: Path,
    out_path: Path,
    wallpaper_path: Path,
    target_w: int = 2400,
    target_h: int = 1500,
    margin_ratio: float = 0.085,
    corner_radius: int = 24,
) -> None:
    bg = Image.open(wallpaper_path).convert("RGBA")
    # Center-crop wallpaper to exact target aspect ratio
    bg_ratio = bg.width / bg.height
    tgt_ratio = target_w / target_h
    if bg_ratio > tgt_ratio:
        new_w = int(bg.height * tgt_ratio)
        left = (bg.width - new_w) // 2
        bg = bg.crop((left, 0, left + new_w, bg.height))
    else:
        new_h = int(bg.width / tgt_ratio)
        top = (bg.height - new_h) // 2
        bg = bg.crop((0, top, bg.width, top + new_h))
    bg = bg.resize((target_w, target_h), Image.Resampling.LANCZOS)

    shot = Image.open(shot_path).convert("RGBA")
    max_w = int(target_w * (1.0 - margin_ratio * 2))
    max_h = int(target_h * (1.0 - margin_ratio * 2))
    scale = min(max_w / shot.width, max_h / shot.height)
    win_w = int(round(shot.width * scale))
    win_h = int(round(shot.height * scale))
    shot = shot.resize((win_w, win_h), Image.Resampling.LANCZOS)

    mask = round_mask((win_w, win_h), corner_radius)
    rounded = Image.new("RGBA", (win_w, win_h), (0, 0, 0, 0))
    rounded.paste(shot, (0, 0), mask)

    x = (target_w - win_w) // 2
    y = (target_h - win_h) // 2

    # Two-layer macOS studio shadow (ambient + contact)
    for offset_y, blur, alpha in [(26, 48, 95), (6, 14, 55)]:
        shadow_layer = Image.new("RGBA", (target_w, target_h), (0, 0, 0, 0))
        shadow_fill = Image.new("RGBA", (win_w, win_h), (0, 0, 0, alpha))
        shadow_layer.paste(shadow_fill, (x, y + offset_y), mask)
        shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(blur))
        bg = Image.alpha_composite(bg, shadow_layer)

    # Subtle 1px crisp outer rim
    rim = Image.new("RGBA", (win_w + 2, win_h + 2), (0, 0, 0, 0))
    rim_draw = ImageDraw.Draw(rim)
    rim_draw.rounded_rectangle(
        [0, 0, win_w + 1, win_h + 1],
        radius=corner_radius + 1,
        outline=(255, 255, 255, 70),
        width=2,
    )
    bg.alpha_composite(rim, (x - 1, y - 1))
    bg.alpha_composite(rounded, (x, y))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    bg.convert("RGB").save(out_path, format="WEBP", quality=90, method=6)
    print(f"Saved framed showcase image: {out_path} ({target_w}x{target_h})")


def main() -> None:
    parser = argparse.ArgumentParser(description="Frame a Fullfold window screenshot for README/launch.")
    parser.add_argument("screenshot", type=Path, help="Input window screenshot (.png/.jpg)")
    parser.add_argument("output", type=Path, help="Output .webp path")
    parser.add_argument(
        "--wallpaper",
        type=Path,
        default=Path("docs/images/showcase-wallpaper.webp"),
        help="Background wallpaper image",
    )
    args = parser.parse_args()
    frame_screenshot(args.screenshot, args.output, args.wallpaper)


if __name__ == "__main__":
    main()
