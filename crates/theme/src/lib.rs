//! Theme model and presets.
//!
//! Key colors extracted from the original ColaMD's *.theme.css files.
//!
//! The app's own chrome and editor are styled from the design tokens
//! (`Tokens`); `Theme` is the per-preset editor palette.

pub mod css_parser;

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

    pub const fn ayu_dark() -> Self {
        Self {
            name: "Ayu Dark",
            accent: Color::from_rgb(0.22, 0.73, 0.90),
            text: Color::from_rgb(0.70, 0.70, 0.68),
            background: Color::from_rgb(0.04, 0.05, 0.08),
            code_bg: Color::from_rgb(0.07, 0.09, 0.13),
            selection: Color::from_rgba(0.11, 0.15, 0.20, 0.8),
            sidebar_bg: Color::from_rgb(0.06, 0.08, 0.11),
            chrome_bg: Color::from_rgb(0.07, 0.09, 0.13),
            chrome_text: Color::from_rgb(0.55, 0.55, 0.53),
            border: Color::from_rgb(0.15, 0.18, 0.23),
        }
    }

    pub const fn catppuccin_mocha() -> Self {
        Self {
            name: "Catppuccin Mocha",
            accent: Color::from_rgb(0.75, 0.64, 0.90),
            text: Color::from_rgb(0.80, 0.82, 0.90),
            background: Color::from_rgb(0.10, 0.11, 0.15),
            code_bg: Color::from_rgb(0.12, 0.13, 0.17),
            selection: Color::from_rgba(0.30, 0.32, 0.40, 0.5),
            sidebar_bg: Color::from_rgb(0.09, 0.10, 0.13),
            chrome_bg: Color::from_rgb(0.12, 0.13, 0.17),
            chrome_text: Color::from_rgb(0.65, 0.67, 0.75),
            border: Color::from_rgb(0.19, 0.21, 0.27),
        }
    }

    pub const fn dracula() -> Self {
        Self {
            name: "Dracula",
            accent: Color::from_rgb(0.82, 0.55, 0.90),
            text: Color::from_rgb(0.85, 0.87, 0.91),
            background: Color::from_rgb(0.11, 0.12, 0.17),
            code_bg: Color::from_rgb(0.15, 0.16, 0.21),
            selection: Color::from_rgba(0.38, 0.39, 0.50, 0.5),
            sidebar_bg: Color::from_rgb(0.12, 0.13, 0.18),
            chrome_bg: Color::from_rgb(0.15, 0.16, 0.21),
            chrome_text: Color::from_rgb(0.68, 0.70, 0.76),
            border: Color::from_rgb(0.23, 0.24, 0.30),
        }
    }

    pub const fn github_light() -> Self {
        Self {
            name: "GitHub Light",
            accent: Color::from_rgb(0.05, 0.44, 0.82),
            text: Color::from_rgb(0.12, 0.15, 0.20),
            background: Color::from_rgb(1.0, 1.0, 1.0),
            code_bg: Color::from_rgb(0.95, 0.96, 0.97),
            selection: Color::from_rgba(0.05, 0.44, 0.82, 0.2),
            sidebar_bg: Color::from_rgb(0.97, 0.97, 0.98),
            chrome_bg: Color::from_rgb(0.94, 0.95, 0.96),
            chrome_text: Color::from_rgb(0.30, 0.33, 0.38),
            border: Color::from_rgb(0.87, 0.89, 0.91),
        }
    }

    pub const fn monokai() -> Self {
        Self {
            name: "Monokai",
            accent: Color::from_rgb(0.57, 0.85, 0.32),
            text: Color::from_rgb(0.88, 0.88, 0.84),
            background: Color::from_rgb(0.12, 0.12, 0.12),
            code_bg: Color::from_rgb(0.15, 0.15, 0.15),
            selection: Color::from_rgba(0.38, 0.38, 0.35, 0.5),
            sidebar_bg: Color::from_rgb(0.13, 0.13, 0.13),
            chrome_bg: Color::from_rgb(0.16, 0.16, 0.16),
            chrome_text: Color::from_rgb(0.70, 0.70, 0.65),
            border: Color::from_rgb(0.22, 0.22, 0.22),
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
        colors.border_strong = colors.border.mix(ink, 0.35);
        colors.divider = colors.border;
        colors.focus_ring = colors.border_strong;

        colors.text = ink.readable_on(page, 4.5);
        colors.text_secondary = ink.mix(page, 0.25).readable_on(page, 4.5);
        colors.text_tertiary = ink.mix(page, 0.4).readable_on(page, 4.5);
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
    /// iced stores sRGB channels as floats; the tokens keep them as bytes.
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
    /// Blockquote bar and heading rules.
    pub border_strong: Rgba8,
    /// Hairline between the chrome and the canvas.
    pub divider: Rgba8,
    /// The ring around a focused field. Neutral, so the brand accent keeps
    /// meaning "this is the app" and red keeps meaning "something is wrong".
    pub focus_ring: Rgba8,

    pub text: Rgba8,
    /// Labels and secondary copy.
    pub text_secondary: Rgba8,
    /// Shortcut hints, placeholders, status text.
    pub text_tertiary: Rgba8,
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
            bg: Rgba8::hex(0xFFFEFB),
            surface: Rgba8::hex(0xF5F3EE),
            surface_alt: Rgba8::hex(0xE9E6DF),
            overlay: Rgba8::hex(0xFFFEFC),
            canvas: Rgba8::hex(0xE7E4DD),
            scrim: Rgba8::hex_alpha(0x2A2018, 56),
            border: Rgba8::hex(0xE4E0D8),
            border_strong: Rgba8::hex(0xCFCAC1),
            divider: Rgba8::hex(0xD2CEC5),
            focus_ring: Rgba8::hex(0x6E6A63),

            text: Rgba8::hex(0x23211E),           // 15.9 / 14.5 / 12.9
            text_secondary: Rgba8::hex(0x5C5852), // 7.0 / 6.4 / 5.7
            text_tertiary: Rgba8::hex(0x69645C),  // 5.8 / 5.3 / 4.7
            text_disabled: Rgba8::hex(0xA39D94),

            // The whole accent family stays on the cola-red hue (~3°).
            accent: Rgba8::hex(0xCB3A32), // 5.0 / 4.5 / 4.0
            accent_hover: Rgba8::hex(0xD84A40),
            accent_active: Rgba8::hex(0xB9322B),
            accent_text: Rgba8::hex(0xB3261E), // 6.5 / 5.9 / 5.2
            accent_fill: Rgba8::hex(0xC5352D), // on_accent 5.4
            accent_fill_hover: Rgba8::hex(0xCE3B33), // on_accent 4.9
            accent_fill_active: Rgba8::hex(0xB72B25), // on_accent 6.2
            accent_soft: Rgba8::hex(0xFBEAE7), // accent_text 5.6
            accent_soft_hover: Rgba8::hex(0xF7DDD8),
            on_accent: Rgba8::hex(0xFFFFFF),

            success: Rgba8::hex(0x1C8648),      // on_accent 4.6
            success_text: Rgba8::hex(0x1C8648), // 4.6
            warning: Rgba8::hex(0xA06A00),      // on_accent 4.6
            warning_text: Rgba8::hex(0x8A5A00), // 5.9
            error: Rgba8::hex(0xC94141),        // on_accent 4.9
            error_text: Rgba8::hex(0xBE3838),   // 5.5

            code_bg: Rgba8::hex(0xEFEBE3),
            inline_code_bg: Rgba8::hex(0xE7E3DB),
            table_header: Rgba8::hex(0xF3F0EB),
            selection: Rgba8::hex_alpha(0xCB3A32, 51), // text 11.9
            find_highlight: Rgba8::hex_alpha(0xFFC400, 128), // text 12.5
            find_highlight_active: Rgba8::hex_alpha(0xFF8A00, 160), // text 9.2
            shadow: Rgba8::hex_alpha(0x2A2018, 32),
            shadow_blur: 16.0,
            shadow_offset: 4.0,
        }
    }

    /// Dark appearance.
    pub const fn dark() -> Self {
        Self {
            bg: Rgba8::hex(0x1F1F1F),
            surface: Rgba8::hex(0x151515),
            surface_alt: Rgba8::hex(0x242424),
            overlay: Rgba8::hex(0x262626),
            canvas: Rgba8::hex(0x0A0A0A),
            scrim: Rgba8::hex_alpha(0x000000, 112),
            border: Rgba8::hex(0x3C3C3C),
            border_strong: Rgba8::hex(0x4A4A4A),
            divider: Rgba8::hex(0x383838),
            focus_ring: Rgba8::hex(0xA8A39C),

            text: Rgba8::hex(0xE9E6E0),           // 13.2 / 14.7 / 12.5
            text_secondary: Rgba8::hex(0xB8B2AA), // 7.8 / 8.7 / 7.4
            text_tertiary: Rgba8::hex(0x9A948C),  // 5.5 / 6.1 / 5.2
            text_disabled: Rgba8::hex(0x5F5B56),

            accent: Rgba8::hex(0xD35149), // 4.0 / 4.4 / 3.7
            accent_hover: Rgba8::hex(0xE26056),
            accent_active: Rgba8::hex(0xBE453D),
            accent_text: Rgba8::hex(0xF49A91), // 7.8 / 8.6 / 7.3
            accent_fill: Rgba8::hex(0xC94037), // on_accent 4.9
            accent_fill_hover: Rgba8::hex(0xD1453C), // on_accent 4.5
            accent_fill_active: Rgba8::hex(0xB93029), // on_accent 6.0
            accent_soft: Rgba8::hex(0x3A211F), // accent_text 7.0
            accent_soft_hover: Rgba8::hex(0x4A2825),
            on_accent: Rgba8::hex(0xFFFFFF),

            success: Rgba8::hex(0x1C8648),
            success_text: Rgba8::hex(0x5FC585), // 7.7
            warning: Rgba8::hex(0xA06A00),
            warning_text: Rgba8::hex(0xE3B04B), // 8.3
            error: Rgba8::hex(0xC94141),
            error_text: Rgba8::hex(0xF2756F), // 5.9

            code_bg: Rgba8::hex(0x161616),
            inline_code_bg: Rgba8::hex(0x2B2B2B),
            table_header: Rgba8::hex(0x2E2E2E),
            selection: Rgba8::hex_alpha(0xD35149, 90), // text 8.6
            find_highlight: Rgba8::hex_alpha(0xFFC400, 82), // text 5.9
            find_highlight_active: Rgba8::hex_alpha(0xFF8A00, 96), // text 6.4
            shadow: Rgba8::hex_alpha(0x000000, 140),
            shadow_blur: 24.0,
            shadow_offset: 6.0,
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
        caption: 13.0,
        title: 16.0,
        h1: 32.0,
        h2: 24.0,
        h3: 20.0,
        h4: 18.0,
        h5: 16.0,
        h6: 16.0,
        line_height_body: 1.75,
        line_height_code: 1.6,
        line_height_heading: 1.3,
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
        content_pad_x: 40.0,
        content_pad_top: 44.0,
        content_pad_bottom: 104.0,
        sidebar_width: 252.0,
        sidebar_min_width: 200.0,
        sidebar_max_width: 480.0,
        palette_width: 560.0,
        menubar_height: 36.0,
        statusbar_height: 32.0,
        tab_height: 44.0,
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
        hit_min: 32.0,
        button_height: 34.0,
        button_height_small: 32.0,
        input_height: 34.0,
        menu_item_height: 32.0,
        radius_small: 6.0,
        radius_medium: 8.0,
        radius_large: 10.0,
        border_width: 1.0,
        focus_ring_width: 2.0,
        caret_width: 2.0,
        space_xs: 4.0,
        space_sm: 8.0,
        space_md: 12.0,
        space_lg: 16.0,
        space_xl: 24.0,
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
        }
    }

    pub const fn dark() -> Self {
        Self {
            name: "Dark",
            colors: Colors::dark(),
            typography: Typography::DEFAULT,
            layout: Layout::DEFAULT,
            control: Control::DEFAULT,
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

    /// `Message::SetTheme(i)` keeps an index, so existing presets must keep
    /// their position: new themes may only be appended after them.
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

    fn saturation(color: Rgba8) -> f32 {
        let (r, g, b) = (
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0,
        );
        let max = r.max(g).max(b);
        if max == 0.0 {
            0.0
        } else {
            (max - r.min(g).min(b)) / max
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

    /// Everything colored is either a warm paper/ink neutral or on the red
    /// accent hue. success/warning/error are the only exceptions.
    #[test]
    fn only_the_accent_hue_is_used() {
        let accent_hue = hue(Rgba8::hex(0xCB3A32));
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
                c.border_strong,
                c.divider,
                c.focus_ring,
                c.text,
                c.text_secondary,
                c.text_tertiary,
                c.text_disabled,
                c.code_bg,
                c.inline_code_bg,
                c.table_header,
            ] {
                let warm_neutral = hue(color) >= 20.0 && hue(color) <= 50.0;
                assert!(
                    saturation(color) <= 0.02 || (warm_neutral && saturation(color) <= 0.16),
                    "{}: {color:?} is not a warm neutral",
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
