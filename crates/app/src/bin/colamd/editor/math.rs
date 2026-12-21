//! TeX-subset math: parse, measure and paint formulas.
//!
//! The Markdown source stays in the buffer; a formula is drawn over its hidden
//! source by [`super::view`]. The subset covers what the embedded fonts can
//! show: symbols and Greek letters, superscripts and subscripts, fractions and
//! square roots. Whatever the parser cannot read leaves the source visible.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    Color32, FontFamily, FontId, Galley, Painter, Pos2, Rect, Ui, Vec2, pos2, vec2,
};

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
enum MathNode {
    Row(Vec<MathNode>),
    /// A run of glyphs; identifiers are italic, numbers and operators upright.
    Symbol {
        text: String,
        italic: bool,
        /// A binary operator: the row puts space around it.
        spaced: bool,
    },
    Fraction(Box<MathNode>, Box<MathNode>),
    Sqrt(Box<MathNode>),
    Script {
        base: Box<MathNode>,
        sup: Option<Box<MathNode>>,
        sub: Option<Box<MathNode>>,
    },
    /// Space in em.
    Space(f32),
}

/// One thing a formula paints, in formula-local coordinates: `y = 0` is the
/// formula's baseline.
#[derive(Debug, Clone)]
pub enum MathItem {
    Text { pos: Pos2, galley: Arc<Galley> },
    Rule { rect: Rect },
}

/// A formula's measured size and what to paint for it.
#[derive(Debug, Clone, Default)]
pub struct MathLayout {
    pub size: Vec2,
    /// The distance from the top of the box to the formula's baseline.
    pub baseline: f32,
    pub items: Vec<MathItem>,
}

/// Parses `tex` and measures it at `size` points.
///
/// Returns `None` when the formula cannot be read or has no visible width; the
/// caller then leaves the source text visible.
pub fn layout(ui: &Ui, tex: &str, size: f32, color: Color32) -> Option<MathLayout> {
    let node = parse(tex)?;
    let measured = measure(ui, &node, size, color);
    if measured.width <= 0.0 || measured.height() <= 0.0 {
        return None;
    }
    Some(MathLayout {
        size: vec2(measured.width, measured.height()),
        baseline: measured.ascent,
        items: measured.items,
    })
}

/// Paints `layout` with its top-left corner at `origin`.
pub fn paint(painter: &Painter, origin: Pos2, layout: &MathLayout, color: Color32) {
    // Items are baseline-relative; the box's origin is its top-left corner.
    let origin = origin + vec2(0.0, layout.baseline);
    for item in &layout.items {
        match item {
            MathItem::Text { pos, galley } => {
                painter.galley(origin + pos.to_vec2(), galley.clone(), color);
            }
            MathItem::Rule { rect } => {
                painter.rect_filled(rect.translate(origin.to_vec2()), 0.0, color);
            }
        }
    }
}

/// Parses a formula's TeX source.
fn parse(tex: &str) -> Option<MathNode> {
    let mut parser = Parser {
        chars: tex.chars().collect(),
        at: 0,
    };
    let node = parser.row(None)?;
    (parser.at == parser.chars.len()).then_some(node)
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    /// Reads atoms until `stop` (not consumed) or the end.
    fn row(&mut self, stop: Option<char>) -> Option<MathNode> {
        let mut nodes: Vec<MathNode> = Vec::new();
        while let Some(c) = self.peek() {
            if Some(c) == stop {
                break;
            }
            match c {
                '}' => return None,
                '^' | '_' => {
                    self.at += 1;
                    let arg = self.group()?;
                    let base = nodes.pop().unwrap_or(MathNode::Row(Vec::new()));
                    nodes.push(script(base, c == '^', arg));
                }
                _ => nodes.push(self.token()?),
            }
        }
        while matches!(nodes.first(), Some(MathNode::Space(_))) {
            nodes.remove(0);
        }
        while matches!(nodes.last(), Some(MathNode::Space(_))) {
            nodes.pop();
        }
        Some(match nodes.len() {
            1 => nodes.pop().expect("one node"),
            _ => MathNode::Row(nodes),
        })
    }

    /// One atom: a group, a command, or an ordinary character.
    fn token(&mut self) -> Option<MathNode> {
        let c = self.next()?;
        Some(match c {
            '{' => {
                let inner = self.row(Some('}'))?;
                if self.next() != Some('}') {
                    return None;
                }
                inner
            }
            '\\' => {
                let name = self.command_name();
                self.command(&name)?
            }
            '^' | '_' | '}' => return None,
            _ => self.ordinary(c),
        })
    }

    /// A command's argument: a braced row, or the single atom after it.
    fn group(&mut self) -> Option<MathNode> {
        if self.peek() == Some('{') {
            self.at += 1;
            let inner = self.row(Some('}'))?;
            if self.next() != Some('}') {
                return None;
            }
            Some(inner)
        } else {
            self.token()
        }
    }

    /// The name after a backslash: letters, or the single punctuation char.
    fn command_name(&mut self) -> String {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphabetic() {
                name.push(c);
                self.at += 1;
            } else {
                break;
            }
        }
        if name.is_empty()
            && let Some(c) = self.next()
        {
            name.push(c);
        }
        name
    }

    /// Builds the node of the command `name`; its arguments are read here.
    fn command(&mut self, name: &str) -> Option<MathNode> {
        Some(match name {
            "frac" => {
                let numerator = self.group()?;
                let denominator = self.group()?;
                MathNode::Fraction(Box::new(numerator), Box::new(denominator))
            }
            // An optional root index is not typeset yet; leave the source visible.
            "sqrt" if self.peek() == Some('[') => return None,
            "sqrt" => MathNode::Sqrt(Box::new(self.group()?)),
            "text" | "mathrm" | "operatorname" => upright(self.group()?),
            "mathbf" | "boldsymbol" | "mathit" => self.group()?,
            // Environments need multi-line/column layout, which this subset lacks.
            "begin" | "end" => return None,
            "left" | "right" => MathNode::Space(0.0),
            "," | ";" | ":" | " " => MathNode::Space(0.2),
            "quad" => MathNode::Space(1.0),
            "qquad" => MathNode::Space(2.0),
            "!" => MathNode::Space(-0.1),
            "\\" => MathNode::Space(0.5),
            _ => match symbol(name) {
                Some((text, italic)) => MathNode::Symbol {
                    text: text.to_owned(),
                    italic,
                    spaced: false,
                },
                // An unknown command keeps its name: the formula stays
                // readable instead of falling back to raw TeX.
                None => MathNode::Symbol {
                    text: name.to_owned(),
                    italic: false,
                    spaced: false,
                },
            },
        })
    }

    /// A character outside a command: digits join, letters are identifiers.
    fn ordinary(&mut self, c: char) -> MathNode {
        if c.is_ascii_digit() {
            let mut text = String::from(c);
            while let Some(next) = self.peek() {
                let decimal = next == '.'
                    && self
                        .chars
                        .get(self.at + 1)
                        .is_some_and(|after| after.is_ascii_digit());
                if !next.is_ascii_digit() && !decimal {
                    break;
                }
                text.push(next);
                self.at += 1;
            }
            return MathNode::Symbol {
                text,
                italic: false,
                spaced: false,
            };
        }
        match c {
            ' ' | '\t' | '\n' | '\r' => MathNode::Space(0.2),
            '~' => MathNode::Space(0.3),
            '+' | '-' | '=' | '<' | '>' => MathNode::Symbol {
                text: c.to_string(),
                italic: false,
                spaced: true,
            },
            _ => MathNode::Symbol {
                text: c.to_string(),
                italic: c.is_ascii_alphabetic(),
                spaced: false,
            },
        }
    }
}

/// Attaches a superscript or subscript to `base`.
fn script(base: MathNode, superscript: bool, arg: MathNode) -> MathNode {
    match base {
        MathNode::Script { base, sup, sub } => {
            if superscript {
                MathNode::Script {
                    base,
                    sup: Some(Box::new(arg)),
                    sub,
                }
            } else {
                MathNode::Script {
                    base,
                    sup,
                    sub: Some(Box::new(arg)),
                }
            }
        }
        other if superscript => MathNode::Script {
            base: Box::new(other),
            sup: Some(Box::new(arg)),
            sub: None,
        },
        other => MathNode::Script {
            base: Box::new(other),
            sup: None,
            sub: Some(Box::new(arg)),
        },
    }
}

/// Makes every identifier upright, for `\text`, `\mathrm` and friends.
fn upright(node: MathNode) -> MathNode {
    match node {
        MathNode::Row(children) => MathNode::Row(children.into_iter().map(upright).collect()),
        MathNode::Symbol { text, spaced, .. } => MathNode::Symbol {
            text,
            italic: false,
            spaced,
        },
        MathNode::Fraction(numerator, denominator) => MathNode::Fraction(
            Box::new(upright(*numerator)),
            Box::new(upright(*denominator)),
        ),
        MathNode::Sqrt(arg) => MathNode::Sqrt(Box::new(upright(*arg))),
        MathNode::Script { base, sup, sub } => MathNode::Script {
            base: Box::new(upright(*base)),
            sup: sup.map(|node| Box::new(upright(*node))),
            sub: sub.map(|node| Box::new(upright(*node))),
        },
        other => other,
    }
}

/// The glyphs and whether they are italic for a TeX command name.
fn symbol(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        // Lowercase Greek is italic in TeX math; uppercase is upright.
        "alpha" => ("α", true),
        "beta" => ("β", true),
        "gamma" => ("γ", true),
        "delta" => ("δ", true),
        "epsilon" | "varepsilon" => ("ε", true),
        "zeta" => ("ζ", true),
        "eta" => ("η", true),
        "theta" => ("θ", true),
        "vartheta" => ("ϑ", true),
        "iota" => ("ι", true),
        "kappa" => ("κ", true),
        "lambda" => ("λ", true),
        "mu" => ("μ", true),
        "nu" => ("ν", true),
        "xi" => ("ξ", true),
        "pi" => ("π", true),
        "rho" => ("ρ", true),
        "sigma" => ("σ", true),
        "tau" => ("τ", true),
        "upsilon" => ("υ", true),
        "phi" | "varphi" => ("φ", true),
        "chi" => ("χ", true),
        "psi" => ("ψ", true),
        "omega" => ("ω", true),
        "Gamma" => ("Γ", false),
        "Delta" => ("Δ", false),
        "Theta" => ("Θ", false),
        "Lambda" => ("Λ", false),
        "Xi" => ("Ξ", false),
        "Pi" => ("Π", false),
        "Sigma" => ("Σ", false),
        "Upsilon" => ("Υ", false),
        "Phi" => ("Φ", false),
        "Psi" => ("Ψ", false),
        "Omega" => ("Ω", false),
        "pm" => ("±", false),
        "mp" => ("∓", false),
        "times" => ("×", false),
        "div" => ("÷", false),
        "cdot" => ("·", false),
        "ast" => ("∗", false),
        "star" => ("⋆", false),
        "le" | "leq" => ("≤", false),
        "ge" | "geq" => ("≥", false),
        "ne" | "neq" => ("≠", false),
        "approx" => ("≈", false),
        "sim" => ("∼", false),
        "equiv" => ("≡", false),
        "propto" => ("∝", false),
        "infty" => ("∞", false),
        "partial" => ("∂", false),
        "nabla" => ("∇", false),
        "sum" => ("∑", false),
        "prod" => ("∏", false),
        "int" => ("∫", false),
        "oint" => ("∮", false),
        "to" | "rightarrow" => ("→", false),
        "leftarrow" => ("←", false),
        "Rightarrow" => ("⇒", false),
        "Leftarrow" => ("⇐", false),
        "leftrightarrow" => ("↔", false),
        "mapsto" => ("↦", false),
        "in" => ("∈", false),
        "notin" => ("∉", false),
        "ni" => ("∋", false),
        "subset" => ("⊂", false),
        "subseteq" => ("⊆", false),
        "supset" => ("⊃", false),
        "supseteq" => ("⊇", false),
        "cup" => ("∪", false),
        "cap" => ("∩", false),
        "emptyset" => ("∅", false),
        "forall" => ("∀", false),
        "exists" => ("∃", false),
        "neg" => ("¬", false),
        "land" => ("∧", false),
        "lor" => ("∨", false),
        "setminus" => ("∖", false),
        "ldots" => ("…", false),
        "cdots" => ("⋯", false),
        "prime" => ("′", false),
        "degree" => ("°", false),
        "angle" => ("∠", false),
        "perp" => ("⊥", false),
        "parallel" => ("∥", false),
        "oplus" => ("⊕", false),
        "otimes" => ("⊗", false),
        "hbar" => ("ℏ", false),
        "ell" => ("ℓ", false),
        "Re" => ("ℜ", false),
        "Im" => ("ℑ", false),
        "aleph" => ("ℵ", false),
        "circ" => ("∘", false),
        "bullet" => ("•", false),
        "lbrace" | "{" => ("{", false),
        "rbrace" | "}" => ("}", false),
        "langle" => ("⟨", false),
        "rangle" => ("⟩", false),
        "vert" | "|" => ("|", false),
        "lvert" => ("|", false),
        "rvert" => ("|", false),
        "lVert" => ("‖", false),
        "rVert" => ("‖", false),
        "lfloor" => ("⌊", false),
        "rfloor" => ("⌋", false),
        "lceil" => ("⌈", false),
        "rceil" => ("⌉", false),
        "$" => ("$", false),
        "%" => ("%", false),
        "&" => ("&", false),
        "#" => ("#", false),
        "_" => ("_", false),
        _ => return None,
    })
}

/// A measured piece of a formula, in local coordinates around its baseline.
struct Measured {
    width: f32,
    ascent: f32,
    descent: f32,
    items: Vec<MathItem>,
}

impl Measured {
    fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    fn translate(&mut self, dx: f32, dy: f32) {
        for item in &mut self.items {
            match item {
                MathItem::Text { pos, .. } => *pos += vec2(dx, dy),
                MathItem::Rule { rect } => *rect = rect.translate(vec2(dx, dy)),
            }
        }
    }
}

fn measure(ui: &Ui, node: &MathNode, size: f32, color: Color32) -> Measured {
    match node {
        MathNode::Row(children) => {
            let mut width = 0.0f32;
            let mut ascent = 0.0f32;
            let mut descent = 0.0f32;
            let mut items = Vec::new();
            for (index, child) in children.iter().enumerate() {
                if let MathNode::Space(em) = child {
                    width = (width + em * size).max(0.0);
                    continue;
                }
                let mut part = measure(ui, child, size, color);
                let pad = if spaced(child) && index + 1 < children.len() {
                    size * 0.12
                } else {
                    0.0
                };
                part.translate(width + pad, 0.0);
                width += pad + part.width;
                ascent = ascent.max(part.ascent);
                descent = descent.max(part.descent);
                items.extend(part.items);
            }
            Measured {
                width,
                ascent,
                descent,
                items,
            }
        }
        MathNode::Space(em) => Measured {
            width: (em * size).max(0.0),
            ascent: 0.0,
            descent: 0.0,
            items: Vec::new(),
        },
        MathNode::Symbol { text, italic, .. } => {
            let galley = text_galley(ui, text, size, color, *italic);
            let (ascent, descent) = metrics(&galley);
            Measured {
                width: galley.size().x,
                ascent,
                descent,
                items: vec![MathItem::Text {
                    pos: pos2(0.0, -ascent),
                    galley,
                }],
            }
        }
        MathNode::Fraction(numerator, denominator) => {
            let axis = size * 0.28;
            let gap = size * 0.1;
            let rule = (size * 0.05).max(1.0);
            let mut numerator = measure(ui, numerator, size * 0.92, color);
            let mut denominator = measure(ui, denominator, size * 0.92, color);
            let width = numerator.width.max(denominator.width) + size * 0.25;
            numerator.translate(
                (width - numerator.width) / 2.0,
                -(axis + gap + numerator.descent),
            );
            denominator.translate(
                (width - denominator.width) / 2.0,
                -axis + gap + denominator.ascent,
            );
            let ascent = axis + gap + numerator.ascent + numerator.descent;
            let descent = -axis + gap + denominator.ascent + denominator.descent;
            let mut items = numerator.items;
            items.extend(denominator.items);
            items.push(MathItem::Rule {
                rect: Rect::from_min_size(
                    pos2(size * 0.05, -axis - rule / 2.0),
                    vec2(width - size * 0.1, rule),
                ),
            });
            Measured {
                width,
                ascent,
                descent,
                items,
            }
        }
        MathNode::Sqrt(arg) => {
            let mut inner = measure(ui, arg, size, color);
            let pad = size * 0.12;
            let target = inner.height() + pad;
            // The radical glyph is scaled so it spans the radicand.
            let probe = text_galley(ui, "√", size, color, false);
            let (probe_ascent, probe_descent) = metrics(&probe);
            let ratio = ((probe_ascent + probe_descent) / size).max(0.01);
            let radical_size = (target / ratio).clamp(size * 0.8, size * 4.0);
            let radical = text_galley(ui, "√", radical_size, color, false);
            let (_, radical_descent) = metrics(&radical);
            let glyph_width = radical.size().x * 0.8;
            inner.translate(glyph_width, 0.0);
            let width = glyph_width + inner.width;
            let ascent = inner.ascent + pad;
            let descent = inner.descent.max(radical_descent);
            let mut items = vec![MathItem::Text {
                pos: pos2(0.0, inner.descent - radical_descent),
                galley: radical,
            }];
            items.extend(inner.items);
            items.push(MathItem::Rule {
                rect: Rect::from_min_size(
                    pos2(glyph_width * 0.8, -ascent),
                    vec2(width - glyph_width * 0.8, (size * 0.05).max(1.0)),
                ),
            });
            Measured {
                width,
                ascent,
                descent,
                items,
            }
        }
        MathNode::Script { base, sup, sub } => {
            let base = measure(ui, base, size, color);
            let (base_width, base_ascent, base_descent) = (base.width, base.ascent, base.descent);
            let script_size = size * 0.7;
            let sup = sup
                .as_ref()
                .map(|node| measure(ui, node, script_size, color));
            let sub = sub
                .as_ref()
                .map(|node| measure(ui, node, script_size, color));
            let script_width = sup
                .as_ref()
                .map_or(0.0, |sup| sup.width)
                .max(sub.as_ref().map_or(0.0, |sub| sub.width));
            let gap = size * 0.05;
            let mut ascent = base_ascent;
            let mut descent = base_descent;
            let mut items = base.items;
            if let Some(mut sup) = sup {
                let dy = -(base_ascent * 0.5).max(size * 0.4) - sup.descent;
                sup.translate(base_width + gap, dy);
                ascent = ascent.max(sup.ascent - dy);
                items.extend(sup.items);
            }
            if let Some(mut sub) = sub {
                let dy = (base_descent * 0.5).max(size * 0.1) + sub.ascent;
                sub.translate(base_width + gap, dy);
                descent = descent.max(sub.descent + dy);
                items.extend(sub.items);
            }
            Measured {
                width: base_width + script_width + gap,
                ascent,
                descent,
                items,
            }
        }
    }
}

/// Whether a node is a binary operator that wants space around it.
fn spaced(node: &MathNode) -> bool {
    matches!(node, MathNode::Symbol { spaced: true, .. })
}

/// A one-line galley of `text` in the UI font.
fn text_galley(ui: &Ui, text: &str, size: f32, color: Color32, italic: bool) -> Arc<Galley> {
    let format = TextFormat {
        font_id: FontId::new(size, FontFamily::Proportional),
        color,
        italics: italic,
        ..Default::default()
    };
    ui.fonts(|fonts| fonts.layout_job(LayoutJob::single_section(text.to_owned(), format)))
}

/// The ascent and descent of a single-line galley.
fn metrics(galley: &Galley) -> (f32, f32) {
    let height = galley.size().y;
    let ascent = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .map_or(height * 0.8, |glyph| glyph.font_ascent)
        .min(height);
    (ascent, (height - ascent).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::{MathNode, parse};

    #[test]
    fn parses_fraction_and_scripts() {
        assert!(matches!(
            parse(r"\frac{a}{b}"),
            Some(MathNode::Fraction(..))
        ));
        assert!(matches!(
            parse("x^2"),
            Some(MathNode::Script { sup: Some(_), .. })
        ));
        assert!(matches!(
            parse("x_i^2"),
            Some(MathNode::Script {
                sup: Some(_),
                sub: Some(_),
                ..
            })
        ));
        assert!(matches!(parse(r"\sqrt{x}"), Some(MathNode::Sqrt(_))));
    }

    #[test]
    fn greek_commands_become_symbols() {
        let Some(MathNode::Row(nodes)) = parse(r"\alpha + \beta") else {
            panic!("expected a row");
        };
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node, MathNode::Symbol { text, .. } if text == "α")),
            "{nodes:?}"
        );
    }

    #[test]
    fn text_commands_are_upright() {
        let Some(MathNode::Row(nodes)) = parse(r"\text{if}") else {
            panic!("expected a row");
        };
        assert!(
            nodes
                .iter()
                .all(|node| matches!(node, MathNode::Symbol { italic: false, .. })),
            "{nodes:?}"
        );
    }

    #[test]
    fn unknown_commands_keep_their_name() {
        assert_eq!(
            parse(r"\foo"),
            Some(MathNode::Symbol {
                text: "foo".to_owned(),
                italic: false,
                spaced: false,
            })
        );
    }

    #[test]
    fn unbalanced_groups_do_not_parse() {
        assert_eq!(parse(r"\frac{a}{b"), None);
        assert_eq!(parse("a}"), None);
        assert_eq!(parse("x^"), None);
    }

    #[test]
    fn environments_do_not_parse() {
        assert_eq!(parse(r"\begin{aligned}a&=b\end{aligned}"), None);
        assert_eq!(parse(r"\begin{matrix}1&2\end{matrix}"), None);
    }

    #[test]
    fn sqrt_with_index_does_not_parse_as_a_square_root() {
        assert_eq!(parse(r"\sqrt[3]{x}"), None);
    }

    #[test]
    fn carriage_returns_are_whitespace() {
        let Some(MathNode::Row(nodes)) = parse("a\r\nb") else {
            panic!("expected a row");
        };
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node, MathNode::Symbol { text, .. } if text == "a"))
        );
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node, MathNode::Symbol { text, .. } if text == "b"))
        );
        assert!(
            nodes
                .iter()
                .all(|node| !matches!(node, MathNode::Symbol { text, .. } if text.contains('\r'))),
            "{nodes:?}"
        );
    }

    #[test]
    fn left_and_right_commands_are_invisible() {
        let Some(MathNode::Row(nodes)) = parse(r"\left( \frac{a}{b} \right)") else {
            panic!("expected a row");
        };
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node, MathNode::Symbol { text, .. } if text == "("))
        );
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node, MathNode::Symbol { text, .. } if text == ")"))
        );
        assert!(
            nodes.iter().all(
                |node| !matches!(node, MathNode::Symbol { text, .. } if text == "left" || text == "right")
            ),
            "{nodes:?}"
        );
    }
}
