//! Theme model and presets.
//!
//! Key colors extracted from the original ColaMD's *.theme.css files.

pub mod css_parser;

use iced::Color;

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
}

// Include build-script-generated theme list.
mod generated {
    include!(concat!(env!("OUT_DIR"), "/generated_themes.rs"));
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
}
