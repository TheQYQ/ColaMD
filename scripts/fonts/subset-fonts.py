#!/usr/bin/env python3
"""Build the shipped Noto Sans SC subsets from the upstream fonts.

Reads the committed character set (`assets/fonts/gb2312-subset.txt`), subsets
both upstream weights with fontTools, rewrites the name table so a subset is
never mistaken for the full font, and reports the result.

The upstream fonts stay in `assets/fonts/upstream/`; they are not embedded in
the binary, so dropping them from the tree would only make the subsets
irreproducible. Pointing `fonts.rs` back at them is the one-line way to ship
the full character set instead.

Requires fontTools (`pip install fonttools`); run it through
`scripts/fonts/Subset-Fonts.ps1`, which sets the interpreter up for you.
"""

from __future__ import annotations

import hashlib
import pathlib
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = pathlib.Path(__file__).resolve().parents[2]
FONT_DIR = ROOT / "assets" / "fonts"
CHARSET_FILE = FONT_DIR / "gb2312-subset.txt"

# Upstream weight -> (output file, subfamily, postscript name).
TARGETS = {
    "NotoSansSC-Regular.ttf": (
        "NotoSansSC-Regular.subset.ttf",
        "Regular",
        "NotoSansSCSubset-Regular",
    ),
    "NotoSansSC-Bold.ttf": (
        "NotoSansSC-Bold.subset.ttf",
        "Bold",
        "NotoSansSCSubset-Bold",
    ),
}

FAMILY = "Noto Sans SC Subset"

# Name records that must survive the rename: the licence and the copyright
# line are what make the OFL redistribution legal.
KEPT_NAME_IDS = [0, 1, 2, 3, 4, 5, 6, 13, 14, 16, 17]


def read_charset() -> set[int]:
    codepoints: set[int] = set()
    for raw in CHARSET_FILE.read_text(encoding="ascii").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        body = line.removeprefix("U+")
        if "-" in body:
            start, end = body.split("-", 1)
        else:
            start = end = body
        codepoints.update(range(int(start, 16), int(end, 16) + 1))
    return codepoints


def rename(font: TTFont, subfamily: str, postscript: str) -> None:
    """Rewrite the family names, keeping the licence records untouched."""
    name = font["name"]
    full_name = f"{FAMILY} {subfamily}" if subfamily != "Regular" else FAMILY
    for name_id, value in (
        (1, FAMILY),
        (2, subfamily),
        (3, f"{FAMILY} {subfamily}; subset"),
        (4, full_name),
        (6, postscript),
        (16, FAMILY),
        (17, subfamily),
    ):
        name.setName(value, name_id, 3, 1, 0x409)
        name.setName(value, name_id, 1, 0, 0)


def build_one(source: pathlib.Path, target: pathlib.Path, codepoints: set[int],
              subfamily: str, postscript: str) -> None:
    font = TTFont(source)
    options = subset.Options()
    options.layout_features = ["*"]
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.notdef_outline = True
    options.recommended_glyphs = True
    options.legacy_cmap = True
    options.drop_tables = []
    options.glyph_names = False

    subsetter = subset.Subsetter(options=options)
    subsetter.populate(unicodes=codepoints)
    subsetter.subset(font)

    rename(font, subfamily, postscript)
    font.save(target)
    font.close()


def main() -> int:
    codepoints = read_charset()
    upstream = FONT_DIR / "upstream"
    print(f"character set: {len(codepoints)} codepoints "
          f"({CHARSET_FILE.relative_to(ROOT)})")

    for name, (output, subfamily, postscript) in TARGETS.items():
        source = upstream / name
        if not source.is_file():
            print(f"missing upstream font: {source}", file=sys.stderr)
            return 1
        target = FONT_DIR / output
        build_one(source, target, codepoints, subfamily, postscript)
        digest = hashlib.sha256(target.read_bytes()).hexdigest()
        print(f"{output}: {target.stat().st_size:,} B  sha256={digest}")

    print("done")
    return 0


if __name__ == "__main__":
    sys.exit(main())
