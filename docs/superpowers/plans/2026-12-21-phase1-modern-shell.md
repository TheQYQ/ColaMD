# Phase 1 Modern Shell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the dated warm chrome with a graphite/cola identity, remove repeated full-document parsing, and distinguish Markdown document icons from the application icon.

**Architecture:** Keep `Tokens` as the single visual source. Add a per-tab revision incremented by `Tab::edited()` and cache semantic/highlighted spans in egui temporary memory. Generate application and document icons separately; leave file opening and undo semantics unchanged.

**Tech Stack:** Rust 2024, egui/eframe 0.29, `colamd-theme`, Pillow only as an out-of-tree asset-generation tool.

**Overall roadmap:** Phase 1 this plan; Phase 2 table block editing; Phase 3 GFM HTML; Phase 4 print/PDF; Phase 5 MITNC metadata. Each later phase gets its own detailed plan after the preceding phase is verified.

**Design:** `docs/superpowers/specs/2026-12-21-modern-editor-suite-design.md`

---

### Task 1: Graphite and cola design tokens

**Files:**
- Modify: `crates/theme/src/lib.rs:433-531`
- Modify: `crates/theme/src/lib.rs:917-967`
- Test: `crates/theme/src/lib.rs`

- [ ] **Step 1: Replace the default palettes**

Set the Light neutral values to:

```rust
bg: 0xFFFFFF
surface: 0xF7F7F8
surface_alt: 0xEFEFF1
overlay: 0xFFFFFF
canvas: 0xECEDEF
border: 0xE3E4E6
border_strong: 0xCCCCCC
divider: 0xE3E4E6
focus_ring: 0x6F6F6F
text: 0x202124
text_secondary: 0x5F6368
text_tertiary: 0x707070
text_disabled: 0xA0A0A0
code_bg: 0xF3F4F5
inline_code_bg: 0xE9EAEB
table_header: 0xF6F7F8
shadow: alpha 0x202124, 28
```

Set the Dark neutral values to:

```rust
bg: 0x1B1C1E
surface: 0x141516
surface_alt: 0x242628
overlay: 0x26282A
canvas: 0x0D0E0F
border: 0x3A3D40
border_strong: 0x4B4F53
divider: 0x303336
focus_ring: 0xA8AAAC
text: 0xECEEF0
text_secondary: 0xB6BABD
text_tertiary: 0x9DA2A6
text_disabled: 0x666B70
code_bg: 0x202224
inline_code_bg: 0x2C2F32
table_header: 0x242628
shadow: alpha 0x000000, 150
```

Keep the existing accent family initially. Do not alter generated third-party theme presets in this task.

- [ ] **Step 2: Update the neutral-hue guard to the approved direction**

Rename `only_the_accent_hue_is_used` to `only_neutral_and_accent_hues_are_used`. Keep the accent-hue assertion. Replace the requirement that neutrals be warm-hued with:

```rust
assert!(
    saturation(color) <= 0.08,
    "{}: {color:?} is not a graphite neutral",
    tokens.name
);
```

Keep all contrast, layered-highlight, surface-appearance, and typography assertions. Run:

```powershell
cargo test -p colamd-theme
```

Expected: all tests pass. If a contrast assertion fails, adjust only the offending text or border token within the approved neutral palette and rerun; do not lower the contrast thresholds.

- [ ] **Step 3: Format and commit**

```powershell
cargo fmt --all
git add crates/theme/src/lib.rs
git commit -m "style(theme): use graphite neutral surfaces"
```

### Task 2: Modern tab and control hierarchy

**Files:**
- Modify: `crates/theme/src/lib.rs:615-677`
- Modify: `crates/app/src/bin/colamd/main.rs:1802-1861`
- Modify: `crates/app/src/bin/colamd/main.rs:4256-4369`
- Modify: `crates/app/src/bin/colamd/style.rs:117-213`

- [ ] **Step 1: Tighten shell metrics**

Use `tab_height: 40.0`, `content_pad_top: 48.0`, `content_pad_bottom: 96.0`, `radius_small: 7.0`, `radius_medium: 10.0`, and `radius_large: 14.0`. Keep the 4-point spacing scale and minimum interactive size.

- [ ] **Step 2: Replace the active-tab underline with a contained selected surface**

In `document_tab`, allocate a rounded rect inside the full tab rect with vertical inset `space_xs` and horizontal inset `space_xs`. Paint:

```rust
let tab_rect = rect.shrink2(egui::vec2(control.space_xs, control.space_xs));
let fill = if selected {
    colors.bg
} else if response.hovered() {
    colors.surface_alt
} else {
    colors.surface
};
painter.rect_filled(
    tab_rect,
    egui::Rounding::same(control.radius_small),
    style::color(fill),
);
```

Use left padding `space_md`, reserve a 24 px close hit area, and remove the selected underline block. The close button remains vertically centered in `tab_rect`. Preserve middle-click close, dirty dot, elision, stable response IDs, and scrolling the active tab into view.

- [ ] **Step 3: Make controls quieter**

In `style.rs`, use no border for inactive inputs/buttons, `border` only for hover/focus, and `surface_alt` for inactive weak fills. Keep primary, secondary, and ghost button behavior and all contrast guarantees. Run:

```powershell
cargo check -p colamd-app --bin colamd
```

Expected: exit 0 with no warnings.

- [ ] **Step 4: Commit**

```powershell
cargo fmt --all
git add crates/theme/src/lib.rs crates/app/src/bin/colamd/main.rs crates/app/src/bin/colamd/style.rs
git commit -m "style(app): simplify tabs and control hierarchy"
```

### Task 3: Revision-keyed Markdown span cache

**Files:**
- Modify: `crates/app/src/bin/colamd/tabs.rs:14-124`
- Modify: `crates/app/src/bin/colamd/editor/view.rs:159-276`
- Test: `crates/app/src/bin/colamd/tabs.rs` and `editor/view.rs`

- [ ] **Step 1: Add a failing revision test**

Add to `tabs.rs` tests:

```rust
#[test]
fn editing_advances_the_document_revision() {
    let mut tab = Tab::new(1);
    let initial = tab.revision;
    tab.text.push_str("changed\n");
    tab.edited();
    assert!(tab.revision > initial);
    let changed = tab.revision;
    tab.edited();
    assert!(tab.revision > changed);
}
```

Run `cargo test -p colamd-app --bin colamd editing_advances_the_document_revision`; expected compilation failure because `revision` does not exist.

- [ ] **Step 2: Implement the revision**

Add `pub revision: u64` to `Tab`, initialize it to `0`, and increment it in `edited()` before `refresh()`. Do not increment in `refresh()` itself: opening and explicit recomputation without a text mutation must not invalidate layout data.

- [ ] **Step 3: Cache highlighted semantic spans**

In `view.rs` define:

```rust
#[derive(Clone)]
struct CachedSpans {
    revision: u64,
    source_mode: bool,
    spans: Arc<Vec<markdown::Span>>,
}

fn document_spans(
    ctx: &egui::Context,
    id: egui::Id,
    tab: &Tab,
    source_mode: bool,
) -> Arc<Vec<markdown::Span>> {
    let cache_id = id.with("markdown-spans");
    let cached = ctx.data(|data| data.get_temp::<CachedSpans>(cache_id));
    if let Some(cached) = cached
        && cached.revision == tab.revision
        && cached.source_mode == source_mode
    {
        return cached.spans;
    }
    let spans = if source_mode {
        Vec::new()
    } else {
        syntax::highlight(&tab.text, markdown::spans(&tab.text))
    };
    let spans = Arc::new(spans);
    ctx.data_mut(|data| {
        data.insert_temp(
            cache_id,
            CachedSpans {
                revision: tab.revision,
                source_mode,
                spans: spans.clone(),
            },
        );
    });
    spans
}
```

At the start of `text_view`, after obtaining `id`, call:

```rust
let spans = document_spans(ui.ctx(), id, tab, page.source);
```

Pass `spans.as_slice()` to `pictures`, layout, task-click lookup and decoration code. In the layouter closure clone the `Arc` before the closure and use its slice instead of calling `markdown::spans` or `syntax::highlight` again:

```rust
let layouter_spans = spans.clone();
let mut layouter = move |ui: &Ui, text: &str, width: f32| -> Arc<Galley> {
    let spans = layouter_spans.as_slice();
    let mut job = layout::job_revealing(
        text, spans, tokens, font_size, width, &reveal,
    );
    // Keep the existing align_tables, align_markers and image_rows calls.
    ui.fonts(|fonts| fonts.layout_job(job))
};
```

The closure receives the same text from `TextEdit`; do not use the cache for a different `text` value. If debug instrumentation shows a mismatch, key the cache by text length plus revision rather than parsing inside the closure.

- [ ] **Step 4: Verify all text replacement paths call `edited()`**

Inspect `main.rs` assignments and `replace_range` calls found at external reload, cut, version restore, recovery, and command execution. Every actual text mutation must call `tab.edited()` once. Remove redundant `refresh()` immediately after `edited()` rather than incrementing twice.

- [ ] **Step 5: Run focused and application tests**

```powershell
cargo test -p colamd-app --bin colamd
```

Expected: all existing tests plus the revision test pass. Run the app against `README.md`, edit Chinese and English text, switch source mode, undo, switch tabs and verify outline/statistics update.

- [ ] **Step 6: Commit**

```powershell
cargo fmt --all
git add crates/app/src/bin/colamd/tabs.rs crates/app/src/bin/colamd/editor/view.rs crates/app/src/bin/colamd/main.rs
git commit -m "perf(editor): cache parsed markdown by document revision"
```

### Task 4: Separate application and Markdown document icons

**Files:**
- Modify: `assets/icons/icon.png`, `assets/icons/icon.ico`
- Create: `assets/icons/document.png`, `assets/icons/document.ico`, `assets/icons/app.svg`, `assets/icons/document.svg`
- Modify: `crates/app/src/bin/colamd/main.rs:4593-4645`
- Modify: `packaging/windows/ColaMD.iss`

- [ ] **Step 1: Draw two distinct source icons**

`app.svg` is a 256 px rounded-square cola-red brand tile with a white geometric `M` and downward arrow; no silver disc, gloss or embedded page. `document.svg` is a white folded-corner sheet on a graphite outline with a small red Markdown mark and no application arrow badge. Render the SVG sources to PNG at 1024 px and ICO containing 16, 20, 24, 32, 40, 48, 64, 128 and 256 px. Generation scripts remain under ignored `.tmp_review/`, not in the product tree.

- [ ] **Step 2: Use the document glyph in the file tree**

Keep the existing vector drawing path. Give document rows a folded page with a red page-fold or a compact Markdown chevron; do not use the application icon as a file-type image. Folder rows keep their existing folder/chevron semantics.

- [ ] **Step 3: Add optional per-user Windows association**

Add `document.ico` to `[Files]`. Add an unchecked `associate` task and `[Registry]` entries under `HKCU\Software\Classes` for `ColaMD.Markdown`, its `DefaultIcon`, and the `open` command. Associate `.md` and `.markdown` only when that task is selected. Use `uninsdeletekey` for the ProgID and do not overwrite machine-wide associations.

- [ ] **Step 4: Verify assets and build**

```powershell
cargo check -p colamd-app --bin colamd
```

Open the PNGs at 16/32/256 px and verify the document silhouette is distinguishable from the red application tile. If Inno Setup is installed, compile a test installer with a temporary `AppVersion=0.0.0`; otherwise report that installer compilation was not run and validate the script contents manually.

- [ ] **Step 5: Commit**

```powershell
git add assets/icons crates/app/src/bin/colamd/main.rs packaging/windows/ColaMD.iss
git commit -m "feat(app): distinguish markdown document icons"
```

### Task 5: Phase 1 full gate and visual acceptance

**Files:**
- Modify only if verification finds a regression.

- [ ] **Step 1: Run all gates**

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

Record each exit code and test count.

- [ ] **Step 2: Capture actual UI**

Launch `target/debug/colamd.exe README.md`, use the existing `.tmp_review` window-coordinate workflow, and capture light, dark, narrow-window, command palette, settings and file-tree states. Inspect the images rather than relying only on successful startup. Verify no clipped tab labels, invisible tertiary text, broken IME caret, or table geometry regression.

- [ ] **Step 3: Update the handoff only when behavior is final**

Update `docs/HANDOFF.md` with the new default appearance, revision cache and document icon association. Do not rewrite historical sections. Commit:

```powershell
git add docs/HANDOFF.md
git commit -m "docs: record the modern shell update"
```

Do not merge to `develop` or `main` without explicit user confirmation.
