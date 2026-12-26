//! Theme model and presets.
//!
//! Key colors extracted from the original SodaMD's *.theme.css files.
//!
//! The app's own chrome and editor are styled from the design tokens
//! (`Tokens`); `Theme` is the per-preset editor palette.

/// An sRGB color with alpha, the shape the theme CSS files speak.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn from_rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    pub const fn from_rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        let channel = |value: u8| f32::from(value) / 255.0;
        Self::from_rgb(channel(r), channel(g), channel(b))
    }
}

/// Editor theme colors.
#[derive(Debug, Clone)]
pub struct Theme {
    pub name: &'static str,
    /// Accent color (links, highlights).
    pub accent: Color,
    /// Main text color.
    pub text: Color,
    /// Editor background.
    pub background: Color,
    /// Code block background.
    pub code_bg: Color,
    /// Selection highlight.
    pub selection: Color,
    /// Sidebar background.
    pub sidebar_bg: Color,
    /// Status bar / menu bar background.
    pub chrome_bg: Color,
    /// Chrome text.
    pub chrome_text: Color,
    /// Border color.
    pub border: Color,
}

impl Theme {
    pub const fn light() -> Self {
        Self {
            name: "Light",
            accent: Color::from_rgb(0.22, 0.48, 0.87),
            text: Color::from_rgb(0.13, 0.13, 0.13),
            background: Color::from_rgb(1.0, 1.0, 1.0),
            code_bg: Color::from_rgb(0.96, 0.96, 0.96),
            selection: Color::from_rgba(0.22, 0.48, 0.87, 0.3),
            sidebar_bg: Color::from_rgb(0.95, 0.95, 0.96),
            chrome_bg: Color::from_rgb(0.93, 0.93, 0.94),
            chrome_text: Color::from_rgb(0.25, 0.25, 0.25),
            border: Color::from_rgb(0.85, 0.85, 0.86),
        }
    }

    pub const fn dark() -> Self {
        Self {
            name: "Dark",
            accent: Color::from_rgb(0.35, 0.65, 0.95),
            text: Color::from_rgb(0.85, 0.85, 0.85),
            background: Color::from_rgb(0.11, 0.12, 0.14),
            code_bg: Color::from_rgb(0.15, 0.16, 0.19),
            selection: Color::from_rgba(0.35, 0.65, 0.95, 0.3),
            sidebar_bg: Color::from_rgb(0.13, 0.14, 0.16),
            chrome_bg: Color::from_rgb(0.17, 0.18, 0.21),
            chrome_text: Color::from_rgb(0.7, 0.7, 0.7),
            border: Color::from_rgb(0.25, 0.26, 0.3),
        }
    }

    /// All preset themes: hand-crafted fallbacks + all CSS-derived themes.
    pub fn presets() -> Vec<Theme> {
        let mut themes = Vec::with_capacity(2 + generated::GENERATED_THEME_COUNT);
        themes.push(Self::light());
        themes.push(Self::dark());
        themes.extend(generated::all_themes());
        themes
    }

    /// The design tokens for this preset: the hand-tuned palette of its
    /// appearance (light or dark, judged by the page background), with the
    /// preset's own colors where it has an opinion. Derived tones are mixed
    /// from those colors and read against the page, so a preset with a weak
    /// palette still yields legible text.
    pub fn tokens(&self) -> Tokens {
        let page = Rgba8::from(self.background);
        let chrome = Rgba8::from(self.chrome_bg);
        let ink = Rgba8::from(self.text);
        let accent = Rgba8::from(self.accent);
        let black = Rgba8::hex(0x000000);
        let white = Rgba8::hex(0xFFFFFF);
        let dark = page.luminance() < 0.5;
        let base = if dark {
            Tokens::dark()
        } else {
            Tokens::light()
        };
        let mut colors = base.colors;

        colors.bg = page;
        colors.surface = chrome;
        colors.surface_alt = chrome.mix(ink, 0.08);
        colors.overlay = chrome.mix(white, 0.06);
        colors.canvas = chrome.mix(black, if dark { 0.3 } else { 0.06 });
        colors.border = Rgba8::from(self.border);
        colors.paper_border = colors.border;
        colors.border_strong = colors.border.mix(ink, 0.35);
        colors.divider = colors.border;
        colors.focus_ring = Rgba8 {
            a: if dark { 175 } else { 150 },
            ..accent
        };

        colors.text = ink.readable_on(page, 4.5);
        colors.text_secondary = ink.mix(page, 0.25).readable_on(page, 4.5);
        colors.text_tertiary = ink.mix(page, 0.4).readable_on(page, 4.5);
        colors.text_muted = ink.mix(page, 0.48);
        colors.text_disabled = ink.mix(page, 0.6);

        colors.accent = accent;
        colors.accent_hover = accent.mix(white, 0.12);
        colors.accent_active = accent.mix(black, 0.12);
        colors.accent_text = accent.readable_on(page, 4.5);
        colors.accent_soft = accent.mix(page, 0.88);
        colors.accent_soft_hover = accent.mix(page, 0.82);
        colors.on_accent = if accent.contrast(white) >= accent.contrast(black) {
            white
        } else {
            black
        };
        colors.accent_fill = accent.readable_on(colors.on_accent, 4.5);
        colors.accent_fill_hover = colors.accent_fill.mix(white, 0.08);
        colors.accent_fill_active = colors.accent_fill.mix(black, 0.1);

        colors.success_text = colors.success_text.readable_on(page, 4.5);
        colors.warning_text = colors.warning_text.readable_on(page, 4.5);
        colors.error_text = colors.error_text.readable_on(page, 4.5);

        colors.code_bg = Rgba8::from(self.code_bg);
        colors.inline_code_bg = colors.code_bg.mix(ink, 0.06);
        colors.table_header = colors.surface_alt;
        colors.quote_bg = page.mix(ink, if dark { 0.04 } else { 0.025 });
        colors.quote_text = colors.text_secondary;
        colors.selection = Rgba8::from(self.selection);

        Tokens {
            name: self.name,
            colors,
            ..base
        }
    }
}

// Include build-script-generated theme list.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/generated_themes.rs"));
}

// ── Design tokens ──────────────────────────────────────────────────────

/// sRGB color with straight alpha, the unit of every token color. UI crates
/// convert it to their framework's color type at the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    /// Opaque color from a `0xRRGGBB` literal.
    pub const fn hex(rgb: u32) -> Self {
        Self {
            r: (rgb >> 16) as u8,
            g: (rgb >> 8) as u8,
            b: rgb as u8,
            a: 255,
        }
    }

    /// `0xRRGGBB` color with the given alpha (`0` transparent, `255` opaque).
    pub const fn hex_alpha(rgb: u32, a: u8) -> Self {
        Self {
            a,
            ..Self::hex(rgb)
        }
    }

    /// This color composited over an opaque `background`.
    pub fn over(self, background: Self) -> Self {
        let blend = |fg: u8, bg: u8| {
            ((fg as u16 * self.a as u16 + bg as u16 * (255 - self.a as u16) + 127) / 255) as u8
        };
        Self {
            r: blend(self.r, background.r),
            g: blend(self.g, background.g),
            b: blend(self.b, background.b),
            a: 255,
        }
    }

    /// WCAG relative luminance of the opaque color (alpha is ignored).
    pub fn luminance(self) -> f32 {
        fn channel(v: u8) -> f32 {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// WCAG contrast ratio against `other` (`1.0` means identical).
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Linear blend: `self` at `t = 0`, `other` at `t = 1`.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let blend = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self {
            r: blend(self.r, other.r),
            g: blend(self.g, other.g),
            b: blend(self.b, other.b),
            a: blend(self.a, other.a),
        }
    }

    /// This color moved toward black or white (whichever `bg` allows) until it
    /// reaches `need` contrast against `bg`. Returns the color unchanged when
    /// it already does.
    pub fn readable_on(self, bg: Self, need: f32) -> Self {
        let black = Self::hex(0x000000);
        let white = Self::hex(0xFFFFFF);
        // Whichever extreme the background gives more room against: a
        // mid-tone background can favor either, and the other one may fall
        // short of the target.
        let target = if black.contrast(bg) >= white.contrast(bg) {
            black
        } else {
            white
        };
        let mut ink = self;
        while ink.contrast(bg) < need {
            let next = ink.mix(target, 0.12);
            if next == ink {
                break;
            }
            ink = next;
        }
        ink
    }
}

impl From<Color> for Rgba8 {
    /// Editor colors carry floats; tokens store each channel as a byte.
    fn from(color: Color) -> Self {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            r: channel(color.r),
            g: channel(color.g),
            b: channel(color.b),
            a: channel(color.a),
        }
    }
}

/// Semantic colors of one appearance.
///
/// The ratios in the constructors are WCAG contrast ratios written as
/// `on bg / surface / surface_alt`. `token_tests` fails the build when one
/// drops below its line: 4.5:1 for text, 3:1 for graphics.
#[derive(Debug, Clone, Copy)]
pub struct Colors {
    /// The document page.
    pub bg: Rgba8,
    /// Title bar, menu bar, status bar and sidebar.
    pub surface: Rgba8,
    /// Hovered rows, table header, inputs.
    pub surface_alt: Rgba8,
    /// Menus, popovers and dialogs.
    pub overlay: Rgba8,
    /// The desk the document page floats on: one step below `surface`, so
    /// the page reads as a sheet rather than as more chrome.
    pub canvas: Rgba8,
    /// The dimmer laid over the editor behind a modal dialog.
    pub scrim: Rgba8,
    pub border: Rgba8,
    /// Subtle 1px outline around the document paper sheet.
    pub paper_border: Rgba8,
    /// Blockquote bar and heading rules.
    pub border_strong: Rgba8,
    /// Hairline between the chrome and the canvas.
    pub divider: Rgba8,
    /// Soft brand ring around a focused input field.
    pub focus_ring: Rgba8,

    pub text: Rgba8,
    /// Labels and secondary copy.
    pub text_secondary: Rgba8,
    /// Shortcut hints, placeholders, status text.
    pub text_tertiary: Rgba8,
    /// Status bar copy, weak hints, list markers and quiet icons.
    pub text_muted: Rgba8,
    pub text_disabled: Rgba8,

    /// Accent for graphics: toggles, active icons, the filled primary
    /// button's family. Too low in contrast to be text; links and accent
    /// labels use `accent_text`.
    pub accent: Rgba8,
    pub accent_hover: Rgba8,
    pub accent_active: Rgba8,
    /// Accent as text.
    pub accent_text: Rgba8,
    /// Filled primary button; `accent` itself is too light for its label.
    pub accent_fill: Rgba8,
    pub accent_fill_hover: Rgba8,
    pub accent_fill_active: Rgba8,
    /// Selected row or tab background.
    pub accent_soft: Rgba8,
    pub accent_soft_hover: Rgba8,
    /// Text drawn on `accent_*` and semantic fills.
    pub on_accent: Rgba8,

    pub success: Rgba8,
    pub success_text: Rgba8,
    pub warning: Rgba8,
    pub warning_text: Rgba8,
    pub error: Rgba8,
    pub error_text: Rgba8,

    pub code_bg: Rgba8,
    pub inline_code_bg: Rgba8,
    pub table_header: Rgba8,
    /// Soft backdrop for blockquotes.
    pub quote_bg: Rgba8,
    /// Text color inside blockquotes.
    pub quote_text: Rgba8,
    /// Text selection, laid over `bg`.
    pub selection: Rgba8,
    /// Search matches, laid over `bg`.
    pub find_highlight: Rgba8,
    pub find_highlight_active: Rgba8,
    pub shadow: Rgba8,
    pub shadow_blur: f32,
    pub shadow_offset: f32,
}

impl Colors {
    /// Light appearance, the default.
    pub const fn light() -> Self {
        Self {
            bg: Rgba8::hex(0xFFFFFF),
            surface: Rgba8::hex(0xFAFAFC),
            surface_alt: Rgba8::hex(0xEEF0F3),
            overlay: Rgba8::hex(0xFFFFFF),
            canvas: Rgba8::hex(0xF5F6F8),
            scrim: Rgba8::hex_alpha(0x1F2328, 48),
            border: Rgba8::hex(0xE6E8EC),
            paper_border: Rgba8::hex(0xE8EAED),
            border_strong: Rgba8::hex(0xD1D5DB),
            divider: Rgba8::hex(0xE5E7EB),
            focus_ring: Rgba8::hex_alpha(0x1E78D6, 150),

            text: Rgba8::hex(0x1F2328),
            text_secondary: Rgba8::hex(0x5C6168),
            text_tertiary: Rgba8::hex(0x656A71),
            text_muted: Rgba8::hex(0x8A9096),
            text_disabled: Rgba8::hex(0x9DA2A8),

            // The whole accent family stays on the fresh soda-blue hue (~211°).
            accent: Rgba8::hex(0x1E78D6),
            accent_hover: Rgba8::hex(0x196BC2),
            accent_active: Rgba8::hex(0x145BA8),
            accent_text: Rgba8::hex(0x1562B5),
            accent_fill: Rgba8::hex(0x186BC4),
            accent_fill_hover: Rgba8::hex(0x145FAF),
            accent_fill_active: Rgba8::hex(0x105299),
            accent_soft: Rgba8::hex(0xDCEBFF),
            accent_soft_hover: Rgba8::hex(0xCBE1FC),
            on_accent: Rgba8::hex(0xFFFFFF),

            success: Rgba8::hex(0x1C8648),      // on_accent 4.6
            success_text: Rgba8::hex(0x1C8648), // 4.6
            warning: Rgba8::hex(0xA06A00),      // on_accent 4.6
            warning_text: Rgba8::hex(0x8A5A00), // 5.9
            error: Rgba8::hex(0xC94141),        // on_accent 4.9
            error_text: Rgba8::hex(0xBE3838),   // 5.5

            code_bg: Rgba8::hex(0xF6F8FA),
            inline_code_bg: Rgba8::hex(0xF1F3F5),
            table_header: Rgba8::hex(0xF8F9FB),
            quote_bg: Rgba8::hex(0xF8F9FA),
            quote_text: Rgba8::hex(0x545960),
            selection: Rgba8::hex_alpha(0x1E78D6, 48),
            find_highlight: Rgba8::hex_alpha(0xFFC400, 128),
            find_highlight_active: Rgba8::hex_alpha(0xFF8A00, 160),
            shadow: Rgba8::hex_alpha(0x1F2328, 16),
            shadow_blur: 10.0,
            shadow_offset: 2.0,
        }
    }

    /// Dark appearance.
    pub const fn dark() -> Self {
        Self {
            bg: Rgba8::hex(0x20242A),
            surface: Rgba8::hex(0x1B1E22),
            surface_alt: Rgba8::hex(0x262A31),
            overlay: Rgba8::hex(0x252930),
            canvas: Rgba8::hex(0x15171A),
            scrim: Rgba8::hex_alpha(0x000000, 112),
            border: Rgba8::hex(0x2C3138),
            paper_border: Rgba8::hex(0x2E333A),
            border_strong: Rgba8::hex(0x3E434A),
            divider: Rgba8::hex(0x282D34),
            focus_ring: Rgba8::hex_alpha(0x5BA4F5, 175),

            text: Rgba8::hex(0xE6E8EB),
            text_secondary: Rgba8::hex(0xA9AEB5),
            text_tertiary: Rgba8::hex(0x9499A0),
            text_muted: Rgba8::hex(0x7B8087),
            text_disabled: Rgba8::hex(0x60656C),

            accent: Rgba8::hex(0x5BA4F5),
            accent_hover: Rgba8::hex(0x74B4FA),
            accent_active: Rgba8::hex(0x4490E6),
            accent_text: Rgba8::hex(0x8CC2FC),
            accent_fill: Rgba8::hex(0x1A73D4),
            accent_fill_hover: Rgba8::hex(0x1C75D6),
            accent_fill_active: Rgba8::hex(0x1766BD),
            // Overlay panels sit at 0x252930, so the wash needs more than the
            // page-based accent mix to read as a selected or hovered row.
            accent_soft: Rgba8::hex(0x223B59),
            accent_soft_hover: Rgba8::hex(0x2A486C),
            on_accent: Rgba8::hex(0xFFFFFF),

            success: Rgba8::hex(0x1C8648),
            success_text: Rgba8::hex(0x5FC585), // 7.7
            warning: Rgba8::hex(0xA06A00),
            warning_text: Rgba8::hex(0xE3B04B), // 8.3
            error: Rgba8::hex(0xCF4646),
            error_text: Rgba8::hex(0xF2756F), // 5.9

            code_bg: Rgba8::hex(0x1B1F24),
            inline_code_bg: Rgba8::hex(0x2B3037),
            table_header: Rgba8::hex(0x252930),
            quote_bg: Rgba8::hex(0x1C2026),
            quote_text: Rgba8::hex(0xA9AEB5),
            selection: Rgba8::hex_alpha(0x5BA4F5, 84),
            find_highlight: Rgba8::hex_alpha(0xFFC400, 82),
            find_highlight_active: Rgba8::hex_alpha(0xFF8A00, 96),
            shadow: Rgba8::hex_alpha(0x000000, 96),
            shadow_blur: 16.0,
            shadow_offset: 4.0,
        }
    }
}

/// Type scale in logical pixels.
#[derive(Debug, Clone, Copy)]
pub struct Typography {
    /// Document body size; headings and code are sized relative to it.
    pub body: f32,
    /// Inline and block code.
    pub code: f32,
    /// Chrome labels, menu items and tabs.
    pub ui: f32,
    /// Shortcut hints, status bar and section captions: the smallest CJK size.
    pub caption: f32,
    /// Dialog titles.
    pub title: f32,
    pub h1: f32,
    pub h2: f32,
    pub h3: f32,
    pub h4: f32,
    pub h5: f32,
    pub h6: f32,
    /// Line-height multipliers. CJK body text needs ≥ 1.7, code ≥ 1.5.
    pub line_height_body: f32,
    pub line_height_code: f32,
    pub line_height_heading: f32,
    pub line_height_ui: f32,
    /// Font families in fallback order: Latin first, then CJK, then symbols.
    /// egui picks the first font that has the glyph, it does not match
    /// weights, so bold text needs its own family. Italics are synthesized.
    pub sans: &'static [&'static str],
    pub sans_bold: &'static [&'static str],
    pub mono: &'static [&'static str],
}

impl Typography {
    pub const DEFAULT: Self = Self {
        body: 16.0,
        code: 14.0,
        ui: 14.0,
        caption: 12.0,
        title: 15.0,
        h1: 30.0,
        h2: 23.0,
        h3: 19.0,
        h4: 17.0,
        h5: 16.0,
        h6: 15.0,
        line_height_body: 1.75,
        line_height_code: 1.6,
        line_height_heading: 1.35,
        line_height_ui: 1.4,
        // All OFL-licensed; embedded by the app, never read from the system.
        sans: &["Inter", "Noto Sans SC", "Noto Emoji"],
        sans_bold: &["Inter Bold", "Noto Sans SC Bold", "Noto Emoji"],
        mono: &["JetBrains Mono", "Noto Sans SC", "Noto Emoji"],
    };
}

/// Fixed dimensions in logical pixels.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    /// Width of the centered document column.
    pub content_max_width: f32,
    /// Space between the document column and the sidebar or window edge.
    pub content_pad_x: f32,
    pub content_pad_top: f32,
    pub content_pad_bottom: f32,
    pub sidebar_width: f32,
    pub sidebar_min_width: f32,
    pub sidebar_max_width: f32,
    /// Width of the command palette.
    pub palette_width: f32,
    pub menubar_height: f32,
    pub statusbar_height: f32,
    pub tab_height: f32,
    /// Width of one window control (minimize, maximize, close).
    pub window_button_width: f32,
    /// The invisible grip along the window edge that resizes the window.
    pub resize_edge: f32,
    /// A tab stops growing at this width; its name is cut with an ellipsis.
    pub tab_max_width: f32,
}

impl Layout {
    pub const DEFAULT: Self = Self {
        content_max_width: 820.0,
        content_pad_x: 48.0,
        content_pad_top: 56.0,
        content_pad_bottom: 96.0,
        sidebar_width: 252.0,
        sidebar_min_width: 200.0,
        sidebar_max_width: 480.0,
        palette_width: 560.0,
        menubar_height: 34.0,
        statusbar_height: 28.0,
        tab_height: 38.0,
        window_button_width: 46.0,
        resize_edge: 5.0,
        tab_max_width: 240.0,
    };
}

/// Control metrics and the 4-point spacing scale.
#[derive(Debug, Clone, Copy)]
pub struct Control {
    /// Smallest hit area of any clickable control, in both directions.
    pub hit_min: f32,
    pub button_height: f32,
    pub button_height_small: f32,
    pub input_height: f32,
    pub menu_item_height: f32,
    /// Inputs and buttons.
    pub radius_small: f32,
    /// Menus and popovers.
    pub radius_medium: f32,
    /// Dialogs and cards.
    pub radius_large: f32,
    /// Document paper sheet.
    pub radius_paper: f32,
    pub border_width: f32,
    pub focus_ring_width: f32,
    pub caret_width: f32,
    pub space_xs: f32,
    pub space_sm: f32,
    pub space_md: f32,
    pub space_lg: f32,
    pub space_xl: f32,
}

impl Control {
    pub const DEFAULT: Self = Self {
        hit_min: 28.0,
        button_height: 34.0,
        button_height_small: 30.0,
        input_height: 34.0,
        menu_item_height: 32.0,
        radius_small: 6.0,
        radius_medium: 8.0,
        radius_large: 10.0,
        radius_paper: 12.0,
        border_width: 1.0,
        focus_ring_width: 1.5,
        caret_width: 2.0,
        space_xs: 4.0,
        space_sm: 8.0,
        space_md: 12.0,
        space_lg: 16.0,
        space_xl: 24.0,
    };
}

/// Motion durations in seconds shared by animated controls and overlays.
#[derive(Debug, Clone, Copy)]
pub struct Motion {
    /// Hover, press and small feedback transitions.
    pub fast: f32,
    /// Menus, popups and overlay surfaces.
    pub normal: f32,
    /// Larger layout or status transitions.
    pub slow: f32,
}

impl Motion {
    pub const DEFAULT: Self = Self {
        fast: 0.08,
        normal: 0.14,
        slow: 0.24,
    };
}

/// Design tokens for one appearance: every color, size and spacing the app
/// draws comes from here, so no widget carries a literal of its own.
#[derive(Debug, Clone, Copy)]
pub struct Tokens {
    pub name: &'static str,
    pub colors: Colors,
    pub typography: Typography,
    pub layout: Layout,
    pub control: Control,
    pub motion: Motion,
}

impl Tokens {
    /// The default appearance.
    pub const fn light() -> Self {
        Self {
            name: "Light",
            colors: Colors::light(),
            typography: Typography::DEFAULT,
            layout: Layout::DEFAULT,
            control: Control::DEFAULT,
            motion: Motion::DEFAULT,
        }
    }

    pub const fn dark() -> Self {
        Self {
            name: "Dark",
            colors: Colors::dark(),
            typography: Typography::DEFAULT,
            layout: Layout::DEFAULT,
            control: Control::DEFAULT,
            motion: Motion::DEFAULT,
        }
    }

    /// The tokens of the theme called `name`: the two hand-tuned appearances,
    /// or any CSS preset (see [`Theme::presets`]). `None` for an unknown name,
    /// which is how a stored theme that no longer exists falls back.
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "Light" => Some(Self::light()),
            "Dark" => Some(Self::dark()),
            _ => Theme::presets()
                .into_iter()
                .find(|theme| theme.name == name)
                .map(|theme| theme.tokens()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Every `*.theme.css` under `assets/themes/` must become a preset:
    /// 32 editor themes, 31 Prism syntax themes and 2 export/print styles.
    /// Update this number when a theme file is added or removed.
    #[test]
    fn every_original_theme_file_becomes_a_preset() {
        assert_eq!(generated::GENERATED_THEME_COUNT, 65);
        assert_eq!(generated::all_themes().len(), 65);
    }

    #[test]
    fn presets_keep_the_handcrafted_fallbacks_first() {
        let presets = Theme::presets();
        assert_eq!(presets.len(), generated::GENERATED_THEME_COUNT + 2);
        assert_eq!(presets[0].name, "Light");
        assert_eq!(presets[1].name, "Dark");
    }

    #[test]
    fn preset_names_are_unique() {
        let presets = Theme::presets();
        let names: HashSet<&str> = presets.iter().map(|theme| theme.name).collect();
        assert_eq!(
            names.len(),
            presets.len(),
            "duplicate theme names make the theme menu ambiguous"
        );
    }

    /// Existing presets must keep their position: new themes may only be
    /// appended after them.
    #[test]
    fn legacy_preset_indices_are_stable() {
        let themes = generated::all_themes();
        assert_eq!(themes[0].name, "Ayu Dark");
        assert_eq!(themes[31].name, "Ulysses");
        assert_eq!(themes[32].name, "Academic");
        assert_eq!(themes[33].name, "Liber");
        assert_eq!(themes[34].name, "Ayu Dark (Prism)");
    }

    /// A CSS preset carries its own palette, but text must still be readable
    /// on the page it draws: the mapping mixes tones instead of trusting the
    /// file.
    #[test]
    fn every_preset_maps_to_legible_tokens() {
        for theme in Theme::presets() {
            let tokens = theme.tokens();
            let c = tokens.colors;
            for (label, fg) in [
                ("text", c.text),
                ("text_secondary", c.text_secondary),
                ("text_tertiary", c.text_tertiary),
                ("accent_text", c.accent_text),
            ] {
                let ratio = fg.contrast(c.bg);
                assert!(
                    ratio >= 4.5,
                    "{}: {label} is {ratio:.2}:1 on the page",
                    tokens.name
                );
            }
            let ratio = c.on_accent.contrast(c.accent_fill);
            assert!(
                ratio >= 4.5,
                "{}: on_accent is {ratio:.2}:1 on accent_fill",
                tokens.name
            );
        }
    }

    #[test]
    fn presets_resolve_to_tokens_by_name() {
        assert_eq!(Tokens::preset("Light").unwrap().name, "Light");
        assert_eq!(Tokens::preset("Dark").unwrap().name, "Dark");
        let dracula = Tokens::preset("Dracula").expect("Dracula is a CSS preset");
        assert_eq!(dracula.name, "Dracula");
        assert!(Tokens::preset("No Such Theme").is_none());
    }

    #[test]
    fn every_generated_preset_has_visible_borders_and_surfaces() {
        for theme in Theme::presets() {
            let tokens = theme.tokens();
            assert_ne!(
                tokens.colors.border, tokens.colors.bg,
                "{}: border equals bg",
                theme.name
            );
            assert_ne!(
                tokens.colors.surface, tokens.colors.bg,
                "{}: surface equals bg",
                theme.name
            );
        }
    }

    #[test]
    fn rgb_and_hex8_theme_colors_parse_instead_of_grey_fallback() {
        let grey = Color::from_rgb(0.5, 0.5, 0.5);
        let presets = Theme::presets();
        let one_dark = presets
            .iter()
            .find(|t| t.name == "One Dark")
            .expect("One Dark preset");
        assert!(
            one_dark.selection.a < 0.99,
            "One Dark selection lost alpha: {:?}",
            one_dark.selection
        );
        for name in ["Graphite", "Ulysses"] {
            let theme = presets
                .iter()
                .find(|t| t.name == name)
                .expect("preset exists");
            assert_ne!(theme.accent, grey, "{name} accent fell back to grey");
        }
    }
}

#[cfg(test)]
mod token_tests {
    use super::{Rgba8, Tokens};

    /// WCAG AA for normal-size text.
    const TEXT: f32 = 4.5;
    /// WCAG AA for large text, and the floor for a control's boundary.
    const GRAPHIC: f32 = 3.0;

    fn assert_contrast(fg: Rgba8, bg: Rgba8, appearance: &str, need: f32) {
        let ratio = fg.contrast(bg);
        assert!(
            ratio >= need,
            "{appearance}: {ratio:.2}:1, needs {need:.1}:1 ({fg:?} on {bg:?})"
        );
    }

    /// Every background a piece of chrome text can sit on.
    fn surfaces(tokens: &Tokens) -> [Rgba8; 5] {
        let c = &tokens.colors;
        [c.bg, c.surface, c.surface_alt, c.overlay, c.canvas]
    }

    fn hue(color: Rgba8) -> f32 {
        let (r, g, b) = (color.r as f32, color.g as f32, color.b as f32);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let delta = max - min;
        if delta == 0.0 {
            return 0.0;
        }
        let sector = if max == r {
            (g - b) / delta
        } else if max == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        let degrees = 60.0 * sector;
        if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        }
    }

    #[test]
    fn text_meets_wcag_aa_on_every_surface() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for fg in [c.text, c.text_secondary, c.text_tertiary, c.accent_text] {
                for bg in surfaces(&tokens) {
                    assert_contrast(fg, bg, tokens.name, TEXT);
                }
            }
            assert_contrast(c.accent_text, c.accent_soft, tokens.name, TEXT);
            assert_contrast(c.accent_text, c.accent_soft_hover, tokens.name, TEXT);
        }
    }

    #[test]
    fn accent_washes_read_on_overlays() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for fill in [c.accent_soft, c.accent_soft_hover] {
                let ratio = fill.contrast(c.overlay);
                assert!(
                    ratio >= 1.15,
                    "{}: {ratio:.2}:1 over overlay is too faint ({fill:?} on {:?})",
                    tokens.name,
                    c.overlay
                );
            }
        }
    }

    #[test]
    fn labels_on_fills_meet_wcag_aa() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for fill in [
                c.accent_fill,
                c.accent_fill_hover,
                c.accent_fill_active,
                c.success,
                c.warning,
                c.error,
            ] {
                assert_contrast(c.on_accent, fill, tokens.name, TEXT);
            }
            for fg in [c.success_text, c.warning_text, c.error_text] {
                assert_contrast(fg, c.bg, tokens.name, TEXT);
            }
        }
    }

    #[test]
    fn accent_and_fills_stay_visible_as_graphics() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for ink in [c.accent, c.accent_fill, c.success, c.warning, c.error] {
                for bg in surfaces(&tokens) {
                    assert_contrast(ink, bg, tokens.name, GRAPHIC);
                }
            }
        }
    }

    /// Chrome neutrals stay graphite rather than acquiring a paper tint;
    /// success/warning/error and the yellow search highlights are exceptions.
    #[test]
    fn only_neutral_and_accent_hues_are_used() {
        let accent_hue = hue(Rgba8::hex(0x1E78D6));
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for color in [
                c.accent,
                c.accent_hover,
                c.accent_active,
                c.accent_text,
                c.accent_fill,
                c.accent_fill_hover,
                c.accent_fill_active,
                c.accent_soft,
                c.accent_soft_hover,
                c.focus_ring,
            ] {
                assert!(
                    (hue(color) - accent_hue).abs() <= 15.0,
                    "{}: {color:?} leaves the accent hue",
                    tokens.name
                );
            }
            for color in [
                c.bg,
                c.surface,
                c.surface_alt,
                c.overlay,
                c.canvas,
                c.border,
                c.paper_border,
                c.border_strong,
                c.divider,
                c.text,
                c.text_secondary,
                c.text_tertiary,
                c.text_muted,
                c.text_disabled,
                c.code_bg,
                c.inline_code_bg,
                c.table_header,
                c.quote_bg,
                c.quote_text,
            ] {
                let spread = color.r.max(color.g).max(color.b) - color.r.min(color.g).min(color.b);
                assert!(
                    spread <= 12,
                    "{}: {color:?} is not a graphite neutral",
                    tokens.name
                );
            }
        }
    }

    #[test]
    fn layered_highlights_keep_text_readable() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let c = tokens.colors;
            for layer in [c.selection, c.find_highlight, c.find_highlight_active] {
                assert_contrast(c.text, layer.over(c.bg), tokens.name, TEXT);
            }
            for bg in [c.code_bg, c.inline_code_bg] {
                assert_contrast(c.text, bg, tokens.name, TEXT);
            }
        }
    }

    /// The previous UI kept a light title bar in dark mode. Every surface
    /// belongs to its appearance, so nothing can stay light. The bands need
    /// room to step apart, so the lines sit below full white and above full
    /// black; the guard is "no theme leakage", not "one flat tone".
    #[test]
    fn every_surface_follows_its_appearance() {
        for surface in surfaces(&Tokens::light()) {
            assert!(surface.luminance() > 0.75, "{surface:?} is too dark");
        }
        for surface in surfaces(&Tokens::dark()) {
            assert!(surface.luminance() < 0.03, "{surface:?} is not dark");
        }
    }

    #[test]
    fn motion_tokens_are_positive_and_ordered() {
        let m = Tokens::light().motion;
        assert!(m.fast > 0.0 && m.fast < m.normal && m.normal < m.slow);
        assert!(m.slow <= 0.5, "animations stay brief");
    }

    #[test]
    fn typography_and_layout_meet_the_readability_lines() {
        let t = Tokens::light();
        assert!(t.typography.line_height_body >= 1.7);
        assert!(t.typography.line_height_code >= 1.5);
        assert!(t.typography.caption >= 12.0);
        assert!(t.layout.content_pad_x >= 24.0);
        assert!(t.control.hit_min >= 28.0);
        for height in [
            t.control.button_height,
            t.control.button_height_small,
            t.control.input_height,
            t.control.menu_item_height,
            t.layout.tab_height,
            t.layout.menubar_height,
            t.layout.statusbar_height,
        ] {
            assert!(height >= t.control.hit_min, "{height} is below hit_min");
        }
    }
}
