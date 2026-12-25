#!/usr/bin/env python3
"""Builds packages/settings-catalog/fonts/GhostexKeys.ttf, the small font every hotkey is drawn in.

Run it from the repository root: uvx --from fonttools python tooling/key-font/build.py

The Mac's keys and the named keys are Inter's own drawings (SIL Open Font License, which the result
stays under). Ctrl, Alt, the Windows key and Hyper are drawn here, and Escape is the letters ESC. The order below is the order of
`KEYS` in packages/settings-catalog/src/key_icons.rs: change both together.
"""

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.reverseContourPen import ReverseContourPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

FIRST = 0x10F100
INTER = ".dependencies/app-fonts/inter/"
OUT = "packages/settings-catalog/fonts/GhostexKeys.ttf"
regular, medium, semibold = (TTFont(f"{INTER}Inter-{weight}.ttf") for weight in ("Regular", "Medium", "SemiBold"))
EM = regular["head"].unitsPerEm
CAP = regular["OS/2"].sCapHeight
# A drawn key is this wide and high, centred on the capitals, with this much room on each side.
SIDE, GAP = 0.92 * EM, 0.065 * EM


def inter(font, character, pen):
    font.getGlyphSet()[font.getBestCmap()[ord(character)]].draw(pen)


def bounds(font, character):
    pen = BoundsPen(font.getGlyphSet())
    inter(font, character, pen)
    return pen.bounds


def rounded(pen, x, y, w, h, r):
    k = r * 0.4477
    pen.moveTo((x + r, y + h))
    pen.lineTo((x + w - r, y + h))
    pen.curveTo((x + w - k, y + h), (x + w, y + h - k), (x + w, y + h - r))
    pen.lineTo((x + w, y + r))
    pen.curveTo((x + w, y + k), (x + w - k, y), (x + w - r, y))
    pen.lineTo((x + r, y))
    pen.curveTo((x + k, y), (x, y + k), (x, y + r))
    pen.lineTo((x, y + h - r))
    pen.curveTo((x, y + h - k), (x + k, y + h), (x + r, y + h))
    pen.closePath()


LEFT, BOTTOM = GAP, CAP / 2 - SIDE / 2


def letter_key(letter):
    """The letter inside an outlined key, its line as heavy as the strokes of Inter's own symbols."""

    def draw(pen):
        line = SIDE * 0.085
        rounded(pen, LEFT, BOTTOM, SIDE, SIDE, SIDE * 0.25)
        inner = SIDE - 2 * line
        rounded(ReverseContourPen(pen), LEFT + line, BOTTOM + line, inner, inner, SIDE * 0.25 - line)
        x0, y0, x1, y1 = bounds(semibold, letter)
        scale = SIDE * 0.54 / (y1 - y0)
        place = Transform(scale, 0, 0, scale, LEFT + SIDE / 2 - scale * (x0 + x1) / 2, CAP / 2 - scale * (y0 + y1) / 2)
        inter(semibold, letter, TransformPen(pen, place))

    return draw


def panes(pen):
    pane, between = SIDE * 0.43, SIDE * 0.08
    start = (SIDE - 2 * pane - between) / 2
    for column in (0, 1):
        for row in (0, 1):
            step = pane + between
            rounded(pen, LEFT + start + column * step, BOTTOM + start + row * step, pane, pane, pane * 0.17)


def spark(pen):
    u = SIDE / 16
    at = lambda x, y: (LEFT + x * u, BOTTOM + (16 - y) * u)
    pen.moveTo(at(8, 0.4))
    pen.curveTo(at(8.7, 5.5), at(10.5, 7.3), at(15.6, 8))
    pen.curveTo(at(10.5, 8.7), at(8.7, 10.5), at(8, 15.6))
    pen.curveTo(at(7.3, 10.5), at(5.5, 8.7), at(0.4, 8))
    pen.curveTo(at(5.5, 7.3), at(7.3, 5.5), at(8, 0.4))
    pen.closePath()


def mac_control(pen):
    """Inter's caret, larger: at a hotkey's size it is hard to see."""
    x0, y0, x1, y1 = bounds(regular, "⌃")
    scale = 1.4
    inter(regular, "⌃", TransformPen(pen, (scale, 0, 0, scale, GAP - scale * x0, CAP * 0.52 - scale * (y0 + y1) / 2)))


ESC_SCALE, ESC_SPACE, ESC_SIDE = 0.88, 0.03 * EM, 0.1 * EM


def esc_width():
    advances = [medium["hmtx"][medium.getBestCmap()[ord(letter)]][0] for letter in "ESC"]
    return 2 * ESC_SIDE + ESC_SCALE * sum(advances) + 2 * ESC_SPACE


def esc(pen):
    """The word itself, a little smaller than the capitals and centred on them like the other keys."""
    x = ESC_SIDE
    for letter in "ESC":
        inter(medium, letter, TransformPen(pen, (ESC_SCALE, 0, 0, ESC_SCALE, x, CAP * (1 - ESC_SCALE) / 2)))
        x += ESC_SCALE * medium["hmtx"][medium.getBestCmap()[ord(letter)]][0] + ESC_SPACE


KEYS = [
    ("ctrl", letter_key("C")),
    ("alt", letter_key("A")),
    ("super", panes),
    ("hyper", spark),
    ("macControl", mac_control),
    *[(name, character) for name, character in [
        ("macOption", "⌥"), ("shift", "⇧"), ("macCommand", "⌘"), ("enter", "↵"), ("escape", esc),
        ("tab", "⇥"), ("space", "␣"), ("backspace", "⌫"), ("delete", "⌦"), ("capsLock", "⇪"),
        ("home", "↖"), ("end", "↘"), ("pageUp", "⇞"), ("pageDown", "⇟"), ("insert", "⎀"),
        ("up", "↑"), ("down", "↓"), ("left", "←"), ("right", "→"),
    ]],
]

glyphs, metrics, characters = {}, {}, {}
empty = TTGlyphPen(None).glyph()
glyphs[".notdef"], metrics[".notdef"] = empty, (EM // 2, 0)
for index, (name, drawing) in enumerate(KEYS):
    target = TTGlyphPen(None)
    if callable(drawing):
        drawing(Cu2QuPen(target, max_err=EM / 1000, reverse_direction=False))
        width = 2 * GAP + SIDE
        if name == "macControl":
            x0, _, x1, _ = bounds(regular, "⌃")
            width = 2 * GAP + 1.4 * (x1 - x0)
        elif name == "escape":
            width = esc_width()
    else:
        inter(regular, drawing, target)
        width = regular["hmtx"][regular.getBestCmap()[ord(drawing)]][0]
    glyph = target.glyph(dropImpliedOnCurves=False)
    glyph.recalcBounds(None)
    glyphs[name], metrics[name] = glyph, (round(width), glyph.xMin)
    characters[FIRST + index] = name

# gpui takes a font as one to draw in only when it has an "m" (it measures layouts with it).
target = TTGlyphPen(None)
inter(regular, "m", target)
glyphs["m"] = target.glyph(dropImpliedOnCurves=False)
glyphs["m"].recalcBounds(None)
metrics["m"] = (regular["hmtx"][regular.getBestCmap()[ord("m")]][0], glyphs["m"].xMin)
characters[ord("m")] = "m"

build = FontBuilder(EM, isTTF=True)
build.setupGlyphOrder([".notdef", *[name for name, _ in KEYS], "m"])
build.setupCharacterMap(characters)
build.setupGlyf(glyphs)
build.setupHorizontalMetrics(metrics)
# Inter's own line metrics, so a hotkey never makes a line taller.
build.setupHorizontalHeader(ascent=regular["hhea"].ascent, descent=regular["hhea"].descent)
build.setupNameTable({
    "familyName": "Ghostex Keys",
    "styleName": "Regular",
    "uniqueFontIdentifier": "Ghostex Keys Regular",
    "fullName": "Ghostex Keys",
    "psName": "GhostexKeys-Regular",
    "version": "Version 1.000",
    "copyright": regular["name"].getDebugName(0),
    "licenseDescription": regular["name"].getDebugName(13) or "SIL Open Font License, Version 1.1",
    "licenseInfoURL": "https://openfontlicense.org",
})
os2 = regular["OS/2"]
build.setupOS2(sTypoAscender=os2.sTypoAscender, sTypoDescender=os2.sTypoDescender, sTypoLineGap=os2.sTypoLineGap,
               usWinAscent=os2.usWinAscent, usWinDescent=os2.usWinDescent, sCapHeight=CAP, sxHeight=os2.sxHeight)
build.setupPost()
build.font["head"].created = build.font["head"].modified = 0
build.font.recalcTimestamp = False
build.save(OUT)
print(OUT, len(KEYS), "keys")
