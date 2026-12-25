# Embedded fonts

Every glyph the app draws comes from this directory (`include_bytes!` in
`crates/app/src/bin/sodamd/fonts.rs`); nothing is read from the system.
All files are under the SIL Open Font License 1.1; each family's license text
sits next to it as `OFL-*.txt`.

| File | Family and weights | Copyright line |
|---|---|---|
| `Inter-Regular.ttf`, `Inter-Bold.ttf` | Inter 400, 700 | 2020 The Inter Project Authors |
| `NotoSansSC-Regular.subset.ttf`, `NotoSansSC-Bold.subset.ttf` | Noto Sans SC Subset 400, 700 | 2014-2021 Adobe, Reserved Font Name 'Source' |
| `JetBrainsMono-Regular.ttf` | JetBrains Mono 400 | 2020 The JetBrains Mono Project Authors |
| `NotoEmoji-Regular.ttf` | Noto Emoji 400 | 2013 Google LLC |

Source: the static TTFs published on Google Fonts, taken from the npm
packages `@expo-google-fonts/{inter,noto-sans-sc,jetbrains-mono,noto-emoji}`
(tarballs verified against the registry's sha512 integrity).

## The Chinese subsets

The full Noto Sans SC faces weigh about 10 MB each. The shipped subsets carry
22874 code points instead of the full face: all 20902 GBK hanzi
(`U+4E00–U+9FA5`, covering Simplified names, Traditional Chinese and BMP kanji),
Hiragana/Katakana (`U+3040–U+30FF`, including `・`), the Latin and punctuation
ranges the UI draws, and every symbol the math renderer and the status bar emit.
That is ~7.4 MB per weight, and it is what the binary embeds.

| Path | Role |
|---|---|
| `gbk-subset.txt` | the covered character set, one `U+xxxx` range per line |
| `NotoSansSC-*.subset.ttf` | the shipped subsets, renamed to "Noto Sans SC Subset" |
| `upstream/NotoSansSC-*.ttf` | the unmodified upstream faces, kept for regeneration; **not embedded** |

Both the editor (`fonts.rs`) and the PDF export (`pdf_export.rs`) embed the
subsets, so the binary carries one character set and a PDF shows exactly what
the editor shows.

Regenerate and audit them with:

```sh
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/fonts/Subset-Fonts.ps1
```

The script installs fontTools into a scratch directory, writes the subsets and
then checks that every character the repository can draw is covered. The
character set itself is committed, so building and CI never need Python.

**Limit.** Hanzi outside the set render as a missing-glyph box — on screen and
in exported PDFs alike. The full faces stay in `upstream/`, so shipping them
instead is a one-line change in both `fonts.rs` and `pdf_export.rs`:

```rust
("Noto Sans SC", embedded!("upstream/NotoSansSC-Regular.ttf")),
```

## SHA-256

```
fbe825cbfc749317f57a1433d3905aa9d3f388732fd29b8e8a36f34845e3bc3e  Inter-Bold.ttf
a414b48aa577ef2c62ebb135341ddeef33ee26a4f5dc9f787f93c1aab08ebb50  Inter-Regular.ttf
b6b1ff4ddefe36d7f2a6174e1d001cab374e594519ee9049af028d577b64c5f5  JetBrainsMono-Regular.ttf
24aaa2a20c9c06ffe9bf04284bfd1f14376a329d10122f902abe2770817eb504  NotoEmoji-Regular.ttf
7d982a7285d9553440be2a10b18249b744800104c740f0e2ad88bba0208fe215  NotoSansSC-Bold.subset.ttf
232acb4ef2c65957dcbe63ed3367ecae281871a22240a22a59dc93e6d0342566  NotoSansSC-Regular.subset.ttf
9a38ae0ab28cd5a256f9ea8e00dedc688aac17f7915fcb000572990afa956b96  upstream/NotoSansSC-Bold.ttf
d45f67f0a7c0ca3f256950777ce6a61cc7ce5f9696d02900cbbaac25f8aa7d16  upstream/NotoSansSC-Regular.ttf
```

Last verified against the files in this directory (`sha256sum`): 2026-12-25.
