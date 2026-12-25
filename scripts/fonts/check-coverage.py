#!/usr/bin/env python3
"""Audit every character the repository can draw against the shipped fonts.

The application embeds three font families: the two Noto Sans SC subsets
(`assets/fonts/NotoSansSC-*.subset.ttf`), the Inter and JetBrains Mono faces,
and Noto Emoji. A character renders as a missing-glyph box when none of them
carries it, so this script collects the code points the repository can put on
screen and checks them against the union of those fonts' character maps.

Exits with 1 when a character is uncovered, so it can gate a release.
"""

from __future__ import annotations

import pathlib
import sys

from fontTools.ttLib import TTFont

ROOT = pathlib.Path(__file__).resolve().parents[2]
FONT_DIR = ROOT / "assets" / "fonts"
CHARSET_FILE = FONT_DIR / "gb2312-subset.txt"

# The fonts that are embedded as they are; the Noto subsets are covered by the
# committed character set, the others by their own cmap.
PLAIN_FONTS = [
    FONT_DIR / "Inter-Regular.ttf",
    FONT_DIR / "Inter-Bold.ttf",
    FONT_DIR / "JetBrainsMono-Regular.ttf",
    FONT_DIR / "NotoEmoji-Regular.ttf",
]

# The files whose text the application can put on screen. Test fixtures are
# excluded: they are never drawn, and the GFM spec corpus deliberately holds
# characters no Chinese font is expected to carry.
SCAN_GLOBS = [
    ("crates/**/*.rs", ROOT),
    ("assets/themes/**/*.css", ROOT),
    ("docs/**/*.md", ROOT),
]
SCAN_FILES = ["README.md", "README.en.md", "AGENTS.md", "CHANGELOG.md"]


def read_charset() -> set[int]:
    codepoints: set[int] = set()
    for raw in CHARSET_FILE.read_text(encoding="ascii").splitlines():
        text = raw.strip()
        if not text or text.startswith("#"):
            continue
        body = text.removeprefix("U+")
        if "-" in body:
            start, end = body.split("-", 1)
        else:
            start = end = body
        codepoints.update(range(int(start, 16), int(end, 16) + 1))
    return codepoints


def font_cmap(path: pathlib.Path) -> set[int]:
    font = TTFont(path)
    codepoints: set[int] = set()
    for table in font["cmap"].tables:
        if table.isUnicode():
            codepoints.update(table.cmap)
    font.close()
    return codepoints


def scanned_files() -> list[pathlib.Path]:
    files: list[pathlib.Path] = []
    for pattern, base in SCAN_GLOBS:
        files.extend(sorted(base.glob(pattern)))
    files.extend(ROOT / name for name in SCAN_FILES)
    return files


def main() -> int:
    covered = read_charset()
    for path in PLAIN_FONTS:
        if not path.is_file():
            print(f"missing font: {path}", file=sys.stderr)
            return 1
        covered |= font_cmap(path)

    missing: dict[int, list[str]] = {}
    files = scanned_files()
    for path in files:
        relative = str(path.relative_to(ROOT))
        for char in path.read_text(encoding="utf-8"):
            codepoint = ord(char)
            if codepoint < 128 or codepoint in covered:
                continue
            missing.setdefault(codepoint, [])
            if relative not in missing[codepoint]:
                missing[codepoint].append(relative)

    print(f"scanned {len(files)} files, {len(covered)} code points covered")
    if not missing:
        print("coverage OK: every character the repository draws is in a shipped font")
        return 0

    print(f"{len(missing)} characters are not covered:")
    for codepoint in sorted(missing):
        print(f"  U+{codepoint:04X} {chr(codepoint)}  <- {', '.join(missing[codepoint])}")
    print()
    print("Add the code points to assets/fonts/gb2312-subset.txt and regenerate "
          "the subsets.")
    return 1


if __name__ == "__main__":
    sys.exit(main())
