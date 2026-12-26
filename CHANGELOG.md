# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.1] - 2026-12-26

### Added

- `docs/DOMAIN.md` domain-language and invariant reference (DDD-lite), wired
  into `docs/README.md` and both README files.
- Motion design tokens (`Motion::{fast, normal, slow}` in `sodamd_theme`) and
  `style::{blend, fade, fade_color, motion}` helpers; egui-driven
  hover/selected transitions on menus, tabs, tree/outline rows, palette rows,
  segmented buttons, icon buttons, window controls, the settings switch knob
  and code-copy feedback, with overlay fade-in using `motion.normal`.
- Per-process crash recovery snapshots (`recovery-<pid>-<ts>.snapshot`) with
  live-PID skipping so multiple windows never overwrite each other's backups.
- File-watcher wake callbacks and dirty-only scheduled repaints for idle
  autosave/backup timers.
- Bounded LRU eviction for the editor image texture cache (64 textures,
  128 MiB budget, 512 negative entries).
- `style::danger_button` styling for destructive delete confirmation actions.
- `Ctrl+Tab` / `Ctrl+Shift+Tab` tab cycling (`Command::NextTab` /
  `Command::PrevTab`), dropdown menu arrow-key navigation with `Enter`/`Space`
  activation (skipping disabled rows), and AccessKit `widget_info` metadata
  plus focus indicators across custom widgets (`MenuRow`, `toggle_switch`,
  `choice_button`, `document_tab` and close button, `tree_row`, `outline_row`,
  `palette_row`).
- Background worker threads (F16) keeping the UI thread responsive during
  folder-wide search (with cancellation and stale-generation dropping),
  unused-image asset scanning, PDF export/print rendering, and editor image
  decoding/downscaling, with paired EN/ZH status strings (`searching`,
  `exporting_pdf`, `scanning_assets`).
- Editor context menu (cut, copy, paste, select all, Insert and Format
  submenus, table row/column and alignment actions), a tab context menu
  (Close Others, Close Saved, Copy Path), and drag-to-reorder document tabs.
- A floating format strip above a non-empty selection (bold, italic,
  strikethrough, inline code, inline math, link), hidden while an IME
  composition is active.
- A `/` slash quick-insert popup at the start of a line for headings, lists,
  task lists, blockquotes, code blocks, math blocks, tables, horizontal rules
  and images; it stays inactive inside fenced code and YAML front matter.
- Code-block controls: a clickable language chip that rewrites the fence
  language and a hover-revealed Copy button; a table toolbar for adding and
  deleting rows and columns and setting column alignment.
- An interactive status bar: click the line-ending badge to switch LF/CRLF and
  the zoom badge to reset the zoom to 100%.
- Link tooltips showing the destination on hover, an outline that follows the
  viewport once the caret leaves it, and scrolling past the end of the page.
- GFM alert blockquotes (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`,
  `[!CAUTION]`) drawn as alert bands, and YAML front matter drawn as a
  metadata card with highlighted keys and values.
- Smart selection wrapping: typing `` ` ``, `*`, `~`, `$`, `"`, `[` or `(`
  around a non-empty selection wraps it, and pasting a web URL over a
  single-line selection turns it into a link.
- Native window behavior on Windows: resize borders, an Aero Snap caption and
  a DWM drop shadow for the borderless window, through a Win32 non-client
  subclass in `chrome.rs`.
- The Windows installer removes the legacy `ColaMD.exe`, its shortcuts and the
  `ColaMD.Markdown` file-association entries when upgrading.

### Changed

- Disabled unused default features of `pulldown-cmark` and `syntect`, dropping
  7 unused crates from `Cargo.lock` and removing `RUSTSEC-2024-0320`.
- Bumped `softprops/action-gh-release` from v2 to v3 in `release.yml`.
- Updated `docs/HANDOFF.md` to match the 581-test baseline, release binary
  size/checksum (`17,524,224 B`), and current `v0.4.0` tag status.
- Extracted 25 stateless egui widget helpers and 2 helper structs (`Chip`,
  `TextInputOptions`) from `crates/app/src/bin/sodamd/main.rs` into
  `crates/app/src/bin/sodamd/widgets.rs` (`main.rs`: 7,131 → 6,105 lines;
  no behavior change).
- Expanded embedded Noto Sans SC font subsets from GB2312 (6,763 hanzi,
  8,549 code points) to full GBK (`U+4E00–U+9FA5`, 20,902 hanzi, 22,874 code
  points including Hiragana/Katakana `U+3040–U+30FF` and `・`), eliminating
  missing-glyph boxes for non-GB2312 Simplified names and Traditional Chinese
  in both the editor and exported PDFs (`assets/fonts/gbk-subset.txt`,
  release binary `17,524,224 → 28,074,496 B`, `+10.06 MiB`).
- Blank lines holding the caret use a compact line height (`font_size × 1.25`)
  instead of the full body line height.
- The IME composition guard covers Microsoft Pinyin sequences (arrow-key
  candidate selection with Enter commit, Escape on an empty preedit, and
  continuous whole-sentence commits).
- Synchronized the documentation with the code as of `4067a4f`: the command
  palette size (75 commands), the CI line-coverage threshold (76%), the
  trilingual installer wizard, the 608-test baseline, and where undo/redo
  lives.

### Fixed

- **Segmented view and tables**: table-toolbar actions keep focus on the
  resulting cell; Select All targets one widget; task checkboxes toggle in
  table-bearing documents; `Jump::Line` onto a table row lands on its first
  cell; code-fence language rewrites adjust the caret; code-block control ids
  are scoped per tab/segment; edit-frame overlays no longer draw at stale byte
  offsets; cells report selection/caret rects, find highlights, focus dimming
  and typewriter scrolling; segmented documents get a document-level delta
  undo/redo stack shared by Ctrl+Z/Y and the Edit menu.
- **Outline and table model**: headings inside blockquotes and lists are
  collected (ATX) and container fences/HTML hide headings; list-item table
  headers keep their marker outside cells and deleting the first column keeps
  the marker and a valid one-column table; `tables()` rejects heading headers
  and light headers interrupting a paragraph and requires indented delimiting
  for list-item tables.
- **Tab/prompt state**: "Don't save" no longer clears dirty early (cancelled
  or failed delete/quit/reload flows keep edits protected); Close Others asks
  about every dirty tab; a window close request supersedes an open prompt;
  restoring recovery into an already-open tab resets editor state; new tabs
  receive the watcher wake callback; pending jumps are tab-scoped and failed
  folder-search opens do not hijack the active tab; switching language
  refreshes the untitled window title; source-mode round trips drop stale
  segmented pending selections; a failed conflict reload keeps the conflict
  pending and shows the error first.
- **Conflict and encoding**: the conflict dialog now requires an explicit
  Reload / Keep mine choice (Escape and the title-bar close button are
  ignored); saving in place into a legacy encoding that cannot represent every
  character is refused with a localized error (`encoding_unmappable`) instead
  of silently writing `&#NNNN;` references, and Save As converts that copy to
  UTF-8 so the characters survive.
- **File targets and history**: Save As targeting a path another tab already
  has open is refused with a localized error (`already_open`) instead of
  creating two tabs for one path; renaming a file or folder relocates the
  version history of open tabs to the new path (`VersionHistory::relocate`).
- **Segmented view rendering caches**: document shape (`tables`, segments and
  virtual items) is cached per tab revision; image positions and measured TeX
  formulas are cached per revision/font/theme for both whole pages and visible
  segments; find-match bands use a linear byte→char cursor and segment/cell
  lookups bisect or operate on the local slice; cell links reuse the cached
  document link list; all caches are cleared by `editor::clear_state`.
- **Audit fixes (batch 4, segmented view)**:
  - Tab in the last cell of a table no longer appends a row on a read-only
    page; find jumps in table-bearing documents keep the keyboard in the
    find field and mark the current match in its segment; entering or
    leaving the segmented view carries the caret and focus into the widget
    that takes over (a table document can be typed in right after opening,
    source mode keeps the caret) and no longer restores the stale
    pre-invalidate grid state.
- **Audit fixes (batches 1–3)**:
  - Deleting a folder asks about every unsaved tab under it, not just the
    first; restoring a recovery buffer whose file cannot be opened keeps the
    text as a new document instead of writing it into the active tab; a
    failing autosave reports once per edit instead of re-opening the error
    dialog every two seconds; the outline sidebar no longer swallows pending
    jumps from the find bar, folder search or undo/redo.
  - Print falls back to opening the PDF with the default viewer when the
    system has no `print` verb for PDFs (Edge and Chrome register none).
  - Inserting a row below a table header puts it under the delimiter row;
    toggling a list recognises any numbering, bullet character, task box or
    nesting and converts other list kinds in place; task status only flips a
    checkbox that opens a list item; heading commands rewrite setext headings
    cleanly; image targets are read after a nested alt closes.
  - The standalone HTML export sanitizer ends tags outside quoted attribute
    values and decodes character references before checking script schemes;
    `atomic_write` leaves a taken temp name alone and retries the next
    counter; outline titles keep a literal `<!--` inside code spans; the
    context menu's Table submenu uses the shared table check; the window
    title refreshes after a file rename.
- **Data safety**: UTF-16LE/BE save corruption (`encode_text`), delete
  confirmation ordering after unsaved-changes prompt, `Pending` tab keying by
  id, modal shortcut blocking, Windows `GetWindowLongW` return type, hardened
  `atomic_write`, `JumpTop`/`JumpBottom` inversion, `move_lines` trailing
  newline loss, tree-name path traversal rejection, folder rename/delete
  watcher disarming and prefix remapping, multi-conflict queueing, corrupt
  preferences clamping, empty interior table cells (`||`), `VirtualScroll`
  12-frame cap, CommonMark `closing_fence` matching, and saturating ordered
  list start rendering.
- **Security**: blocked UNC/network paths, symlinks, spoofed image magic bytes,
  oversized files/decompression bombs, and unsafe PDF link schemes; added CSP
  and XSS sanitization to standalone HTML document exports while keeping GFM
  fragment output unchanged; validated image import extension/size before read
  and rejected symlinked `.assets` directories.
- **Performance & memory**: iterative linear `outline::strip_links`, incremental
  `ByteCursor` and merged code-block spans in `decorations`, cached markdown
  links and layouter span reuse, closed-tab/epoch egui memory cleanup, cached
  Edit-menu undo/redo availability, linear HTML export text buffering and
  autolink skip, linear table cell `decode()`, and cached tab char counts and
  find matches.
- **UI & theme**: fixed `adjust_brightness` and `rgb()`/`#RRGGBBAA` theme
  parsing, shortcut sheet `"Export PDF"` row, high-DPI scrollable settings
  dialog, folder search unsearched empty state, command palette arrow-key
  scrolling, and menu label truncation before shortcuts.
- Ctrl+wheel zoom advances in discrete 10% steps read from the raw events,
  instead of dozens of fractional zoom calls per notch through egui's
  multi-frame wheel smoothing.
- Inline-code pills no longer overlap neighbouring pills or adjacent lines.
- Empty fenced code blocks and blocks with trailing blank lines stay one
  contiguous band; a code block inserted with an empty selection is isolated
  from neighbouring blocks by blank lines, and a code-block band no longer
  bleeds over the list item that follows it.
- Linux builds: `HitZone` and `hit_test_zone` in `chrome.rs` are gated with
  `#[cfg(any(windows, test))]`, so `Clippy (ubuntu-latest)` no longer fails
  on dead code under `-D warnings`.
- The quarantine rollback test asserts that nothing stays quarantined instead
  of requiring the best-effort directory cleanup to succeed; it failed
  intermittently on Windows.

## [0.4.0] - 2026-12-24

### Changed

- Rebranded the project from ColaMD to **SodaMD**: renamed workspace crates to
  `sodamd-{app,config,document,fs,markdown,theme}`, binary to `sodamd` /
  `SodaMD.exe`, default config directory to `%APPDATA%\sodamd` /
  `~/.config/sodamd` (`SODAMD_CONFIG_DIR`), asset quarantine folder to
  `.sodamd-trash`, recovery snapshot magic to `SDMDREC1`, Windows installer to
  `SodaMD-0.4.0-setup.exe`, and active documentation/workflows.
- Switched default Light/Dark brand accent tokens from cola-red to a fresh
  ice-blue palette (`#1E78D6` light / `#5BA4F5` dark) meeting WCAG AA
  contrast guards, and replaced the app icon, `.md` file association icon, and
  in-app `brand_mark` with an original SodaMD geometric `S` and bubbles mark.
- Redesigned the app chrome and Markdown typography: refined centralized design
  tokens, top menu bar, rounded pill tabs with short centered brand indicator,
  segmented `Files / Outline` sidebar toggle, empty-folder state, blended
  status bar, heading/paragraph/blockquote/code-block/table styling, and
  unified 1.5px linear in-app vector icons.
- The README is split into `README.md` (Simplified Chinese) and
  `README.en.md` (English), with clickable language links at the top of each
  file instead of an appended English section and default-language label.

### Added

- Unreferenced image cleanup moves orphaned attachments into
  `<document>.assets/.sodamd-trash/quarantine-…/` with rollback protection
  instead of deleting them directly, scanning workspace, document directory,
  and open tabs (including unsaved pathless buffers).

### Fixed

- Blurred table segments now restore image and math previews instead of
  keeping stale `TextEdit` source view when focus leaves the editor.
- New documents keep the tab strip and paper page in one column: tabs start at
  the page's left edge, and the page meets the strip flush with square top
  corners instead of leaving an offset rounded corner and grey gap.

## [0.3.1] - 2026-12-23

### Fixed

- The Windows installer now always shows the destination page, including on
  upgrades, so the installation folder can be chosen.
- The Windows installer follows the current Windows display language with
  English, Simplified Chinese and Traditional Chinese wizard text; the
  Markdown file-association task is localized as well.

## [0.3.0] - 2026-12-22

### Changed

- Documentation refresh: the README is now bilingual with Chinese as the
  default language, and the project, contributing, handoff, plan and font
  documents were reviewed and updated; the current test baseline is 452.
- The Markdown document icon is now a brand-red sheet with a folded corner,
  soft shadow and a bold white M↓ glyph that stays legible down to 16 px.
- The sidebar's Files/Outline switch is a full-width tab bar: larger labels,
  no gaps, and an underline spanning the active tab's half of the sidebar.
- Dropdown menus draw compact full-width rows with a marker gutter,
  right-aligned shortcuts and a scrolling body, so every entry lines up and
  long menus stay reachable.
- The default shell uses graphite-neutral surfaces, quieter tabs and controls,
  and updated radii and spacing.
- Markdown parsing and syntax highlighting are cached by document revision
  instead of being rerun for every frame and layouter invocation.
- The project's own license is MITNC-1.0 (`LicenseRef-MITNC-1.0`); earlier MIT
  grants and third-party dependency/font licenses are unchanged.
- The egui shell is now the product: the iced shell, the `colamd-editor` crate
  and the remaining `iced` dependency were removed, and the binary is
  `colamd` (`crates/app/src/bin/colamd/`).

### Added

- Stronger CI/CD: `--locked` CI with release-mode tests, rustdoc warnings,
  MSRV 1.98, unused-dependency and workflow linting, line coverage threshold
  (75%), daily RustSec / cargo-deny audits, Dependabot, and a gated release
  workflow that verifies tags and publishes `SHA256SUMS.txt`.
- Read-only mode: the page still allows selecting and copying text, but
  refuses edits, formatting commands and find-and-replace.
- New Tab (Ctrl+T) and New Window entries: a new tab in the current window, or
  a second editor window with its own state.
- Menus gained the remaining Typora-style entries: Save All, Reload from Disk,
  Open File Location, Delete Line, Jump to Top/Bottom, Task Status, inline math,
  superscript/subscript, and a Status Bar toggle in the View menu.
- Paragraph, Format and Edit menus follow Typora's grouping: heading level
  up/down, task lists, math blocks, horizontal rules, tables of contents,
  underlines, comments, and moving the caret's lines with Alt+Up/Down.
- The active document tab sits flush on the editor with an accent edge.
- Math rendering in the editor: inline `$…$`, single-line `$$…$$` and standalone
  multi-line display blocks are drawn over their hidden source with a TeX subset
  (Greek letters and common symbols, superscripts and subscripts, fractions,
  square roots, `\text`, matrices, `cases`, `aligned`/`gathered`/`split`,
  `\newcommand`/`\renewcommand`/`\def` macros, binomials, accents and font
  commands), and the caret's line shows the source again for editing.
  Inline and single-line display math also render inside table cells; display
  blocks with row breaks still lay out as one centered formula.
- Wrapped list, task and blockquote items keep a hanging indent aligned with the
  item text. Enter continues those blocks (including nested and ordered markers)
  and exits empty items, including ordered items after multi-line items or table
  rows; malformed or non-table pipe lines (headings, fences, lists, HTML-starting
  headers) are not mistaken for tables. Ctrl+Click opens links, including in table cells.
- Hanging-indent continuation rows wrap within the width left beside their
  indent, so narrow windows no longer clip their right edge.
- IME composition keeps Enter, Tab, Escape and arrow keys for candidate
  selection and commit before the editor, command palette or rename dialog
  handles them.
- The Edit menu offers Undo/Redo across whole documents and table cells. The
  command palette now lists 72 commands including heading levels 1–6 and
  paragraph/format/edit commands, Ctrl+Shift+M inserts a math block, zoom is
  remembered, and cutting can be undone.
- The Format menu and command palette can insert an image from disk as Markdown
  with a document-relative path.
- The HTML exporter autolinks GFM literals (`www.`, URLs, emails) and applies
  the tagfilter to inline HTML; GFM HTML conformance is 664/672 (98.81%).
  Image/link scanning now also handles angle-bracket destinations and soft breaks.
- Separate application and Markdown document icons, plus an optional per-user
  `.md` / `.markdown` association in the Windows installer.
- The markdown parser enables the GFM extensions (tables, strikethrough, task
  lists, GFM autolinks); tables are kept in the block model as canonical
  pipe-table markdown.

### Fixed

- Segmented editing relayouts with fresh spans after text changes, avoiding a
  crash when the stale spans no longer matched the edited text.
- Enter continuation and table detection distinguish inline HTML table headers
  (`<b>a</b> | b`) from HTML blocks, comments, declarations and raw-text blocks,
  and handle indented delimiters and tables inside list items.
- File watching reports external atomic replacements and deletions; atomic writes
  use unique temporary names, clean up failed writes, and case-only renames are
  allowed on case-insensitive filesystems.
- The outline handles multi-line setext headings, tables, HTML blocks, footnotes
  and quote/code boundaries correctly, and no longer mistakes ATX headings,
  fenced code, HTML blocks or mismatched table headers for table rows;
  preferences tolerate a UTF-8 BOM and empty environment directories; version
  history cleans up failed index writes.
- Test shells no longer load the real crash-recovery directory, keeping Enter/Tab
  regression tests independent of leftover recovery files.
- Inline end tags (emphasis, links, strikethrough) no longer end the block that
  contains them, which used to drop the rest of the paragraph.

## [0.2.0] - 2026-12-20

The first release of the pure-Rust rewrite (the previous 0.1.x releases were the
Electron implementation).

### Added

- Windows installer (`packaging/windows/ColaMD.iss`, Inno Setup 6) and a
  `Release` workflow that builds it: pushing a `v*` tag publishes a GitHub
  Release with the installer, a manual run uploads it as an artifact.
- GitHub Actions CI running the four quality gates (fmt, clippy, test, build)
  on Windows and Linux.
- `LICENSE`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`,
  `CHANGELOG.md`, and `.editorconfig` at the repository root.
- Table columns are laid out from real column geometry, so the column rules no
  longer depend on the gaps between glyph boxes.

### Changed

- Restructured the repository to an enterprise-style open-source layout: the
  Rust workspace now lives at the repository root (previously `colamd-rs/`),
  handoff documents moved to `docs/`, and contribution templates were added
  under `.github/`.
- The find bar uses the shared overlay header (title row with the accent tick
  and a close button).
