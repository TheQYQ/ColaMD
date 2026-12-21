//! TeX-subset math: parse, measure and paint formulas.
//!
//! The Markdown source stays in the buffer; a formula is drawn over its hidden
//! source by [`super::view`]. The subset covers what the embedded fonts can
//! show: symbols and Greek letters, superscripts and subscripts, fractions and
//! square roots. Whatever the parser cannot read leaves the source visible.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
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
        style: GlyphStyle,
        /// A binary operator: the row puts space around it.
        spaced: bool,
    },
    /// A named operator such as `\sin`; spaced as a thin-space operator.
    Operator(String),
    Fraction(Box<MathNode>, Box<MathNode>),
    Sqrt(Box<MathNode>),
    SqrtIndex {
        arg: Box<MathNode>,
        index: Box<MathNode>,
    },
    Script {
        base: Box<MathNode>,
        sup: Option<Box<MathNode>>,
        sub: Option<Box<MathNode>>,
    },
    Overline {
        body: Box<MathNode>,
        under: bool,
    },
    Accent {
        body: Box<MathNode>,
        glyph: &'static str,
    },
    Binom {
        top: Box<MathNode>,
        bottom: Box<MathNode>,
    },
    Environment {
        kind: EnvKind,
        rows: Vec<Vec<MathNode>>,
        /// Extra row spacing (in em) attached to each `\\`, indexed by row.
        row_gaps: Vec<f32>,
    },
    /// Space in em.
    Space(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GlyphStyle {
    italic: bool,
    bold: bool,
    mono: bool,
}

impl GlyphStyle {
    const UPRIGHT: Self = Self {
        italic: false,
        bold: false,
        mono: false,
    };
    const ITALIC: Self = Self {
        italic: true,
        bold: false,
        mono: false,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EnvKind {
    Matrix {
        left: Option<&'static str>,
        right: Option<&'static str>,
        small: bool,
    },
    Cases,
    Aligned,
    Gathered,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ColumnAlign {
    Left,
    Center,
    Right,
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
    parse_fragment(tex, Rc::new(RefCell::new(MacroEnv::default())), 0)
}

fn parse_fragment(tex: &str, env: Rc<RefCell<MacroEnv>>, depth: usize) -> Option<MathNode> {
    let mut parser = Parser {
        chars: tex.chars().collect(),
        at: 0,
        env,
        depth,
    };
    let node = parser.row(None)?;
    (parser.at == parser.chars.len()).then_some(node)
}

const MAX_NESTING: usize = 128;
const MAX_MACRO_DEPTH: usize = 32;
const MAX_MACRO_EXPANSIONS: usize = 256;
const MAX_EXPANDED_CHARS: usize = 32_768;

#[derive(Debug, Clone, Default)]
struct MacroEnv {
    macros: HashMap<String, MacroDef>,
    depth: usize,
    expansions: usize,
    expanded_chars: usize,
}

#[derive(Debug, Clone)]
struct MacroDef {
    params: u8,
    default: Option<String>,
    body: String,
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    env: Rc<RefCell<MacroEnv>>,
    depth: usize,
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
        if self.depth >= MAX_NESTING {
            return None;
        }
        self.depth += 1;
        let result = self.row_inner(stop);
        self.depth -= 1;
        result
    }

    fn row_inner(&mut self, stop: Option<char>) -> Option<MathNode> {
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
                '\\' => {
                    let (name, after) = command_at(&self.chars, self.at);
                    if matches!(name.as_str(), "newcommand" | "renewcommand" | "def") {
                        self.at = after;
                        self.macro_definition(&name)?;
                        continue;
                    }
                    nodes.push(self.token()?);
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
        self.skip_spaces();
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
        if self.depth >= MAX_NESTING {
            return None;
        }
        self.depth += 1;
        let result = self.command_inner(name);
        self.depth -= 1;
        result
    }

    fn command_inner(&mut self, name: &str) -> Option<MathNode> {
        let definition = self.env.borrow().macros.get(name).cloned();
        if let Some(def) = definition {
            return self.expand_macro(&def);
        }
        Some(match name {
            "frac" => {
                let numerator = self.group()?;
                let denominator = self.group()?;
                MathNode::Fraction(Box::new(numerator), Box::new(denominator))
            }
            "binom" | "dbinom" | "tbinom" => {
                let top = self.group()?;
                let bottom = self.group()?;
                MathNode::Binom {
                    top: Box::new(top),
                    bottom: Box::new(bottom),
                }
            }
            "sqrt" => {
                let save = self.at;
                self.skip_spaces();
                if self.peek() == Some('[') {
                    let raw = self.take_raw_delimited('[', ']')?;
                    let index = parse_fragment(&raw, Rc::clone(&self.env), self.depth)?;
                    let arg = self.group()?;
                    MathNode::SqrtIndex {
                        arg: Box::new(arg),
                        index: Box::new(index),
                    }
                } else {
                    self.at = save;
                    MathNode::Sqrt(Box::new(self.group()?))
                }
            }
            "overline" | "underline" => {
                let body = self.group()?;
                MathNode::Overline {
                    body: Box::new(body),
                    under: name == "underline",
                }
            }
            "hat" | "widehat" => self.accent("ˆ")?,
            "bar" => self.accent("¯")?,
            "vec" => self.accent("→")?,
            "tilde" | "widetilde" => self.accent("˜")?,
            "dot" => self.accent("˙")?,
            "ddot" => self.accent("¨")?,
            "check" => self.accent("ˇ")?,
            "breve" => self.accent("˘")?,
            "acute" => self.accent("´")?,
            "grave" => self.accent("`")?,
            "text" | "mathrm" | "operatorname" | "mathsf" => restyle(self.group()?, upright_style),
            "mathbf" => restyle(self.group()?, bold_upright_style),
            "mathbb" => restyle(self.group()?, blackboard_style),
            "mathcal" => restyle(self.group()?, script_style),
            "mathit" => restyle(self.group()?, italic_style),
            "boldsymbol" => restyle(self.group()?, bold_style),
            "mathtt" => restyle(self.group()?, mono_style),
            "begin" => {
                let raw = self.read_raw_group()?;
                let env_name = raw.trim();
                let kind = environment_kind(env_name)?;
                if matches!(env_name, "alignedat" | "alignat" | "alignat*") {
                    let columns: usize = self.read_raw_group()?.trim().parse().ok()?;
                    if !(1..=9).contains(&columns) {
                        return None;
                    }
                }
                self.parse_environment(env_name, kind)?
            }
            "end" => return None,
            "left" | "right" => {
                let save = self.at;
                self.skip_spaces();
                if self.peek() == Some('.') {
                    self.at += 1;
                } else {
                    self.at = save;
                }
                MathNode::Space(0.0)
            }
            "," | ";" | ":" | " " => MathNode::Space(0.2),
            "quad" => MathNode::Space(1.0),
            "qquad" => MathNode::Space(2.0),
            "!" => MathNode::Space(-0.1),
            "\\" => MathNode::Space(0.5),
            _ if is_operator(name) => MathNode::Operator(name.to_owned()),
            _ => match symbol(name) {
                Some((text, italic)) => MathNode::Symbol {
                    text: text.to_owned(),
                    style: if italic {
                        GlyphStyle::ITALIC
                    } else {
                        GlyphStyle::UPRIGHT
                    },
                    spaced: false,
                },
                // An unknown command keeps its name: the formula stays
                // readable instead of falling back to raw TeX.
                None => MathNode::Symbol {
                    text: name.to_owned(),
                    style: GlyphStyle::UPRIGHT,
                    spaced: false,
                },
            },
        })
    }

    fn accent(&mut self, glyph: &'static str) -> Option<MathNode> {
        Some(MathNode::Accent {
            body: Box::new(self.group()?),
            glyph,
        })
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// Reads a balanced, raw group including the surrounding delimiters.
    fn take_raw_delimited(&mut self, open: char, close: char) -> Option<String> {
        if self.peek() != Some(open) {
            return None;
        }
        self.at += 1;
        let mut depth = 1usize;
        let mut out = String::new();
        while let Some(c) = self.next() {
            if c == '\\' {
                out.push(c);
                if let Some(next) = self.next() {
                    out.push(next);
                }
                continue;
            }
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return Some(out);
                }
            }
            out.push(c);
        }
        None
    }

    fn read_raw_group(&mut self) -> Option<String> {
        self.skip_spaces();
        self.take_raw_delimited('{', '}')
    }

    /// Reads one undelimited macro argument as raw TeX.
    fn read_macro_argument(&mut self) -> Option<String> {
        self.skip_spaces();
        match self.peek()? {
            '{' => self.take_raw_delimited('{', '}'),
            '}' => None,
            '\\' => {
                let (name, after) = command_at(&self.chars, self.at);
                if name.is_empty() {
                    return None;
                }
                self.at = after;
                Some(format!("\\{name}"))
            }
            c => {
                self.at += 1;
                Some(c.to_string())
            }
        }
    }

    /// Reads `\newcommand`, `\renewcommand` or `\def`; the command name has
    /// already been consumed.
    fn macro_definition(&mut self, command: &str) -> Option<()> {
        let mut params = 0u8;
        let mut default = None;
        let (name, body);
        if command == "def" {
            self.skip_spaces();
            if self.next() != Some('\\') {
                return None;
            }
            name = self.command_name();
            if name.is_empty() {
                return None;
            }
            let mut expected = 1u8;
            loop {
                match self.peek()? {
                    '{' => break,
                    c if c.is_whitespace() => self.at += 1,
                    '#' => {
                        self.at += 1;
                        let digit = self.next()?.to_digit(10)? as u8;
                        if digit != expected || digit > 9 {
                            return None;
                        }
                        params = digit;
                        expected += 1;
                    }
                    _ => return None,
                }
            }
            body = self.read_raw_group()?;
        } else {
            self.skip_spaces();
            if self.peek() == Some('*') {
                self.at += 1;
                self.skip_spaces();
            }
            name = if self.peek() == Some('{') {
                let raw = self.take_raw_delimited('{', '}')?;
                let rest = raw.trim().strip_prefix('\\')?;
                let mut chars = rest.chars();
                let mut name = String::new();
                for c in chars.by_ref() {
                    if c.is_alphabetic() {
                        name.push(c);
                    } else if name.is_empty() {
                        name.push(c);
                        break;
                    } else {
                        return None;
                    }
                }
                if name.is_empty() || chars.next().is_some() {
                    return None;
                }
                name
            } else if self.peek() == Some('\\') {
                self.at += 1;
                let name = self.command_name();
                if name.is_empty() {
                    return None;
                }
                name
            } else {
                return None;
            };
            self.skip_spaces();
            if self.peek() == Some('[') {
                let count = self.take_raw_delimited('[', ']')?;
                params = count.trim().parse().ok()?;
                if params > 9 {
                    return None;
                }
                self.skip_spaces();
                if self.peek() == Some('[') {
                    if params == 0 {
                        return None;
                    }
                    default = Some(self.take_raw_delimited('[', ']')?);
                }
            }
            body = self.read_raw_group()?;
        }
        validate_macro_body(&body, params)?;
        self.env.borrow_mut().macros.insert(
            name,
            MacroDef {
                params,
                default,
                body,
            },
        );
        Some(())
    }

    /// Expands a macro into a parsed node, sharing the recursion and size
    /// budgets of the defining parser.
    fn expand_macro(&mut self, def: &MacroDef) -> Option<MathNode> {
        let mut args: Vec<String> = Vec::with_capacity(def.params as usize);
        if def.params > 0 {
            self.skip_spaces();
            if self.peek() == Some('[') && def.default.is_some() {
                args.push(self.take_raw_delimited('[', ']')?);
            } else if let Some(default) = &def.default {
                args.push(default.clone());
            }
        }
        while args.len() < def.params as usize {
            args.push(self.read_macro_argument()?);
        }
        let budget = {
            let state = self.env.borrow();
            if state.depth >= MAX_MACRO_DEPTH || state.expansions >= MAX_MACRO_EXPANSIONS {
                return None;
            }
            MAX_EXPANDED_CHARS.checked_sub(state.expanded_chars)?
        };
        let expanded = expand_macro_body(&def.body, &args, budget)?;
        let expanded_chars = expanded.chars().count();
        let env = Rc::clone(&self.env);
        {
            let mut state = env.borrow_mut();
            if state.depth >= MAX_MACRO_DEPTH
                || state.expansions >= MAX_MACRO_EXPANSIONS
                || state.expanded_chars + expanded_chars > MAX_EXPANDED_CHARS
            {
                return None;
            }
            state.depth += 1;
            state.expansions += 1;
            state.expanded_chars += expanded_chars;
        }
        let mut parser = Parser {
            chars: expanded.chars().collect(),
            at: 0,
            env: Rc::clone(&env),
            depth: self.depth,
        };
        let node = parser.row(None);
        let result = match node {
            Some(node) if parser.at == parser.chars.len() => Some(node),
            _ => None,
        };
        env.borrow_mut().depth -= 1;
        result
    }

    /// Parses the body of an environment after `\begin{name}`; the closing
    /// `\end{name}` is consumed here.
    fn parse_environment(&mut self, name: &str, kind: EnvKind) -> Option<MathNode> {
        let (raw_rows, mut row_gaps) = self.collect_environment(name)?;
        let mut rows = Vec::with_capacity(raw_rows.len());
        for raw_row in raw_rows {
            let mut row = Vec::with_capacity(raw_row.len());
            for cell in raw_row {
                row.push(parse_fragment(&cell, Rc::clone(&self.env), self.depth)?);
            }
            rows.push(row);
        }
        row_gaps.truncate(rows.len().saturating_sub(1));
        Some(MathNode::Environment {
            kind,
            rows,
            row_gaps,
        })
    }

    /// Splits an environment body at top-level `&` and `\\`, leaving nested
    /// environments and brace groups alone.
    fn collect_environment(&mut self, name: &str) -> Option<(Vec<Vec<String>>, Vec<f32>)> {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut row: Vec<String> = Vec::new();
        let mut row_gaps: Vec<f32> = Vec::new();
        let mut cell_start = self.at;
        let mut brace_depth = 0usize;
        let mut nested: Vec<String> = Vec::new();
        loop {
            let pos = self.at;
            let c = *self.chars.get(pos)?;
            match c {
                '\\' => {
                    let (command, after) = command_at(&self.chars, pos);
                    if command == "begin" || command == "end" {
                        self.at = after;
                        let raw = self.read_raw_group()?;
                        let nested_name = raw.trim().to_owned();
                        if command == "begin" {
                            nested.push(nested_name);
                            continue;
                        }
                        match nested.pop() {
                            Some(open) if open == nested_name => continue,
                            Some(_) => return None,
                            None => {
                                if nested_name != name || brace_depth != 0 {
                                    return None;
                                }
                                let cell: String = self.chars[cell_start..pos].iter().collect();
                                if !(cell.trim().is_empty() && row.is_empty() && !rows.is_empty()) {
                                    row.push(cell);
                                    rows.push(std::mem::take(&mut row));
                                }
                                return Some((rows, row_gaps));
                            }
                        }
                    }
                    if command == "\\" && brace_depth == 0 && nested.is_empty() {
                        let cell: String = self.chars[cell_start..pos].iter().collect();
                        row.push(cell);
                        rows.push(std::mem::take(&mut row));
                        self.at = after;
                        self.skip_spaces();
                        if self.peek() == Some('*') {
                            self.at += 1;
                            self.skip_spaces();
                        }
                        let mut extra = 0.0;
                        if self.peek() == Some('[') {
                            let raw = self.take_raw_delimited('[', ']')?;
                            extra = parse_row_gap(&raw)?;
                        }
                        row_gaps.push(extra);
                        cell_start = self.at;
                        continue;
                    }
                    self.at = after;
                    continue;
                }
                '{' => {
                    brace_depth += 1;
                    self.at += 1;
                }
                '}' => {
                    brace_depth = brace_depth.checked_sub(1)?;
                    self.at += 1;
                }
                '&' if brace_depth == 0 && nested.is_empty() => {
                    let cell: String = self.chars[cell_start..pos].iter().collect();
                    row.push(cell);
                    self.at += 1;
                    cell_start = self.at;
                }
                _ => self.at += 1,
            }
        }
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
                style: GlyphStyle::UPRIGHT,
                spaced: false,
            };
        }
        match c {
            ' ' | '\t' | '\n' | '\r' => MathNode::Space(0.2),
            '~' => MathNode::Space(0.3),
            '+' | '-' | '=' | '<' | '>' => MathNode::Symbol {
                text: c.to_string(),
                style: GlyphStyle::UPRIGHT,
                spaced: true,
            },
            _ => MathNode::Symbol {
                text: c.to_string(),
                style: if c.is_ascii_alphabetic() {
                    GlyphStyle::ITALIC
                } else {
                    GlyphStyle::UPRIGHT
                },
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

fn upright_style(style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: false,
        ..style
    }
}

fn bold_upright_style(style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: false,
        bold: true,
        ..style
    }
}

fn bold_style(style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        bold: true,
        ..style
    }
}

fn italic_style(style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: true,
        ..style
    }
}

fn mono_style(style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: false,
        mono: true,
        ..style
    }
}

fn script_style(_style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: true,
        bold: false,
        mono: false,
    }
}

/// The embedded fonts have no blackboard-bold glyphs; upright bold is the
/// closest available approximation.
fn blackboard_style(_style: GlyphStyle) -> GlyphStyle {
    GlyphStyle {
        italic: false,
        bold: true,
        mono: false,
    }
}

/// Applies a text-style transform to every symbol, including nested nodes.
fn restyle(node: MathNode, transform: fn(GlyphStyle) -> GlyphStyle) -> MathNode {
    match node {
        MathNode::Row(children) => MathNode::Row(
            children
                .into_iter()
                .map(|child| restyle(child, transform))
                .collect(),
        ),
        MathNode::Symbol {
            text,
            style,
            spaced,
        } => MathNode::Symbol {
            text,
            style: transform(style),
            spaced,
        },
        MathNode::Fraction(numerator, denominator) => MathNode::Fraction(
            Box::new(restyle(*numerator, transform)),
            Box::new(restyle(*denominator, transform)),
        ),
        MathNode::Sqrt(arg) => MathNode::Sqrt(Box::new(restyle(*arg, transform))),
        MathNode::SqrtIndex { arg, index } => MathNode::SqrtIndex {
            arg: Box::new(restyle(*arg, transform)),
            index: Box::new(restyle(*index, transform)),
        },
        MathNode::Script { base, sup, sub } => MathNode::Script {
            base: Box::new(restyle(*base, transform)),
            sup: sup.map(|node| Box::new(restyle(*node, transform))),
            sub: sub.map(|node| Box::new(restyle(*node, transform))),
        },
        MathNode::Overline { body, under } => MathNode::Overline {
            body: Box::new(restyle(*body, transform)),
            under,
        },
        MathNode::Accent { body, glyph } => MathNode::Accent {
            body: Box::new(restyle(*body, transform)),
            glyph,
        },
        MathNode::Binom { top, bottom } => MathNode::Binom {
            top: Box::new(restyle(*top, transform)),
            bottom: Box::new(restyle(*bottom, transform)),
        },
        MathNode::Environment {
            kind,
            rows,
            row_gaps,
        } => MathNode::Environment {
            kind,
            rows: rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|node| restyle(node, transform))
                        .collect()
                })
                .collect(),
            row_gaps,
        },
        MathNode::Space(em) => MathNode::Space(em),
        MathNode::Operator(name) => MathNode::Operator(name),
    }
}

fn command_at(chars: &[char], at: usize) -> (String, usize) {
    let mut i = at.saturating_add(1);
    let mut name = String::new();
    while let Some(&c) = chars.get(i) {
        if c.is_alphabetic() {
            name.push(c);
            i += 1;
        } else {
            break;
        }
    }
    if name.is_empty()
        && let Some(&c) = chars.get(i)
    {
        name.push(c);
        i += 1;
    }
    (name, i.min(chars.len()))
}

fn validate_macro_body(body: &str, params: u8) -> Option<()> {
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '#' {
            continue;
        }
        match chars.next()? {
            '#' => {}
            digit => {
                let digit = digit.to_digit(10)?;
                if digit == 0 || digit > params as u32 {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn expand_macro_body(body: &str, args: &[String], budget: usize) -> Option<String> {
    let mut out = String::new();
    let mut written = 0usize;
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '#' {
            if written >= budget {
                return None;
            }
            out.push(c);
            written += 1;
            continue;
        }
        let next = chars.next()?;
        let text = if next == '#' {
            "#"
        } else {
            let index = next.to_digit(10)? as usize;
            if index == 0 || index > args.len() {
                return None;
            }
            args[index - 1].as_str()
        };
        let length = text.chars().count();
        if length > budget.saturating_sub(written) {
            return None;
        }
        out.push_str(text);
        written += length;
    }
    Some(out)
}

const MAX_ROW_GAP_EM: f32 = 100.0;

fn parse_row_gap(raw: &str) -> Option<f32> {
    let text = raw.trim();
    let split = text.find(char::is_alphabetic).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let value: f32 = number.trim().parse().ok()?;
    let factor = match unit.trim() {
        "em" | "" => 1.0,
        "ex" => 0.5,
        "pt" => 0.1,
        "px" => 0.075,
        "pc" => 1.2,
        "in" => 7.2,
        "cm" => 2.83,
        "mm" => 0.283,
        _ => return None,
    };
    let gap = value * factor;
    (gap.is_finite() && gap.abs() <= MAX_ROW_GAP_EM).then_some(gap)
}

fn environment_kind(name: &str) -> Option<EnvKind> {
    Some(match name {
        "matrix" => EnvKind::Matrix {
            left: None,
            right: None,
            small: false,
        },
        "smallmatrix" => EnvKind::Matrix {
            left: None,
            right: None,
            small: true,
        },
        "pmatrix" => EnvKind::Matrix {
            left: Some("("),
            right: Some(")"),
            small: false,
        },
        "bmatrix" => EnvKind::Matrix {
            left: Some("["),
            right: Some("]"),
            small: false,
        },
        "Bmatrix" => EnvKind::Matrix {
            left: Some("{"),
            right: Some("}"),
            small: false,
        },
        "vmatrix" => EnvKind::Matrix {
            left: Some("|"),
            right: Some("|"),
            small: false,
        },
        "Vmatrix" => EnvKind::Matrix {
            left: Some("‖"),
            right: Some("‖"),
            small: false,
        },
        "cases" => EnvKind::Cases,
        "aligned" | "align" | "align*" | "alignedat" | "alignat" | "alignat*" => EnvKind::Aligned,
        "gathered" | "gather" | "gather*" | "split" => EnvKind::Gathered,
        _ => return None,
    })
}

fn is_operator(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "coth"
            | "log"
            | "ln"
            | "lg"
            | "exp"
            | "lim"
            | "limsup"
            | "liminf"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "det"
            | "dim"
            | "gcd"
            | "hom"
            | "ker"
            | "Pr"
            | "arg"
            | "deg"
            | "mod"
            | "bmod"
    )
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
#[derive(Clone)]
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
                let (left_pad, right_pad) = match child {
                    MathNode::Symbol { spaced: true, .. } => (0.16, 0.16),
                    MathNode::Operator(_) => (0.1, 0.1),
                    _ => (0.0, 0.0),
                };
                let left_pad = if index == 0 || matches!(children[index - 1], MathNode::Space(_)) {
                    0.0
                } else {
                    left_pad * size
                };
                let right_pad = if index + 1 == children.len()
                    || matches!(children[index + 1], MathNode::Space(_))
                {
                    0.0
                } else {
                    right_pad * size
                };
                part.translate(width + left_pad, 0.0);
                width += left_pad + part.width + right_pad;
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
        MathNode::Operator(name) => {
            let galley = text_galley(ui, name, size, color, GlyphStyle::UPRIGHT);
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
        MathNode::Symbol { text, style, .. } => {
            let galley = text_galley(ui, text, size, color, *style);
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
            let probe = text_galley(ui, "√", size, color, GlyphStyle::UPRIGHT);
            let (probe_ascent, probe_descent) = metrics(&probe);
            let ratio = ((probe_ascent + probe_descent) / size).max(0.01);
            let radical_size = (target / ratio).clamp(size * 0.8, size * 4.0);
            let radical = text_galley(ui, "√", radical_size, color, GlyphStyle::UPRIGHT);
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
        MathNode::SqrtIndex { arg, index } => {
            let mut inner = measure(ui, arg, size, color);
            let pad = size * 0.12;
            let target = inner.height() + pad;
            let probe = text_galley(ui, "√", size, color, GlyphStyle::UPRIGHT);
            let (probe_ascent, probe_descent) = metrics(&probe);
            let ratio = ((probe_ascent + probe_descent) / size).max(0.01);
            let radical_size = (target / ratio).clamp(size * 0.8, size * 4.0);
            let radical = text_galley(ui, "√", radical_size, color, GlyphStyle::UPRIGHT);
            let (_, radical_descent) = metrics(&radical);
            let glyph_width = radical.size().x * 0.8;
            inner.translate(glyph_width, 0.0);
            let base_width = glyph_width + inner.width;
            let base_ascent = inner.ascent + pad;
            let base_descent = inner.descent.max(radical_descent);
            let mut base_items = vec![MathItem::Text {
                pos: pos2(0.0, inner.descent - radical_descent),
                galley: radical,
            }];
            base_items.extend(inner.items);
            base_items.push(MathItem::Rule {
                rect: Rect::from_min_size(
                    pos2(glyph_width * 0.8, -base_ascent),
                    vec2(base_width - glyph_width * 0.8, (size * 0.05).max(1.0)),
                ),
            });
            let mut index = measure(ui, index, size * 0.6, color);
            let extra = (index.ascent * 0.65).max(size * 0.12);
            let ascent = base_ascent + extra;
            let descent = base_descent + extra;
            let index_x = index.width * 0.65;
            let index_baseline = -ascent + size * 0.02 + index.ascent;
            index.translate(0.0, index_baseline);
            let mut base = Measured {
                width: base_width,
                ascent: base_ascent,
                descent: base_descent,
                items: base_items,
            };
            base.translate(index_x, extra);
            let mut items = base.items;
            items.extend(index.items);
            Measured {
                width: index_x + base_width,
                ascent,
                descent,
                items,
            }
        }
        MathNode::Overline { body, under } => {
            let inner = measure(ui, body, size, color);
            let gap = size * 0.1;
            let rule = (size * 0.05).max(1.0);
            let width = inner.width;
            let ascent = inner.ascent + if *under { 0.0 } else { gap + rule };
            let descent = inner.descent + if *under { gap + rule } else { 0.0 };
            let mut items = inner.items;
            if *under {
                items.push(MathItem::Rule {
                    rect: Rect::from_min_size(pos2(0.0, inner.descent + gap), vec2(width, rule)),
                });
            } else {
                items.push(MathItem::Rule {
                    rect: Rect::from_min_size(
                        pos2(0.0, -(inner.ascent + gap + rule)),
                        vec2(width, rule),
                    ),
                });
            }
            Measured {
                width,
                ascent,
                descent,
                items,
            }
        }
        MathNode::Accent { body, glyph } => {
            let inner = measure(ui, body, size, color);
            let accent_size = size * 0.8;
            let accent = text_galley(ui, glyph, accent_size, color, GlyphStyle::UPRIGHT);
            let (accent_ascent, accent_descent) = metrics(&accent);
            let accent_width = accent.size().x;
            let gap = size * 0.05;
            let x = (inner.width - accent_width) / 2.0;
            let mut items = inner.items;
            items.push(MathItem::Text {
                pos: pos2(x, -(inner.ascent + gap + accent_ascent + accent_descent)),
                galley: accent,
            });
            Measured {
                width: inner.width.max(accent_width),
                ascent: inner.ascent + gap + accent_ascent + accent_descent,
                descent: inner.descent,
                items,
            }
        }
        MathNode::Binom { top, bottom } => {
            let inner_size = size * 0.92;
            let gap = size * 0.08;
            let mut top = measure(ui, top, inner_size, color);
            let mut bottom = measure(ui, bottom, inner_size, color);
            let width = top.width.max(bottom.width) + size * 0.15;
            let content_height = top.height() + gap + bottom.height();
            let axis = size * 0.28;
            let ascent = content_height / 2.0 + axis;
            let descent = (content_height - ascent).max(0.0);
            top.translate((width - top.width) / 2.0, -ascent + top.ascent);
            let bottom_top = -ascent + top.height() + gap;
            bottom.translate((width - bottom.width) / 2.0, bottom_top + bottom.ascent);
            let mut items = top.items;
            items.extend(bottom.items);
            let content = Measured {
                width,
                ascent,
                descent,
                items,
            };
            wrap_delimiters(ui, content, Some("("), Some(")"), size, color)
        }
        MathNode::Environment {
            kind,
            rows,
            row_gaps,
        } => measure_environment(ui, *kind, rows, row_gaps, size, color),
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

fn column_align(kind: EnvKind, column: usize) -> ColumnAlign {
    match kind {
        EnvKind::Matrix { .. } | EnvKind::Gathered => ColumnAlign::Center,
        EnvKind::Cases => ColumnAlign::Left,
        EnvKind::Aligned => {
            if column.is_multiple_of(2) {
                ColumnAlign::Right
            } else {
                ColumnAlign::Left
            }
        }
    }
}

fn measure_environment(
    ui: &Ui,
    kind: EnvKind,
    rows: &[Vec<MathNode>],
    row_gaps: &[f32],
    size: f32,
    color: Color32,
) -> Measured {
    let (unit, left, right) = match kind {
        EnvKind::Matrix { left, right, small } => {
            (if small { size * 0.78 } else { size }, left, right)
        }
        EnvKind::Cases => (size, Some("{"), None),
        EnvKind::Aligned | EnvKind::Gathered => (size, None, None),
    };
    let cells: Vec<Vec<Measured>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|node| measure(ui, node, unit, color))
                .collect()
        })
        .collect();
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0.0f32; columns];
    for row in &cells {
        for (column, cell) in row.iter().enumerate() {
            widths[column] = widths[column].max(cell.width);
        }
    }
    let column_gap = match kind {
        EnvKind::Gathered => unit * 0.8,
        _ => unit * 0.7,
    };
    let row_gap = match kind {
        EnvKind::Aligned => unit * 0.25,
        _ => unit * 0.35,
    };
    let mut row_ascent = Vec::with_capacity(cells.len());
    let mut row_descent = Vec::with_capacity(cells.len());
    for row in &cells {
        let mut ascent = row.iter().map(|cell| cell.ascent).fold(0.0f32, f32::max);
        let mut descent = row.iter().map(|cell| cell.descent).fold(0.0f32, f32::max);
        if ascent + descent <= 0.0 {
            ascent = unit * 0.75;
            descent = unit * 0.25;
        }
        row_ascent.push(ascent);
        row_descent.push(descent);
    }
    let mut row_tops = Vec::with_capacity(cells.len());
    let mut top = 0.0f32;
    for index in 0..cells.len() {
        row_tops.push(top);
        top += row_ascent[index] + row_descent[index];
        if index + 1 < cells.len() {
            let extra = row_gaps.get(index).copied().unwrap_or(0.0);
            top += (row_gap + extra * unit).max(0.0);
        }
    }
    let content_height = top;
    let content_width = if columns == 0 {
        0.0
    } else {
        widths.iter().sum::<f32>() + column_gap * (columns - 1) as f32
    };
    let axis = unit * 0.28;
    let ascent = content_height / 2.0 + axis;
    let descent = (content_height - ascent).max(0.0);
    let mut items = Vec::new();
    for (row_index, row) in cells.iter().enumerate() {
        let mut x = 0.0f32;
        let baseline = -ascent + row_tops[row_index] + row_ascent[row_index];
        for (column, mut cell) in row.iter().cloned().enumerate() {
            let width = widths[column];
            let offset = match column_align(kind, column) {
                ColumnAlign::Left => 0.0,
                ColumnAlign::Center => (width - cell.width) / 2.0,
                ColumnAlign::Right => width - cell.width,
            };
            cell.translate(x + offset, baseline);
            items.extend(cell.items);
            x += width + column_gap;
        }
    }
    let content = Measured {
        width: content_width,
        ascent,
        descent,
        items,
    };
    wrap_delimiters(ui, content, left, right, unit, color)
}

fn measure_delimiter(
    ui: &Ui,
    glyph: &str,
    target_height: f32,
    size: f32,
    color: Color32,
) -> Measured {
    let probe = text_galley(ui, glyph, size, color, GlyphStyle::UPRIGHT);
    let (probe_ascent, probe_descent) = metrics(&probe);
    let ratio = ((probe_ascent + probe_descent) / size).max(0.01);
    let glyph_size = (target_height / ratio).clamp(size * 0.8, size * 8.0);
    let galley = text_galley(ui, glyph, glyph_size, color, GlyphStyle::UPRIGHT);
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

fn wrap_delimiters(
    ui: &Ui,
    content: Measured,
    left: Option<&str>,
    right: Option<&str>,
    size: f32,
    color: Color32,
) -> Measured {
    if left.is_none() && right.is_none() {
        return content;
    }
    let target_height = content.height() + size * 0.1;
    let gap = size * 0.08;
    let left_delimiter = left.map(|glyph| measure_delimiter(ui, glyph, target_height, size, color));
    let right_delimiter =
        right.map(|glyph| measure_delimiter(ui, glyph, target_height, size, color));
    let left_space = left_delimiter
        .as_ref()
        .map_or(0.0, |delimiter| delimiter.width + gap);
    let right_space = right_delimiter
        .as_ref()
        .map_or(0.0, |delimiter| delimiter.width + gap);
    let width = left_space + content.width + right_space;
    let axis = size * 0.28;
    let mut ascent = content.ascent;
    let mut descent = content.descent;
    let mut items = Vec::new();
    let mut content = content;
    content.translate(left_space, 0.0);
    if let Some(mut delimiter) = left_delimiter {
        let dy = -axis - (delimiter.descent - delimiter.ascent) / 2.0;
        delimiter.translate(0.0, dy);
        ascent = ascent.max(delimiter.ascent - dy);
        descent = descent.max(delimiter.descent + dy);
        items.extend(delimiter.items);
    }
    items.extend(content.items);
    if let Some(mut delimiter) = right_delimiter {
        let dy = -axis - (delimiter.descent - delimiter.ascent) / 2.0;
        let dx = width - delimiter.width;
        delimiter.translate(dx, dy);
        ascent = ascent.max(delimiter.ascent - dy);
        descent = descent.max(delimiter.descent + dy);
        items.extend(delimiter.items);
    }
    Measured {
        width,
        ascent,
        descent,
        items,
    }
}

/// A one-line galley of `text` in the chosen UI font family.
fn text_galley(ui: &Ui, text: &str, size: f32, color: Color32, style: GlyphStyle) -> Arc<Galley> {
    let family = if style.mono {
        FontFamily::Monospace
    } else if style.bold {
        FontFamily::Name(crate::fonts::BOLD.into())
    } else {
        FontFamily::Proportional
    };
    let format = TextFormat {
        font_id: FontId::new(size, family),
        color,
        italics: style.italic,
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
    use super::{
        ColumnAlign, EnvKind, GlyphStyle, MAX_EXPANDED_CHARS, MAX_ROW_GAP_EM, MathItem, MathNode,
        column_align, expand_macro_body, parse, parse_row_gap,
    };
    use eframe::egui::{self, Color32};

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
                .all(|node| matches!(node, MathNode::Symbol { style, .. } if !style.italic)),
            "{nodes:?}"
        );
    }

    #[test]
    fn unknown_commands_keep_their_name() {
        assert_eq!(
            parse(r"\foo"),
            Some(MathNode::Symbol {
                text: "foo".to_owned(),
                style: GlyphStyle::UPRIGHT,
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
    fn matrix_environments_parse_rows_columns_and_delimiters() {
        let Some(MathNode::Environment {
            kind,
            rows,
            row_gaps,
        }) = parse(r"\begin{pmatrix}1 & 2 \\ 3 & 4 \\[4pt] 5 & 6\end{pmatrix}")
        else {
            panic!("expected a pmatrix environment");
        };
        assert_eq!(
            kind,
            EnvKind::Matrix {
                left: Some("("),
                right: Some(")"),
                small: false,
            }
        );
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| row.len() == 2));
        assert_eq!(row_gaps.len(), 2);
        assert!((row_gaps[1] - 0.4).abs() < 1e-5);

        let kinds = [
            ("matrix", None, None, false),
            ("smallmatrix", None, None, true),
            ("pmatrix", Some("("), Some(")"), false),
            ("bmatrix", Some("["), Some("]"), false),
            ("Bmatrix", Some("{"), Some("}"), false),
            ("vmatrix", Some("|"), Some("|"), false),
            ("Vmatrix", Some("‖"), Some("‖"), false),
        ];
        for (name, left, right, small) in kinds {
            let tex = format!(r"\begin{{{name}}}a & b \\ c & d\end{{{name}}}");
            let Some(MathNode::Environment { kind, rows, .. }) = parse(&tex) else {
                panic!("{tex} did not parse");
            };
            assert_eq!(kind, EnvKind::Matrix { left, right, small });
            assert_eq!(rows.len(), 2, "{tex}");
            assert!(rows.iter().all(|row| row.len() == 2), "{tex}");
        }
    }

    #[test]
    fn cases_aligned_and_gathered_parse() {
        let Some(MathNode::Environment { kind, rows, .. }) =
            parse(r"\begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}")
        else {
            panic!("expected cases");
        };
        assert_eq!(kind, EnvKind::Cases);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.len() == 2));

        let Some(MathNode::Environment { kind, rows, .. }) =
            parse(r"\begin{aligned} a &= b & c &= d \\ e &= f \end{aligned}")
        else {
            panic!("expected aligned");
        };
        assert_eq!(kind, EnvKind::Aligned);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 4);

        let Some(MathNode::Environment { kind, rows, .. }) =
            parse(r"\begin{gathered} a+b \\ c+d \end{gathered}")
        else {
            panic!("expected gathered");
        };
        assert_eq!(kind, EnvKind::Gathered);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.len() == 1));

        assert!(matches!(
            parse(r"\begin{alignedat}{2} a &= b & c &= d \\ e &= f & g &= h \end{alignedat}"),
            Some(MathNode::Environment {
                kind: EnvKind::Aligned,
                ..
            })
        ));
        assert!(parse(r"\begin{align*}a&=b\end{align*}").is_some());
        assert!(parse(r"\begin{gather}a\\b\end{gather}").is_some());
        assert_eq!(column_align(EnvKind::Aligned, 0), ColumnAlign::Right);
        assert_eq!(column_align(EnvKind::Aligned, 1), ColumnAlign::Left);
        assert_eq!(column_align(EnvKind::Cases, 0), ColumnAlign::Left);
        assert_eq!(column_align(EnvKind::Gathered, 0), ColumnAlign::Center);
    }

    #[test]
    fn multiline_and_nested_environments_parse() {
        let tex = "\\begin{pmatrix}\r\n a & b \\\\\r\n c & d\r\n\\end{pmatrix}";
        let Some(MathNode::Environment { rows, .. }) = parse(tex) else {
            panic!("multiline/CRLF environment should parse");
        };
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.len() == 2));

        let Some(MathNode::Environment { rows, .. }) =
            parse(r"\begin{pmatrix}\begin{matrix}a&b\end{matrix} & c \\ d & e\end{pmatrix}")
        else {
            panic!("nested environment should parse");
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
        assert!(matches!(
            rows[0][0],
            MathNode::Environment {
                kind: EnvKind::Matrix { .. },
                ..
            }
        ));
    }

    #[test]
    fn unknown_or_broken_environments_are_rejected() {
        for tex in [
            r"\begin{foo}a\end{foo}",
            r"\begin{matrix}a\end{pmatrix}",
            r"\begin{matrix}a",
            r"\end{matrix}",
            r"\begin{matrix}a}{b\end{matrix}",
            r"\begin{matrix}\frac{a}{b\end{matrix}",
            r"\begin{matrix}\begin{foo}a\end{foo}\end{matrix}",
            r"\begin{alignedat}{0}a\end{alignedat}",
            r"\begin{alignedat}{10}a\end{alignedat}",
            r"\begin{matrix}a\\[1zz]b\end{matrix}",
        ] {
            assert_eq!(parse(tex), None, "{tex}");
        }
        assert!(parse_row_gap("4pt").is_some());
        assert!(parse_row_gap("bad").is_none());
    }

    #[test]
    fn sqrt_index_parses() {
        let Some(MathNode::SqrtIndex { arg, index }) = parse(r"\sqrt[3]{x}") else {
            panic!("expected an indexed root");
        };
        assert!(matches!(arg.as_ref(), MathNode::Symbol { text, .. } if text == "x"));
        assert!(matches!(index.as_ref(), MathNode::Symbol { text, .. } if text == "3"));
        assert!(matches!(parse(r"\sqrt{x}"), Some(MathNode::Sqrt(_))));
        assert_eq!(parse(r"\sqrt[3]"), None);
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

    fn layout_in(tex: &str) -> Option<super::MathLayout> {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut layout = None;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                layout = Some(super::layout(ui, tex, 16.0, Color32::BLACK));
            });
        });
        layout.expect("layout ran")
    }

    #[test]
    fn font_commands_assign_styles() {
        let cases = [
            (r"\mathbf{x}", "x", true, false, false),
            (r"\mathbb{R}", "R", true, false, false),
            (r"\mathcal{F}", "F", false, true, false),
            (r"\mathit{d}", "d", false, true, false),
            (r"\mathrm{d}", "d", false, false, false),
            (r"\mathtt{q}", "q", false, false, true),
            (r"\boldsymbol{\alpha}", "α", true, true, false),
        ];
        for (tex, expected_text, bold, italic, mono) in cases {
            let Some(MathNode::Symbol { text, style, .. }) = parse(tex) else {
                panic!("{tex}: expected one symbol");
            };
            assert_eq!(text, expected_text, "{tex}");
            assert_eq!(style.bold, bold, "{tex}");
            assert_eq!(style.italic, italic, "{tex}");
            assert_eq!(style.mono, mono, "{tex}");
        }

        for tex in [r"\text{hi}", r"\operatorname{rank}", r"\mathrm{diff}"] {
            let Some(MathNode::Row(nodes)) = parse(tex) else {
                panic!("{tex}: expected a row");
            };
            assert!(
                nodes
                    .iter()
                    .all(|node| matches!(node, MathNode::Symbol { style, .. } if !style.italic)),
                "{tex}: {nodes:?}"
            );
        }

        let Some(MathNode::Script { base, sup, .. }) = parse(r"\mathbf{x^2}") else {
            panic!("expected a script");
        };
        assert!(
            matches!(base.as_ref(), MathNode::Symbol { style, .. } if style.bold && !style.italic)
        );
        assert!(
            matches!(sup.as_deref(), Some(MathNode::Symbol { style, .. }) if style.bold && !style.italic)
        );
    }

    #[test]
    fn accents_overline_binom_and_roots_parse() {
        for command in [
            "hat",
            "widehat",
            "bar",
            "vec",
            "tilde",
            "widetilde",
            "dot",
            "ddot",
            "check",
            "breve",
            "acute",
            "grave",
        ] {
            let tex = format!(r"\{command}{{x}}");
            assert!(
                matches!(
                    parse(&tex),
                    Some(MathNode::Accent { glyph, .. }) if !glyph.is_empty()
                ),
                "{tex}"
            );
        }
        assert!(matches!(
            parse(r"\overline{x}"),
            Some(MathNode::Overline { under: false, .. })
        ));
        assert!(matches!(
            parse(r"\underline{x}"),
            Some(MathNode::Overline { under: true, .. })
        ));
        for command in ["binom", "dbinom", "tbinom"] {
            let tex = format!(r"\{command}{{n}}{{k}}");
            let Some(MathNode::Binom { top, bottom }) = parse(&tex) else {
                panic!("{tex}: expected a binomial");
            };
            assert!(matches!(top.as_ref(), MathNode::Symbol { text, .. } if text == "n"));
            assert!(matches!(bottom.as_ref(), MathNode::Symbol { text, .. } if text == "k"));
        }
    }

    #[test]
    fn operator_names_are_upright_and_recognized() {
        let Some(MathNode::Row(nodes)) = parse(r"\sin x + \cos x") else {
            panic!("expected a row");
        };
        let operators: Vec<&str> = nodes
            .iter()
            .filter_map(|node| match node {
                MathNode::Operator(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(operators, ["sin", "cos"]);

        for name in [
            "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh",
            "tanh", "coth", "log", "ln", "lg", "exp", "lim", "limsup", "liminf", "max", "min",
            "sup", "inf", "det", "dim", "gcd", "hom", "ker", "Pr", "arg", "deg",
        ] {
            let tex = format!(r"\{name} x");
            let Some(MathNode::Row(nodes)) = parse(&tex) else {
                panic!("{tex}");
            };
            assert!(
                matches!(nodes.first(), Some(MathNode::Operator(found)) if found == name),
                "{tex}: {nodes:?}"
            );
        }

        let Some(MathNode::Row(nodes)) = parse(r"\lim_{n\to\infty} a_n") else {
            panic!("expected a row");
        };
        assert!(matches!(
            nodes.first(),
            Some(MathNode::Script { base, .. })
                if matches!(base.as_ref(), MathNode::Operator(name) if name == "lim")
        ));
    }

    #[test]
    fn newcommand_renewcommand_and_def_expand_arguments() {
        let Some(MathNode::Script { base, sup, .. }) = parse(r"\newcommand{\sq}[1]{#1^2}\sq{x}")
        else {
            panic!("expected expanded square");
        };
        assert!(matches!(base.as_ref(), MathNode::Symbol { text, .. } if text == "x"));
        assert!(matches!(sup.as_deref(), Some(MathNode::Symbol { text, .. }) if text == "2"));

        let Some(MathNode::Fraction(..)) = parse(r"\def\myfrac#1#2{\frac{#1}{#2}}\myfrac{a}{b}")
        else {
            panic!("expected expanded fraction");
        };
        let Some(MathNode::Fraction(..)) = parse(r"\newcommand{\wrap}[1]{\frac{#1}{2}}\wrap{a+b}")
        else {
            panic!("expected expanded braced fraction");
        };

        let Some(MathNode::Symbol { text, style, .. }) =
            parse(r"\newcommand{\R}{\mathbb{R}}\renewcommand{\R}{\mathcal{R}}\R")
        else {
            panic!("expected renewed macro");
        };
        assert_eq!(text, "R");
        assert!(style.italic && !style.bold);

        let Some(MathNode::Script { base, sup, .. }) =
            parse(r"\newcommand{\pow}[2][2]{#1^{#2}}\pow{x}")
        else {
            panic!("expected default argument");
        };
        assert!(matches!(base.as_ref(), MathNode::Symbol { text, .. } if text == "2"));
        assert!(matches!(sup.as_deref(), Some(MathNode::Symbol { text, .. }) if text == "x"));
        assert!(parse(r"\newcommand{\pow}[2][2]{#1^{#2}}\pow[3]{x}").is_some());

        let Some(MathNode::Environment { rows, .. }) = parse(
            r"\newcommand{\sq}[1]{#1^2}\begin{pmatrix}\sq{a}&\sq{b}\\\sq{c}&\sq{d}\end{pmatrix}",
        ) else {
            panic!("expected macro expansion inside a matrix");
        };
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| {
            row.iter()
                .all(|cell| matches!(cell, MathNode::Script { .. }))
        }));
    }

    #[test]
    fn invalid_macros_and_recursion_are_rejected() {
        for tex in [
            r"\def\loop{\loop}\loop",
            r"\def\a{\b\b}\def\b{\a\a}\a",
            r"\newcommand{\x}[1]{#1}\x",
            r"\newcommand{\x}{#1}",
            r"\newcommand{\x}[1]{#2}\x{a}",
            r"\def\bad#1#3{#1}",
            r"\newcommand{\x}[2][a]{#1#2}\x",
            r"\newcommand{\x}",
            r"\def\x",
        ] {
            assert_eq!(parse(tex), None, "{tex}");
        }
    }

    #[test]
    fn environment_layout_measures_rows_delimiters_and_rules() {
        let compact = layout_in(r"\begin{matrix}a\end{matrix}").expect("matrix layout");
        let spaced =
            layout_in(r"\begin{matrix}a\\[1em]b\end{matrix}").expect("spaced matrix layout");
        assert!(
            spaced.size.y > compact.size.y * 2.0,
            "compact={:?} spaced={:?}",
            compact.size,
            spaced.size
        );

        let matrix = layout_in(r"\begin{matrix}a&b\\c&d\end{matrix}").expect("matrix layout");
        let pmatrix = layout_in(r"\begin{pmatrix}a&b\\c&d\end{pmatrix}").expect("pmatrix layout");
        assert!(
            pmatrix.size.x > matrix.size.x + 4.0,
            "matrix={:?} pmatrix={:?}",
            matrix.size,
            pmatrix.size
        );
        assert!(
            pmatrix.size.y > matrix.size.y,
            "{:?} {:?}",
            pmatrix.size,
            matrix.size
        );
        assert!(pmatrix.baseline.is_finite());
        assert!(
            pmatrix
                .items
                .iter()
                .filter(|item| matches!(item, MathItem::Text { .. }))
                .count()
                > matrix
                    .items
                    .iter()
                    .filter(|item| matches!(item, MathItem::Text { .. }))
                    .count()
        );

        let fraction =
            layout_in(r"\begin{pmatrix}\frac{a}{b}&c\end{pmatrix}").expect("fraction cell");
        assert!(
            fraction
                .items
                .iter()
                .any(|item| matches!(item, MathItem::Rule { .. }))
        );
    }

    #[test]
    fn multiline_environments_layout_and_bad_input_returns_none() {
        for tex in [
            "\\begin{pmatrix}\na & b \\\\\nc & d\n\\end{pmatrix}",
            "\\begin{pmatrix}\r\na & b \\\\\r\nc & d\r\n\\end{pmatrix}",
            "\\begin{cases}\r\nx & x \\ge 0 \\\\\r\n-x & x < 0\r\n\\end{cases}",
            r"\begin{cases}x & x \ge 0 \\ -x & x < 0\end{cases}",
            r"\begin{aligned}a &= b & c &= d \\ e &= f\end{aligned}",
            r"\begin{gathered}a+b\\c+d\end{gathered}",
            "a\nb",
            "a\r\nb",
            "a \\\\ b",
            r"\sqrt[3]{x} + \overline{x} + \hat{x} + \binom{n}{k} + \sin x",
        ] {
            let rendered = layout_in(tex);
            let Some(rendered) = rendered else {
                panic!("{tex:?} did not layout");
            };
            assert!(rendered.size.x > 0.0 && rendered.size.y > 0.0, "{tex:?}");
            assert!(!rendered.items.is_empty(), "{tex:?}");
            assert!(rendered.size.x.is_finite() && rendered.size.y.is_finite());
        }

        for tex in ["", r"\begin{foo}x\end{foo}", r"\begin{matrix}x"] {
            assert!(layout_in(tex).is_none(), "{tex:?}");
        }
    }

    #[test]
    fn spaces_before_command_arguments_are_skipped() {
        let Some(MathNode::Fraction(numerator, denominator)) = parse(r"\frac {1} {2}") else {
            panic!("expected a fraction");
        };
        assert!(matches!(numerator.as_ref(), MathNode::Symbol { text, .. } if text == "1"));
        assert!(matches!(denominator.as_ref(), MathNode::Symbol { text, .. } if text == "2"));

        let Some(MathNode::Sqrt(arg)) = parse(r"\sqrt {x}") else {
            panic!("expected a square root");
        };
        assert!(matches!(arg.as_ref(), MathNode::Symbol { text, .. } if text == "x"));

        let Some(MathNode::SqrtIndex { arg, index }) = parse(r"\sqrt[3] {x}") else {
            panic!("expected an indexed root");
        };
        assert!(matches!(arg.as_ref(), MathNode::Symbol { text, .. } if text == "x"));
        assert!(matches!(index.as_ref(), MathNode::Symbol { text, .. } if text == "3"));

        let Some(MathNode::Row(nodes)) = parse(r"\text {if}") else {
            panic!("expected an upright row");
        };
        assert!(
            nodes
                .iter()
                .all(|node| matches!(node, MathNode::Symbol { style, .. } if !style.italic)),
            "{nodes:?}"
        );

        let Some(MathNode::Accent { body, .. }) = parse(r"\hat x") else {
            panic!("expected an accent");
        };
        assert!(matches!(body.as_ref(), MathNode::Symbol { text, .. } if text == "x"));

        let Some(MathNode::Row(nodes)) = parse(r"\text{a b}") else {
            panic!("expected a row with an internal space");
        };
        assert!(
            nodes.iter().any(|node| matches!(node, MathNode::Space(_))),
            "{nodes:?}"
        );
    }

    #[test]
    fn macro_expansion_checks_budget_before_allocating() {
        assert_eq!(expand_macro_body("ab#1", &["cd".to_owned()], 3), None);
        assert_eq!(
            expand_macro_body("ab#1", &["cd".to_owned()], 4),
            Some("abcd".to_owned())
        );
        assert_eq!(expand_macro_body("##", &[], 1), Some("#".to_owned()));
        assert_eq!(expand_macro_body("##", &[], 0), None);
        assert_eq!(
            expand_macro_body("#1#1", &["中".to_owned()], 2),
            Some("中中".to_owned())
        );
        assert_eq!(expand_macro_body("#1#1", &["中".to_owned()], 1), None);

        let make = |len: usize| format!("\\newcommand{{\\id}}[1]{{#1}}\\id{{{}}}", "x".repeat(len));
        assert!(parse(&make(MAX_EXPANDED_CHARS)).is_some());
        assert_eq!(parse(&make(MAX_EXPANDED_CHARS + 1)), None);

        let body = "#1".repeat(5_000);
        let arg = "x".repeat(1_000);
        assert_eq!(expand_macro_body(&body, &[arg], MAX_EXPANDED_CHARS), None);
        let long_literal = "x".repeat(MAX_EXPANDED_CHARS + 1);
        assert_eq!(
            expand_macro_body(&long_literal, &[], MAX_EXPANDED_CHARS),
            None
        );
    }

    #[test]
    fn deep_nesting_is_rejected_without_stack_overflow() {
        let braces = format!("{}x{}", "{".repeat(5_000), "}".repeat(5_000));
        assert_eq!(parse(&braces), None);

        let frac = format!("{}x{}", "\\frac{".repeat(4_000), "}{1}".repeat(4_000));
        assert_eq!(parse(&frac), None);

        let sqrt = format!("{}x{}", "\\sqrt{".repeat(4_000), "}".repeat(4_000));
        assert_eq!(parse(&sqrt), None);

        let env = format!(
            "{}x{}",
            "\\begin{matrix}".repeat(4_000),
            "\\end{matrix}".repeat(4_000)
        );
        assert_eq!(parse(&env), None);

        let unbraced = "\\frac ".repeat(5_000);
        assert_eq!(parse(&unbraced), None);

        let healthy = format!("{}x{}", "\\frac{".repeat(30), "}{1}".repeat(30));
        assert!(parse(&healthy).is_some());
    }

    #[test]
    fn row_gaps_are_bounded() {
        assert_eq!(parse_row_gap("100em"), Some(MAX_ROW_GAP_EM));
        assert_eq!(parse_row_gap("-100em"), Some(-MAX_ROW_GAP_EM));
        assert_eq!(parse_row_gap("101em"), None);
        assert_eq!(parse_row_gap("-101em"), None);
        assert_eq!(parse_row_gap("99999999em"), None);
        assert_eq!(parse(r"\begin{matrix}a\\[99999999em]b\end{matrix}"), None);
        let bounded = layout_in(r"\begin{matrix}a\\[100em]b\end{matrix}").expect("bounded gap");
        assert!(bounded.size.y.is_finite() && bounded.size.y < 4_000.0);
        assert!(layout_in(r"\begin{matrix}a\\[101em]b\end{matrix}").is_none());
    }
}
