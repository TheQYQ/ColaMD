//! Parse ColaMD *.theme.css files into Theme structs.

use crate::Color;

/// Extracts a hex color (`#RRGGBB`) from a CSS variable value.
fn parse_hex(s: &str) -> Option<Color> {
    let s = s.trim();
    let s = s.strip_prefix('#')?;
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Color::from_rgb8(r, g, b))
    } else if s.len() == 3 {
        let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
        Some(Color::from_rgb8(r, g, b))
    } else {
        None
    }
}

/// Extracts an `rgba(R, G, B, A)` color from a CSS variable value.
fn parse_rgba(s: &str) -> Option<Color> {
    let s = s.trim();
    let inner = s.strip_prefix("rgba(")?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(|x| x.trim()).collect();
    if parts.len() == 4 {
        let r = parts[0].parse::<f32>().ok()? / 255.0;
        let g = parts[1].parse::<f32>().ok()? / 255.0;
        let b = parts[2].parse::<f32>().ok()? / 255.0;
        let a = parts[3].parse::<f32>().ok()?;
        Some(Color::from_rgba(r, g, b, a))
    } else {
        None
    }
}

/// Parses any CSS color value (hex or rgba).
fn parse_color(s: &str) -> Option<Color> {
    parse_hex(s).or_else(|| parse_rgba(s))
}

/// Extracts a CSS variable value from a line like `  --name: value;`.
fn extract_var<'a>(css: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("--{name}:");
    let idx = css.find(&pattern)?;
    let rest = &css[idx + pattern.len()..];
    let end = rest.find(';')?;
    Some(rest[..end].trim())
}

/// Parses a ColaMD theme CSS file into key colors.
///
/// Only extracts the variables needed for the Rust Theme struct.
pub fn parse_theme_css(css: &str, name: &'static str) -> super::Theme {
    let accent = extract_var(css, "themeColor")
        .and_then(parse_color)
        .unwrap_or(Color::from_rgb(0.5, 0.5, 0.5));

    let text = extract_var(css, "editorColor")
        .and_then(parse_color)
        .unwrap_or(Color::from_rgb(0.8, 0.8, 0.8));

    let background = extract_var(css, "editorBgColor")
        .and_then(parse_color)
        .unwrap_or(Color::from_rgb(0.1, 0.1, 0.1));

    let code_bg = extract_var(css, "codeBgColor")
        .or_else(|| extract_var(css, "codeBlockBgColor"))
        .and_then(parse_color)
        .unwrap_or(background);

    let selection = extract_var(css, "selectionColor")
        .and_then(parse_color)
        .unwrap_or(Color::from_rgba(0.5, 0.5, 0.5, 0.3));

    // Sidebar and chrome: derive from editor bg (slightly lighter/darker).
    let sidebar_bg = adjust_brightness(background, 0.03);
    let chrome_bg = adjust_brightness(background, 0.05);
    let chrome_text = adjust_brightness(text, -0.1);
    let border = adjust_brightness(background, 0.1);

    super::Theme {
        name,
        accent,
        text,
        background,
        code_bg,
        selection,
        sidebar_bg,
        chrome_bg,
        chrome_text,
        border,
    }
}

/// Adjusts color brightness by a delta (-1.0 to 1.0).
fn adjust_brightness(c: Color, delta: f32) -> Color {
    Color::from_rgba(
        (c.r + delta).clamp(0.0, 1.0),
        (c.g + delta).clamp(0.0, 1.0),
        (c.b + delta).clamp(0.0, 1.0),
        c.a,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_color() {
        let c = parse_hex("#FF0000").unwrap();
        assert!((c.r - 1.0).abs() < 0.01);
        assert!(c.g < 0.01);
        assert!(c.b < 0.01);
    }

    #[test]
    fn parse_rgba_color() {
        let c = parse_rgba("rgba(255, 128, 0, 0.5)").unwrap();
        assert!((c.r - 1.0).abs() < 0.01);
        assert!((c.g - 0.5).abs() < 0.01);
        assert!((c.a - 0.5).abs() < 0.01);
    }

    #[test]
    fn extract_css_var() {
        let css = ":root {\n  --themeColor: #123456;\n}";
        let val = extract_var(css, "themeColor").unwrap();
        assert_eq!(val, "#123456");
    }

    #[test]
    fn parse_full_theme() {
        let css = r#"
            :root {
              --themeColor: #8791DE;
              --editorColor: rgba(255, 255, 255, 0.7);
              --editorBgColor: #282828;
              --codeBgColor: #424344;
              --selectionColor: rgba(135, 145, 222, 0.28);
            }
        "#;
        let theme = parse_theme_css(css, "Test");
        assert_eq!(theme.name, "Test");
        assert!((theme.accent.r - 0.53).abs() < 0.01); // 0x87/255
    }
}
