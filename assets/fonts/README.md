# Embedded fonts

Every glyph the app draws comes from this directory (`include_bytes!` in
`crates/app/src/bin/sodamd/fonts.rs`); nothing is read from the system.
All files are unmodified upstream TTFs under the SIL Open Font License 1.1;
each family's license text sits next to it as `OFL-*.txt`.

| File | Family and weights | Copyright line |
|---|---|---|
| `Inter-Regular.ttf`, `Inter-Bold.ttf` | Inter 400, 700 | 2020 The Inter Project Authors |
| `NotoSansSC-Regular.ttf`, `NotoSansSC-Bold.ttf` | Noto Sans SC 400, 700 | 2014-2021 Adobe, Reserved Font Name 'Source' |
| `JetBrainsMono-Regular.ttf` | JetBrains Mono 400 | 2020 The JetBrains Mono Project Authors |
| `NotoEmoji-Regular.ttf` | Noto Emoji 400 | 2013 Google LLC |

Source: the static TTFs published on Google Fonts, taken from the npm
packages `@expo-google-fonts/{inter,noto-sans-sc,jetbrains-mono,noto-emoji}`
(tarballs verified against the registry's sha512 integrity).

SHA-256:

```
fbe825cbfc749317f57a1433d3905aa9d3f388732fd29b8e8a36f34845e3bc3e  Inter-Bold.ttf
a414b48aa577ef2c62ebb135341ddeef33ee26a4f5dc9f787f93c1aab08ebb50  Inter-Regular.ttf
b6b1ff4ddefe36d7f2a6174e1d001cab374e594519ee9049af028d577b64c5f5  JetBrainsMono-Regular.ttf
24aaa2a20c9c06ffe9bf04284bfd1f14376a329d10122f902abe2770817eb504  NotoEmoji-Regular.ttf
9a38ae0ab28cd5a256f9ea8e00dedc688aac17f7915fcb000572990afa956b96  NotoSansSC-Bold.ttf
d45f67f0a7c0ca3f256950777ce6a61cc7ce5f9696d02900cbbaac25f8aa7d16  NotoSansSC-Regular.ttf
```

Last verified against the six files in this directory (`sha256sum`): 2026-12-22.
