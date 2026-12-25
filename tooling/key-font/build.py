#!/usr/bin/env python3
"""Builds packages/settings-catalog/fonts/GhostexKeys.ttf, the small font every hotkey is drawn in.

Run it from the repository root: uvx --from fonttools python tooling/key-font/build.py

The Mac's keys are Inter's own drawings (SIL Open Font License, which the result stays under), Escape its
name in capitals. A Windows or Linux keyboard's keys, letters, digits and signs too, each stand in an
outlined box of one height: Ctrl, Alt, Escape and the keys with no clear sign as their names, the others as
Inter's signs, the Windows key and Hyper as drawn here. The order below is the order of `KEYS` in packages/settings-catalog/src/key_icons.rs: change both together.
"""

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.reverseContourPen import ReverseContourPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

FIRST = 0x10F100
INTER = ".dependencies/app-fonts/inter/"
OUT = "packages/settings-catalog/fonts/GhostexKeys.ttf"
regular, medium = (TTFont(f"{INTER}Inter-{weight}.ttf") for weight in ("Regular", "Medium"))
EM = regular["head"].unitsPerEm
CAP = regular["OS/2"].sCapHeight
# The room on each side of the Mac's Control.
GAP = 0.065 * EM


def inter(font, character, pen):
    glyphs = font.getGlyphSet()
    drawing = DecomposingRecordingPen(glyphs)
    glyphs[font.getBestCmap()[ord(character)]].draw(drawing)
    drawing.replay(pen)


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


def panes(pen, left, bottom, side):
    pane, between = side * 0.46, side * 0.08
    for column in (0, 1):
        for row in (0, 1):
            step = pane + between
            rounded(pen, left + column * step, bottom + row * step, pane, pane, pane * 0.17)


def spark(pen, left, bottom, side):
    u = side / 15.2
    at = lambda x, y: (left + (x - 0.4) * u, bottom + (15.6 - y) * u)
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


WORD_SCALE, WORD_SPACE, WORD_SIDE = 0.88, 0.03 * EM, 0.1 * EM


class Word:
    """A Mac key's name in capitals, a little smaller than the text's and centred on them like the other keys."""

    def __init__(self, letters):
        self.letters = letters
        self.steps = [WORD_SCALE * medium["hmtx"][medium.getBestCmap()[ord(letter)]][0] + WORD_SPACE for letter in letters]
        self.width = WORD_SIDE * 2 + sum(self.steps)

    def __call__(self, pen):
        x = WORD_SIDE
        for letter, step in zip(self.letters, self.steps):
            inter(medium, letter, TransformPen(pen, (WORD_SCALE, 0, 0, WORD_SCALE, x, CAP * (1 - WORD_SCALE) / 2)))
            x += step


# A Windows or Linux key's box: its height, line and corner, the room inside its line and beside it. What it
# holds is at LETTERS of the text's size, so a hotkey in 12px text still has 11px letters.
BOX, LINE, CORNER, PAD, BESIDE = 1.32 * EM, 0.07 * EM, 0.27 * EM, 0.2 * EM, 0.12 * EM
LETTERS, SIGNS, DRAWN = 0.92, 0.88, 0.62 * EM


class Boxed:
    """A key in its box: letters (every capital on one line), one sign centred on the capitals, or a drawing."""

    def __init__(self, content):
        if callable(content):
            self.left, self.right = 0, DRAWN
            self.draw = lambda pen, x: content(pen, x, CAP / 2 - DRAWN / 2, DRAWN)
        elif content.isascii():
            # The bar is as high as the box: smaller, it keeps clear of the line.
            size = LETTERS * (0.72 if content == "|" else 1)
            steps = [size * medium["hmtx"][medium.getBestCmap()[ord(c)]][0] + WORD_SPACE for c in content]
            self.left = bounds(medium, content[0])[0] * size
            self.right = sum(steps[:-1]) + bounds(medium, content[-1])[2] * size
            y = CAP * (1 - size) / 2
            if content in "()[]{}<>/\\|@$&~^*+-=#%":
                _, low, _, high = bounds(medium, content)
                y = CAP / 2 - size * (low + high) / 2

            def letters(pen, x):
                for c, step in zip(content, steps):
                    inter(medium, c, TransformPen(pen, (size, 0, 0, size, x, y)))
                    x += step

            self.draw = letters
        else:
            x0, low, x1, high = bounds(regular, content)
            self.left, self.right = x0 * SIGNS, x1 * SIGNS
            self.draw = lambda pen, x: inter(regular, content, TransformPen(pen, (SIGNS, 0, 0, SIGNS, x, CAP / 2 - SIGNS * (low + high) / 2)))
        self.box = max(BOX, self.right - self.left + 2 * (PAD + LINE))
        self.width = self.box + 2 * BESIDE

    def __call__(self, pen):
        bottom = CAP / 2 - BOX / 2
        rounded(pen, BESIDE, bottom, self.box, BOX, CORNER)
        rounded(ReverseContourPen(pen), BESIDE + LINE, bottom + LINE, self.box - 2 * LINE, BOX - 2 * LINE, CORNER - LINE)
        self.draw(pen, BESIDE + self.box / 2 - (self.left + self.right) / 2)


KEYS = [
    ("ctrl", Boxed("CTRL")),
    ("alt", Boxed("ALT")),
    ("super", Boxed(panes)),
    ("hyper", Boxed(spark)),
    ("macControl", mac_control),
    *[(name, character) for name, character in [
        ("macOption", "⌥"), ("shift", "⇧"), ("macCommand", "⌘"), ("enter", "↵"), ("escape", Word("ESC")),
        ("tab", "⇥"), ("space", "␣"), ("backspace", "⌫"), ("delete", "⌦"), ("capsLock", "⇪"),
        ("home", "↖"), ("end", "↘"), ("pageUp", "⇞"), ("pageDown", "⇟"), ("insert", "⎀"),
        ("up", "↑"), ("down", "↓"), ("left", "←"), ("right", "→"),
    ]],
    *[(f"pc{word.title()}", Boxed(word)) for word in ["TAB", "SPACE", "DEL", "CAPS", "HOME", "END", "PGUP", "PGDN", "INS", "ESC"]],
    *[(f"pc{name}", Boxed(character)) for name, character in [
        ("Shift", "⇧"), ("Enter", "↵"), ("Backspace", "⌫"), ("Up", "↑"), ("Down", "↓"), ("Left", "←"), ("Right", "→"),
    ]],
    *[(f"pcF{number}", Boxed(f"F{number}")) for number in range(1, 25)],
    # Every other key that types one ASCII character, in ASCII's order (a letter as its capital).
    *[(f"pc{ord(c):02X}", Boxed(c)) for c in map(chr, range(0x21, 0x7F)) if not c.islower()],
]

glyphs, metrics, characters = {}, {}, {}
empty = TTGlyphPen(None).glyph()
glyphs[".notdef"], metrics[".notdef"] = empty, (EM // 2, 0)
for index, (name, drawing) in enumerate(KEYS):
    target = TTGlyphPen(None)
    if callable(drawing):
        drawing(Cu2QuPen(target, max_err=EM / 1000, reverse_direction=False))
        if name == "macControl":
            x0, _, x1, _ = bounds(regular, "⌃")
            width = 2 * GAP + 1.4 * (x1 - x0)
        else:
            width = drawing.width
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
