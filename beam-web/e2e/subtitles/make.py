# /// script
# requires-python = ">=3.12"
# dependencies = ["fonttools==4.60.1"]
# ///
"""Writes the subtitles `matroska.e2e.ts` has drawn, beside this file.

They are committed, and this is how they were made:

    uv run beam-web/e2e/subtitles/make.py

It needs an `ffmpeg` with libass on PATH, which renders the two reference
pictures. The font holds two glyphs of our own, a square and a half square, so
that text set in any other font than the attached one looks nothing like the
reference.
"""

import struct
import subprocess
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

HERE = Path(__file__).parent
WIDTH, HEIGHT = 640, 360


def font(path: Path) -> None:
    def box(top: int):
        pen = TTGlyphPen(None)
        pen.moveTo((50, 0))
        for point in ((50, top), (950, top), (950, 0)):
            pen.lineTo(point)
        pen.closePath()
        return pen.glyph()

    glyphs = {
        ".notdef": box(100),
        "space": TTGlyphPen(None).glyph(),
        "A": box(900),
        "B": box(450),
    }
    names = {"familyName": "Beam Blocks", "styleName": "Regular"}
    builder = FontBuilder(1000, isTTF=True)
    builder.updateHead(created=0, modified=0)
    builder.font.recalcTimestamp = False
    builder.setupGlyphOrder(list(glyphs))
    builder.setupCharacterMap({32: "space", 65: "A", 66: "B"})
    builder.setupGlyf(glyphs)
    builder.setupHorizontalMetrics({name: (1000, 50) for name in glyphs})
    builder.setupHorizontalHeader(ascent=900, descent=-100)
    builder.setupNameTable(
        names | {"fullName": "Beam Blocks", "psName": "BeamBlocks-Regular"}
    )
    builder.setupOS2(sTypoAscender=900, usWinAscent=900, usWinDescent=100)
    builder.setupPost()
    builder.save(path)


HEADER = f"""[Script Info]
ScriptType: v4.00+
PlayResX: {WIDTH}
PlayResY: {HEIGHT}
WrapStyle: 2
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Sign,Beam Blocks,48,&H0000FFFF,&H000000FF,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,1,4,0,7,20,20,20,1
Style: Line,Beam Blocks,40,&H00FFFFFF,&H000000FF,&H000000FF,&H00000000,0,0,0,0,100,100,0,0,1,3,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


def events(*lines: tuple[int, int, str, str]) -> str:
    return "".join(
        f"Dialogue: {layer},0:00:{start:02}.00,0:00:{end:02}.00,{style},,0,0,0,,{text}\n"
        for layer, (start, end, style, text) in enumerate(lines)
    )


STYLED = HEADER + events(
    (0, 30, "Sign", r"{\pos(60,40)}ABA"),
    (0, 30, "Sign", r"{\an5\pos(480,120)\frz30\c&H00FF00&}AB"),
    (0, 30, "Line", "ABBA AB"),
    (30, 60, "Line", "A"),
)

# Text as large, as blurred and as often repeated as a file can ask for.
HOSTILE = HEADER + events(
    *(
        (0, 30, "Sign", rf"{{\fs9999\blur100\bord500\frx{n}\t(\fry3600)}}" + "AB" * 200)
        for n in range(100)
    ),
    (0, 30, "Sign", r"{\p1}" + "m 0 0 l 9999999 9999999 -9999999 5 " * 2000),
)


def segment(time: float, kind: int, body: bytes) -> bytes:
    return b"PG" + struct.pack(">IIBH", int(time * 90_000), 0, kind, len(body)) + body


def composition(number: int, objects: list[tuple[int, int, int]]) -> bytes:
    state = 0x80 if objects else 0
    head = struct.pack(
        ">HHBHBBBB", WIDTH, HEIGHT, 0x10, number, state, 0, 0, len(objects)
    )
    return head + b"".join(struct.pack(">HBBHH", id, 0, 0, x, y) for id, x, y in objects)


def windows(boxes: list[tuple[int, int, int, int]]) -> bytes:
    return bytes([len(boxes)]) + b"".join(
        struct.pack(">BHHHH", 0, *box) for box in boxes
    )


PALETTE = bytes([0, 0]) + bytes(
    # Entry, luma, red and blue difference, opacity: white, then red and blue
    # at half strength.
    [1, 235, 128, 128, 255, 2, 81, 240, 90, 255, 3, 41, 110, 240, 128]
)


def picture(id: int, rows: list[list[tuple[int, int]]], height: int) -> bytes:
    """Rows of (colour, length), each length under 64, repeated to `height`."""

    def run(colour: int, length: int) -> bytes:
        return bytes([0, 0x80 | length, colour] if colour else [0, length])

    width = sum(length for _, length in rows[0])
    line = [b"".join(run(*it) for it in row) + b"\0\0" for row in rows]
    data = b"".join(line[y * len(line) // height] for y in range(height))
    return (
        struct.pack(">HBB", id, 0, 0xC0)
        + (len(data) + 4).to_bytes(3)
        + struct.pack(">HH", width, height)
        + data
    )


def shown(time: float, number: int, x: int, y: int, objects: bytes) -> bytes:
    return b"".join(
        [
            segment(time, 0x16, composition(number, [(1, x, y)])),
            segment(time, 0x17, windows([(x, y, 180, 60)])),
            segment(time, 0x14, PALETTE),
            segment(time, 0x15, objects),
            segment(time, 0x80, b""),
        ]
    )


def cleared(time: float, number: int) -> bytes:
    return b"".join(
        [
            segment(time, 0x16, composition(number, [])),
            segment(time, 0x17, windows([(0, 0, 0, 0)])),
            segment(time, 0x80, b""),
        ]
    )


FLAG = picture(
    1,
    [
        [(1, 60), (2, 60), (3, 60)],
        [(3, 60), (0, 60), (1, 60)],
        [(2, 60), (1, 60), (0, 60)],
    ],
    60,
)
PICTURES = b"".join(
    [
        shown(0, 0, 230, 270, FLAG),
        cleared(20, 1),
        shown(30, 2, 20, 20, FLAG),
        cleared(55, 3),
    ]
)
# One whose size is beyond reason, one cut short and one of noise, then a good one.
NOISE = bytes((n * 73 + n // 7) & 255 for n in range(4000))
DAMAGED = b"".join(
    [
        shown(0, 0, 230, 270, FLAG[:7] + b"\xff\xff\xff\xff" + FLAG[11:]),
        shown(4, 1, 230, 270, FLAG[:200]),
        shown(8, 2, 65_000, 65_000, FLAG[:11] + NOISE),
        shown(30, 3, 20, 20, FLAG),
        cleared(55, 4),
    ]
)


def reference(name: str, *filters: str) -> None:
    black = f"color=black:size={WIDTH}x{HEIGHT}:rate=1:duration=6,format=rgb24"
    command = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi"]
    subprocess.run(
        [*command, "-i", black, *filters, "-ss", "5", "-frames:v", "1", name],
        cwd=HERE,
        check=True,
    )


font(HERE / "blocks.ttf")
(HERE / "styled.ass").write_text(STYLED)
(HERE / "hostile.ass").write_text(HOSTILE)
(HERE / "pictures.sup").write_bytes(PICTURES)
(HERE / "damaged.sup").write_bytes(DAMAGED)
reference("styled.png", "-vf", "ass=styled.ass:fontsdir=.")
reference(
    "pictures.png", "-i", "pictures.sup", "-filter_complex", "[0:v][1:s]overlay"
)
