//! The app's fonts, embedded from `assets/fonts` (all OFL, see the README
//! there). Nothing is read from the system, so every machine renders alike.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use sodamd_theme::Typography;

/// Key of the bold family: egui never matches weights, it takes the first
/// font in a family that has the glyph, so bold needs a family of its own.
pub const BOLD: &str = "Bold";

macro_rules! embedded {
    ($file:literal) => {
        FontData::from_static(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/",
            $file
        )))
    };
}

/// Registers the embedded fonts under every family the UI uses.
///
/// The Chinese faces are subsets: they carry the GBK hanzi (U+4E00–U+9FA5)
/// and the symbols the app draws, not the whole 10 MB face.
/// `assets/fonts/README.md` explains the character set and how to ship the
/// full face instead.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    for (key, data) in [
        ("Inter", embedded!("Inter-Regular.ttf")),
        ("Inter Bold", embedded!("Inter-Bold.ttf")),
        ("Noto Sans SC", embedded!("NotoSansSC-Regular.subset.ttf")),
        ("Noto Sans SC Bold", embedded!("NotoSansSC-Bold.subset.ttf")),
        ("JetBrains Mono", embedded!("JetBrainsMono-Regular.ttf")),
        ("Noto Emoji", embedded!("NotoEmoji-Regular.ttf")),
    ] {
        fonts.font_data.insert(key.to_owned(), data);
    }
    let typography = &Typography::DEFAULT;
    for (family, stack) in [
        (FontFamily::Proportional, typography.sans),
        (FontFamily::Name(BOLD.into()), typography.sans_bold),
        (FontFamily::Monospace, typography.mono),
    ] {
        fonts
            .families
            .insert(family, stack.iter().map(|key| (*key).to_owned()).collect());
    }
    ctx.set_fonts(fonts);
}
