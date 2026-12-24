#!/usr/bin/env python3
"""Build the Google Play listing graphics from real screenshots of the Android app.

`source/phone/NN-*.png` are untouched 1080 x 1920 screenshots of the released
Android app on a virtual Android phone, with made-up projects (README.md says
how they were taken). This script only adds the caption above them.

Outputs (24-bit PNG, no alpha, except the 512 icon which is 32-bit):

  graphics/icon-512.png            512 x 512
  graphics/feature-graphic.png     1024 x 500
  graphics/phone/NN-*.png          1080 x 1920

Usage, from the repository root or from this directory:

  python3 tooling/release-mobile/play-store/graphics/compose.py
  python3 tooling/release-mobile/play-store/graphics/compose.py --plain   # no captions
  python3 tooling/release-mobile/play-store/graphics/compose.py --check

Requires Pillow (pip install pillow).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from PIL import Image, ImageCms, ImageDraw, ImageFilter, ImageFont

HERE = Path(__file__).resolve().parent
PLAY = HERE.parent
ICON_SOURCE = HERE / "source/icon.png"
SCREENS = HERE / "source/phone"
CAPTIONS = HERE / "captions.json"

PHONE_SIZE = (1080, 1920)
# Google asks for captions on at most a fifth of the picture (384 px).
CAPTION_H = 288
ALT_LIMIT = 140

LIMITS = {
    "name": 30,
    "shortDescription": 80,
    "fullDescription": 4000,
    "releaseNotes": 500,
}

SRGB = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()


def font_path(weight: str) -> Path:
    candidates = [
        Path(f"/usr/share/fonts/truetype/macos/Inter-{weight}.ttf"),
        Path(f"/Library/Fonts/Inter-{weight}.ttf"),
        Path(f"/System/Library/Fonts/Supplemental/Inter-{weight}.ttf"),
        *(Path(f"/usr/share/fonts/{folder}/Inter-{weight}.{kind}") for folder in ("inter", "OTF", "TTF") for kind in ("otf", "ttf")),
    ]
    fallback = {
        "Regular": "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "Medium": "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "SemiBold": "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "Bold": "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    }
    mac_fallback = {
        "Regular": "/Library/Fonts/SF-Compact-Display-Regular.otf",
        "Medium": "/Library/Fonts/SF-Compact-Display-Medium.otf",
        "SemiBold": "/Library/Fonts/SF-Compact-Display-Semibold.otf",
        "Bold": "/Library/Fonts/SF-Compact-Display-Bold.otf",
    }
    for path in candidates:
        if path.is_file():
            return path
    if Path(mac_fallback[weight]).is_file():
        return Path(mac_fallback[weight])
    return Path(fallback[weight])


# One file with every weight, drawn from Inter (Arch, Fedora and GNOME ship it).
VARIABLE_FONT = Path("/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf")
VARIABLE_WEIGHTS = {"Regular": 400, "Medium": 500, "SemiBold": 600, "Bold": 700}


def font(weight: str, size: int) -> ImageFont.FreeTypeFont:
    path = font_path(weight)
    if "Inter" in path.name or not VARIABLE_FONT.is_file():
        return ImageFont.truetype(str(path), size)
    face = ImageFont.truetype(str(VARIABLE_FONT), size)
    face.set_variation_by_axes([VARIABLE_WEIGHTS[weight] if axis["name"] == b"Weight" else axis["default"] for axis in face.get_variation_axes()])
    return face


def save_rgb(image: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    rgb = image.convert("RGB")
    rgb.save(path, "PNG", optimize=True, compress_level=9, icc_profile=SRGB)


def save_rgba(image: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    rgba = image.convert("RGBA")
    if rgba.getextrema()[3][0] == 0 and rgba.getextrema()[3][1] == 0:
        raise SystemExit(f"{path.name} has an empty alpha channel")
    rgba.save(path, "PNG", optimize=True, compress_level=9, icc_profile=SRGB)


def vertical_gradient(size: tuple[int, int], top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    width, height = size
    image = Image.new("RGB", size)
    draw = ImageDraw.Draw(image)
    for y in range(height):
        t = y / max(height - 1, 1)
        color = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        draw.line((0, y, width, y), fill=color)
    return image


def render_icon() -> Path:
    with Image.open(ICON_SOURCE) as opened:
        source = opened.convert("RGB")
    icon = source.resize((512, 512), Image.Resampling.LANCZOS).convert("RGBA")
    # Play's hi-res icon is 32-bit. The source tile is opaque, so the alpha is solid.
    output = HERE / "icon-512.png"
    save_rgba(icon, output)
    return output


def rounded(image: Image.Image, radius: int) -> Image.Image:
    mask = Image.new("L", image.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, image.width - 1, image.height - 1), radius=radius, fill=255)
    out = image.convert("RGBA")
    out.putalpha(mask)
    return out


def place(canvas: Image.Image, piece: Image.Image, at: tuple[int, int], radius: int) -> Image.Image:
    """Lay a rounded screenshot on the background with a soft shadow and a hairline. No phone frame: Google advises against device pictures."""
    x, y = at
    box = (x, y, x + piece.width, y + piece.height)
    shadow = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(box, radius=radius, fill=(0, 0, 0, 120))
    out = Image.alpha_composite(canvas.convert("RGBA"), shadow.filter(ImageFilter.GaussianBlur(20)))
    out.alpha_composite(rounded(piece, radius), at) if box[2] <= canvas.width and box[3] <= canvas.height else out.paste(piece, at, rounded(piece, radius))
    ImageDraw.Draw(out).rounded_rectangle((box[0] - 1, box[1] - 1, box[2], box[3]), radius=radius, outline=(255, 255, 255, 60), width=2)
    return out.convert("RGB")


def screen(name: str) -> Image.Image:
    with Image.open(SCREENS / name) as opened:
        image = opened.convert("RGB")
    if image.size != PHONE_SIZE:
        raise SystemExit(f"{name} is {image.size}, expected 1080x1920")
    return image


def render_feature(row: dict) -> Path:
    """The words on the left, a real piece of one screenshot on the right. The app icon stays out: Play shows it beside this picture."""
    image = vertical_gradient((1024, 500), (43, 96, 190), (10, 36, 92))
    piece = screen(row["file"]).crop(tuple(row["crop"]))
    piece = piece.resize((row["width"], round(piece.height * row["width"] / piece.width)), Image.Resampling.LANCZOS)
    image = place(image, piece, (1024 - row["width"] - 48, (500 - piece.height) // 2), 22)
    draw = ImageDraw.Draw(image)
    y = row["top"]
    for line in row["headline"]:
        draw.text((48, y), line, font=font("SemiBold", 50), fill="#f4f7fb")
        y += 62
    for line in row["subline"]:
        draw.text((48, y + 16), line, font=font("Regular", 26), fill="#d5e2f2")
        y += 36
    output = HERE / "feature-graphic.png"
    save_rgb(image, output)
    return output


def render_phone(row: dict, plain: bool) -> Path:
    shot = screen(row["file"])
    output = HERE / "phone" / row["file"]
    if plain:
        save_rgb(shot, output)
        return output
    canvas = vertical_gradient(PHONE_SIZE, (43, 96, 190), (10, 36, 92))
    draw = ImageDraw.Draw(canvas)
    face = font("SemiBold", 62)
    for text, text_face, fill, y in ((row["headline"], face, "#f4f7fb", 78), (row["subline"], font("Regular", 36), "#d5e2f2", 168)):
        width = draw.textbbox((0, 0), text, font=text_face)[2]
        if width > PHONE_SIZE[0] - 96:
            raise SystemExit(f"{row['file']}: \"{text}\" is too wide")
        draw.text(((PHONE_SIZE[0] - width) // 2, y), text, font=text_face, fill=fill)
    height = PHONE_SIZE[1] - CAPTION_H - 40
    small = shot.resize((round(PHONE_SIZE[0] * height / PHONE_SIZE[1]), height), Image.Resampling.LANCZOS)
    save_rgb(place(canvas, small, ((PHONE_SIZE[0] - small.width) // 2, CAPTION_H), 36), output)
    return output


def text_fields() -> dict[str, str]:
    listing = json.loads((PLAY / "listing.json").read_text())
    full = (PLAY / "description.en-US.txt").read_text().strip("\n")
    notes = (PLAY / "release-notes.en-US.txt").read_text().strip("\n")
    return {
        "name": listing["name"],
        "shortDescription": listing["shortDescription"],
        "fullDescription": full,
        "releaseNotes": notes,
    }


def check_text() -> list[str]:
    problems = []
    for name, value in text_fields().items():
        limit = LIMITS[name]
        if len(value) > limit:
            problems.append(f"{name} is {len(value)} characters; Play allows {limit}")
        if value != value.strip():
            problems.append(f"{name} has leading or trailing whitespace")
    return problems


def check_images() -> list[str]:
    problems = []
    expected = {
        HERE / "icon-512.png": (512, 512, "RGBA"),
        HERE / "feature-graphic.png": (1024, 500, "RGB"),
    }
    for row in json.loads(CAPTIONS.read_text())["phone"]:
        expected[HERE / "phone" / row["file"]] = (*PHONE_SIZE, "RGB")
        if len(row["alt"]) > ALT_LIMIT:
            problems.append(f"{row['file']} alt text is {len(row['alt'])} characters; Google asks for {ALT_LIMIT} or less")
    for path, (width, height, mode) in expected.items():
        if not path.is_file():
            problems.append(f"missing {path.relative_to(PLAY)}")
            continue
        with Image.open(path) as image:
            if image.size != (width, height):
                problems.append(f"{path.name} is {image.size}, expected {width}x{height}")
            if image.mode != mode:
                problems.append(f"{path.name} mode is {image.mode}, expected {mode}")
            if mode == "RGB" and "A" in image.mode:
                problems.append(f"{path.name} has an alpha channel")
            if path.stat().st_size > 8 * 1024 * 1024:
                problems.append(f"{path.name} is over Play's 8 MB screenshot limit")
    icon = HERE / "icon-512.png"
    if icon.is_file() and icon.stat().st_size > 1024 * 1024:
        problems.append("icon-512.png is over Play's 1024 KB icon limit")
    return problems


def report() -> None:
    print("Text fields (characters, Play limits in parentheses):")
    for name, value in text_fields().items():
        print(f"  {name}: {len(value)} ({LIMITS[name]})")
    print("Graphics:")
    for path in [HERE / "icon-512.png", HERE / "feature-graphic.png", *sorted((HERE / "phone").glob("*.png"))]:
        if not path.is_file():
            continue
        with Image.open(path) as image:
            print(f"  {path.relative_to(PLAY)}  {image.size[0]}x{image.size[1]}  {image.mode}  {path.stat().st_size} bytes")


def main() -> None:
    check_only = "--check" in sys.argv
    if not check_only:
        if not ICON_SOURCE.is_file():
            raise SystemExit(f"missing icon source {ICON_SOURCE}")
        captions = json.loads(CAPTIONS.read_text())
        render_icon()
        render_feature(captions["feature"])
        for row in captions["phone"]:
            render_phone(row, "--plain" in sys.argv)
    problems = check_text() + check_images()
    report()
    if problems:
        print("Problems:")
        for problem in problems:
            print(f"  {problem}")
        raise SystemExit(1)


if __name__ == "__main__":
    main()
