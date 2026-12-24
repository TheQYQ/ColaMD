//! Unified linear vector icons drawn on a 16px / 20px grid with a consistent
//! 1.5px stroke (crisp at every DPI scale, zero external image dependencies).

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Rounding, Stroke};
use sodamd_theme::Tokens;

use crate::style;

/// Standard stroke width for in-app linear UI icons.
pub const STROKE: f32 = 1.5;

/// Slightly lighter stroke for frameless window control glyphs.
pub const WINDOW_STROKE: f32 = 1.25;

fn pen(color: Color32) -> Stroke {
    Stroke::new(STROKE, color)
}

fn polyline(painter: &Painter, points: &[Pos2], stroke: Stroke) {
    for pair in points.windows(2) {
        painter.line_segment([pair[0], pair[1]], stroke);
    }
}

/// Magnifier glyph on a 16px grid.
pub fn search(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    let lens = center + egui::vec2(-1.25, -1.25);
    painter.circle_stroke(lens, 4.25, stroke);
    painter.line_segment(
        [lens + egui::vec2(3.1, 3.1), center + egui::vec2(5.25, 5.25)],
        stroke,
    );
}

/// Plus glyph on a 16px grid.
pub fn plus(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    let across = egui::vec2(5.0, 0.0);
    let along = egui::vec2(0.0, 5.0);
    painter.line_segment([center - across, center + across], stroke);
    painter.line_segment([center - along, center + along], stroke);
}

/// Close cross glyph on a 16px grid.
pub fn close(painter: &Painter, center: Pos2, color: Color32) {
    close_with(painter, center, 4.0, pen(color));
}

/// Close cross glyph for the frameless window control bar.
pub fn close_window(painter: &Painter, center: Pos2, color: Color32) {
    close_with(painter, center, 4.5, Stroke::new(WINDOW_STROKE, color));
}

fn close_with(painter: &Painter, center: Pos2, half: f32, stroke: Stroke) {
    let d = egui::vec2(half, half);
    painter.line_segment([center - d, center + d], stroke);
    painter.line_segment(
        [
            center + egui::vec2(d.x, -d.y),
            center + egui::vec2(-d.x, d.y),
        ],
        stroke,
    );
}

/// Upward chevron on a 16px grid.
pub fn chevron_up(painter: &Painter, center: Pos2, color: Color32) {
    chevron_vertical(painter, center, true, pen(color));
}

/// Downward chevron on a 16px grid.
pub fn chevron_down(painter: &Painter, center: Pos2, color: Color32) {
    chevron_vertical(painter, center, false, pen(color));
}

fn chevron_vertical(painter: &Painter, center: Pos2, up: bool, stroke: Stroke) {
    let tip = if up { -1.75 } else { 1.75 };
    polyline(
        painter,
        &[
            center + egui::vec2(-3.5, -tip),
            center + egui::vec2(0.0, tip),
            center + egui::vec2(3.5, -tip),
        ],
        stroke,
    );
}

/// Folder disclosure chevron pointing right when folded, down when expanded.
pub fn chevron_disclosure(painter: &Painter, center: Pos2, expanded: bool, color: Color32) {
    let stroke = Stroke::new(1.25_f32, color);
    if expanded {
        polyline(
            painter,
            &[
                egui::pos2(center.x - 3.0, center.y - 1.5),
                egui::pos2(center.x, center.y + 1.5),
                egui::pos2(center.x + 3.0, center.y - 1.5),
            ],
            stroke,
        );
    } else {
        polyline(
            painter,
            &[
                egui::pos2(center.x - 1.5, center.y - 3.0),
                egui::pos2(center.x + 1.5, center.y),
                egui::pos2(center.x - 1.5, center.y + 3.0),
            ],
            stroke,
        );
    }
}

/// Linear folder glyph on a 16px grid (closed or open).
pub fn folder(painter: &Painter, center: Pos2, open: bool, color: Color32) {
    let stroke = pen(color);
    let left = center.x - 6.0;
    let right = center.x + 6.0;
    let top = center.y - 4.75;
    let bottom = center.y + 4.75;
    if open {
        polyline(
            painter,
            &[
                egui::pos2(left, bottom),
                egui::pos2(left, top + 1.2),
                egui::pos2(left + 1.0, top),
                egui::pos2(left + 4.5, top),
                egui::pos2(left + 6.0, top + 1.8),
                egui::pos2(right - 1.0, top + 1.8),
                egui::pos2(right, top + 2.8),
            ],
            stroke,
        );
        polyline(
            painter,
            &[
                egui::pos2(left, bottom),
                egui::pos2(left + 1.6, top + 4.2),
                egui::pos2(right + 0.5, top + 4.2),
                egui::pos2(right - 1.1, bottom),
                egui::pos2(left, bottom),
            ],
            stroke,
        );
    } else {
        polyline(
            painter,
            &[
                egui::pos2(left, top + 1.2),
                egui::pos2(left + 1.0, top),
                egui::pos2(left + 4.5, top),
                egui::pos2(left + 6.0, top + 1.8),
                egui::pos2(right - 1.0, top + 1.8),
                egui::pos2(right, top + 2.8),
                egui::pos2(right, bottom - 1.0),
                egui::pos2(right - 1.0, bottom),
                egui::pos2(left + 1.0, bottom),
                egui::pos2(left, bottom - 1.0),
                egui::pos2(left, top + 1.2),
            ],
            stroke,
        );
    }
}

/// Empty-state folder glyph on a 20px grid.
pub fn folder_empty(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    let left = center.x - 9.0;
    let right = center.x + 9.0;
    let top = center.y - 7.0;
    let bottom = center.y + 7.0;
    polyline(
        painter,
        &[
            egui::pos2(left, top + 2.0),
            egui::pos2(left + 1.5, top),
            egui::pos2(left + 7.0, top),
            egui::pos2(left + 9.0, top + 2.5),
            egui::pos2(right - 1.5, top + 2.5),
            egui::pos2(right, top + 4.0),
            egui::pos2(right, bottom - 1.5),
            egui::pos2(right - 1.5, bottom),
            egui::pos2(left + 1.5, bottom),
            egui::pos2(left, bottom - 1.5),
            egui::pos2(left, top + 2.0),
        ],
        stroke,
    );
}

/// Empty-state outline glyph on a 20px grid (indented heading hierarchy bars).
pub fn outline_empty(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    let left = center.x - 7.5;
    painter.line_segment(
        [
            egui::pos2(left, center.y - 5.0),
            egui::pos2(center.x + 7.5, center.y - 5.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(left + 3.0, center.y),
            egui::pos2(center.x + 6.5, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(left + 6.0, center.y + 5.0),
            egui::pos2(center.x + 7.5, center.y + 5.0),
        ],
        stroke,
    );
}

/// Folded-corner document glyph on a 16px grid. When `markdown_accent` is
/// supplied, adds a crisp brand accent bottom bar echoing the `.md` icon.
pub fn file(painter: &Painter, center: Pos2, color: Color32, markdown_accent: Option<Color32>) {
    let stroke = pen(color);
    let rect = Rect::from_center_size(center, egui::vec2(10.0, 12.0));
    let (left, right, top, bottom) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let fold = 3.5;
    polyline(
        painter,
        &[
            egui::pos2(left, top),
            egui::pos2(right - fold, top),
            egui::pos2(right, top + fold),
            egui::pos2(right, bottom),
            egui::pos2(left, bottom),
            egui::pos2(left, top),
        ],
        stroke,
    );
    polyline(
        painter,
        &[
            egui::pos2(right - fold, top),
            egui::pos2(right - fold, top + fold),
            egui::pos2(right, top + fold),
        ],
        stroke,
    );
    if let Some(accent) = markdown_accent {
        painter.rect_filled(
            Rect::from_min_max(
                egui::pos2(left + 2.0, bottom - 3.2),
                egui::pos2(right - 2.0, bottom - 1.5),
            ),
            Rounding::same(0.75),
            accent,
        );
    }
}

/// Left sidebar toggle glyph on a 16px grid.
pub fn sidebar(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    let rect = Rect::from_center_size(center, egui::vec2(14.0, 12.0));
    painter.rect_stroke(rect, Rounding::same(2.0), stroke);
    painter.vline(rect.left() + 4.8, rect.y_range(), stroke);
}

/// Sun glyph (light theme switch) on a 16px grid.
pub fn sun(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35_f32, color);
    painter.circle_stroke(center, 2.75, stroke);
    for step in 0..8 {
        let angle = step as f32 * std::f32::consts::FRAC_PI_4;
        let dir = egui::vec2(angle.cos(), angle.sin());
        painter.line_segment([center + dir * 4.8, center + dir * 6.5], stroke);
    }
}

/// Crescent moon glyph (dark theme switch) on a 16px grid.
pub fn moon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35_f32, color);
    // Exact circle-circle intersection in local coords, tilted -35 deg so the
    // crescent opens gracefully toward the top-right (Lucide moon geometry).
    let (r_out, r_in, d) = (5.5_f32, 4.4_f32, 3.0_f32);
    let u = (r_out * r_out - r_in * r_in + d * d) / (2.0 * d);
    let a_out = (r_out * r_out - u * u).max(0.0).sqrt().atan2(u);
    let a_in = (r_out * r_out - u * u).max(0.0).sqrt().atan2(u - d);
    let (sin_t, cos_t) = (-35.0_f32).to_radians().sin_cos();
    let place = |x: f32, y: f32| center + egui::vec2(x * cos_t - y * sin_t, x * sin_t + y * cos_t);

    let mut pts = Vec::with_capacity(34);
    for i in 0..=18 {
        // Outer arc: from -a_out counter-clockwise around the left to +a_out.
        let t = i as f32 / 18.0;
        let angle = -a_out - (std::f32::consts::TAU - 2.0 * a_out) * t;
        pts.push(place(angle.cos() * r_out, angle.sin() * r_out));
    }
    for i in 1..=14 {
        // Inner arc: from +a_in clockwise back to -a_in (via left side of cutout).
        let t = i as f32 / 14.0;
        let angle = a_in + (std::f32::consts::TAU - 2.0 * a_in) * t;
        pts.push(place(d + angle.cos() * r_in, angle.sin() * r_in));
    }
    polyline(painter, &pts, stroke);
}

/// Checkmark glyph for selected menu entries.
pub fn check(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = pen(color);
    polyline(
        painter,
        &[
            center + egui::vec2(-4.0, 0.2),
            center + egui::vec2(-1.2, 3.2),
            center + egui::vec2(4.2, -3.2),
        ],
        stroke,
    );
}

/// Minimize line for the frameless window control bar.
pub fn minimize(painter: &Painter, center: Pos2, color: Color32) {
    let across = egui::vec2(5.0, 0.0);
    painter.line_segment(
        [center - across, center + across],
        Stroke::new(WINDOW_STROKE, color),
    );
}

/// Maximize square for the frameless window control bar.
pub fn maximize(painter: &Painter, center: Pos2, color: Color32) {
    painter.rect_stroke(
        Rect::from_center_size(center, egui::vec2(9.5, 9.5)),
        Rounding::same(1.5),
        Stroke::new(WINDOW_STROKE, color),
    );
}

/// Restore double-square for the frameless window control bar.
pub fn restore(painter: &Painter, center: Pos2, color: Color32, fill: Color32) {
    let stroke = Stroke::new(WINDOW_STROKE, color);
    let size = egui::vec2(8.0, 8.0);
    let off = egui::vec2(1.8, -1.8);
    painter.rect_stroke(
        Rect::from_center_size(center + off, size),
        Rounding::same(1.5),
        stroke,
    );
    let front = Rect::from_center_size(center - off, size);
    painter.rect_filled(front, Rounding::same(1.5), fill);
    painter.rect_stroke(front, Rounding::same(1.5), stroke);
}

/// Minimal geometric SodaMD brand mark matching `assets/icons/app.svg`:
/// paper squircle, fresh ice-blue `S` curve, and three rising soda bubbles.
pub fn brand_mark(painter: &Painter, rect: Rect, tokens: &Tokens) {
    let s = rect.width().min(rect.height());
    let rounding = Rounding::same(s * 0.22);
    let paper = style::color(tokens.colors.bg);
    let border = style::color(tokens.colors.paper_border);
    let accent = style::color(tokens.colors.accent);
    let bubble_mid = accent.linear_multiply(0.8);
    let bubble_light = accent.linear_multiply(0.5);

    painter.rect_filled(rect, rounding, paper);
    painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, border));

    let map = |x: f32, y: f32| egui::pos2(rect.left() + x * s / 256.0, rect.top() + y * s / 256.0);
    let cubic =
        |p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), out: &mut Vec<Pos2>| {
            let steps = 16;
            let start = if out.is_empty() { 0 } else { 1 };
            for i in start..=steps {
                let t = i as f32 / steps as f32;
                let mt = 1.0 - t;
                let x = mt.powi(3) * p0.0
                    + 3.0 * mt.powi(2) * t * p1.0
                    + 3.0 * mt * t.powi(2) * p2.0
                    + t.powi(3) * p3.0;
                let y = mt.powi(3) * p0.1
                    + 3.0 * mt.powi(2) * t * p1.1
                    + 3.0 * mt * t.powi(2) * p2.1
                    + t.powi(3) * p3.1;
                out.push(map(x, y));
            }
        };

    let mut points = Vec::with_capacity(49);
    cubic(
        (154.0, 84.0),
        (138.0, 64.0),
        (72.0, 64.0),
        (74.0, 104.0),
        &mut points,
    );
    cubic(
        (74.0, 104.0),
        (76.0, 138.0),
        (158.0, 134.0),
        (160.0, 170.0),
        &mut points,
    );
    cubic(
        (160.0, 170.0),
        (162.0, 212.0),
        (90.0, 212.0),
        (74.0, 188.0),
        &mut points,
    );

    let stroke_w = s * (27.0 / 256.0);
    polyline(painter, &points, Stroke::new(stroke_w, accent));
    let cap_r = stroke_w * 0.5;
    painter.circle_filled(points[0], cap_r, accent);
    painter.circle_filled(points[points.len() - 1], cap_r, accent);

    // Three rising soda bubbles in the top-right negative space.
    painter.circle_filled(map(186.0, 96.0), s * (11.5 / 256.0), bubble_mid);
    painter.circle_filled(map(204.0, 64.0), s * (7.5 / 256.0), bubble_light);
    painter.circle_stroke(
        map(176.0, 52.0),
        s * (5.5 / 256.0),
        Stroke::new((s * (2.2 / 256.0)).max(1.0), accent),
    );
}

#[cfg(test)]
mod tests {
    const EXPECTED_ICO_SIZES: [u16; 7] = [16, 24, 32, 48, 64, 128, 256];

    fn ico_sizes(bytes: &[u8]) -> Vec<u16> {
        let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        (0..count)
            .map(|i| {
                let w = bytes[6 + i * 16];
                if w == 0 { 256 } else { u16::from(w) }
            })
            .collect()
    }

    #[test]
    fn embedded_png_icons_decode_at_256px() {
        for (name, bytes) in [
            (
                "icon.png",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/icons/icon.png"
                ))
                .as_slice(),
            ),
            (
                "document.png",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/icons/document.png"
                ))
                .as_slice(),
            ),
        ] {
            let img = image::load_from_memory(bytes)
                .unwrap_or_else(|e| panic!("{name} failed to decode: {e}"));
            assert_eq!((img.width(), img.height()), (256, 256), "{name}");
        }
    }

    #[test]
    fn ico_files_contain_all_seven_standard_sizes() {
        for (name, bytes) in [
            (
                "icon.ico",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/icons/icon.ico"
                ))
                .as_slice(),
            ),
            (
                "document.ico",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/icons/document.ico"
                ))
                .as_slice(),
            ),
        ] {
            assert_eq!(ico_sizes(bytes), EXPECTED_ICO_SIZES, "{name}");
        }
    }
}
