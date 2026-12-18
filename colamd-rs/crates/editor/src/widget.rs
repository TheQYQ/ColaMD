//! Custom iced text editor widget (Phase 1: plain text editing).

use std::ops::Range;
use std::time::{Duration, Instant};

use iced::advanced::image::Renderer as _;
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::{self, Click};
use iced::advanced::renderer::Renderer as _;
use iced::advanced::text::Renderer as _;
use iced::advanced::text::editor::{Action, Edit, Motion, Selection};
use iced::advanced::text::{self, Editor as _};
use iced::advanced::widget::{self, Tree, Widget};
use iced::advanced::{Shell, clipboard, input_method, renderer};
use iced::keyboard::{self, key};
use iced::window;
use iced::{Color, Event, Length, Padding, Point, Rectangle, Size, Vector};

use crate::content::Content;
use crate::syntax::SyntaxHighlighter;

/// A multi-line text editor widget.
pub struct EditorWidget<'a, Message> {
    content: &'a Content,
    on_edit: Option<Box<dyn Fn(Action) -> Message + 'a>>,
    on_link_click: Option<Box<dyn Fn(String) -> Message + 'a>>,
    width: Length,
    height: Length,
    padding: Padding,
    text_size: Option<iced::Pixels>,
    line_height: text::LineHeight,
    highlighter: SyntaxHighlighter,
    theme: EditorTheme,
    highlights: Vec<(usize, usize)>,
    source_mode: bool,
    wrapping: iced::advanced::text::Wrapping,
}

impl<'a, Message> EditorWidget<'a, Message> {
    /// Creates a new `EditorWidget` with the given content.
    pub fn new(content: &'a Content) -> Self {
        Self {
            content,
            on_edit: None,
            on_link_click: None,
            width: Length::Fill,
            height: Length::Fill,
            padding: Padding::new(8.0),
            text_size: None,
            line_height: text::LineHeight::default(),
            highlighter: SyntaxHighlighter::new(),
            theme: EditorTheme::default(),
            highlights: Vec::new(),
            source_mode: false,
            wrapping: iced::advanced::text::Wrapping::default(),
        }
    }

    /// Sets the callback for edit actions.
    pub fn on_edit<F>(mut self, f: F) -> Self
    where
        F: Fn(Action) -> Message + 'a,
    {
        self.on_edit = Some(Box::new(f));
        self
    }

    /// Sets the callback for Ctrl+click (Cmd+click on macOS) on a markdown
    /// link. It receives the URL between the parentheses.
    pub fn on_link_click<F>(mut self, f: F) -> Self
    where
        F: Fn(String) -> Message + 'a,
    {
        self.on_link_click = Some(Box::new(f));
        self
    }

    /// Sets the font size in pixels.
    pub fn font_size(mut self, size: f32) -> Self {
        self.text_size = Some(iced::Pixels(size));
        self
    }

    /// Sets the line height multiplier.
    pub fn line_height(mut self, height: f32) -> Self {
        self.line_height = text::LineHeight::Relative(height);
        self
    }

    /// Sets the color theme used to render the editor surface.
    pub fn theme(mut self, theme: EditorTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Marks byte ranges of the document (for example search matches) with a
    /// translucent highlight behind the glyphs.
    pub fn highlights(mut self, highlights: Vec<(usize, usize)>) -> Self {
        self.highlights = highlights;
        self
    }

    /// Toggles source mode: when enabled, `draw` skips every WYSIWYG overlay
    /// (block backgrounds, inline formatting tints and image rendering) and
    /// only paints plain text, search highlights, selection and the caret.
    pub fn source_mode(mut self, enabled: bool) -> Self {
        self.source_mode = enabled;
        self
    }

    /// Sets the text wrapping strategy. Defaults to [`text::Wrapping::Word`];
    /// [`text::Wrapping::None`] disables wrapping so long lines stay on one
    /// visual line and can be scrolled horizontally.
    pub fn wrapping(mut self, wrapping: iced::advanced::text::Wrapping) -> Self {
        self.wrapping = wrapping;
        self
    }

    /// Reads the editor's cosmic-text buffer and returns the shaped layout of
    /// every logical line (visual lines with exact glyph positions).
    fn line_metrics(&self) -> Vec<Option<LineMetrics>> {
        let editor = self.content.editor();
        let buffer = editor.buffer();

        let mut result: Vec<Option<LineMetrics>> = (0..buffer.lines.len()).map(|_| None).collect();

        for run in buffer.layout_runs() {
            let glyphs = run
                .glyphs
                .iter()
                .map(|glyph| GlyphInfo {
                    start: glyph.start,
                    end: glyph.end,
                    x: glyph.x,
                    w: glyph.w,
                })
                .collect();

            let entry = result[run.line_i].get_or_insert_with(|| LineMetrics {
                text: run.text.to_string(),
                visuals: Vec::new(),
            });
            entry.visuals.push(VisualLine {
                top: run.line_top,
                height: run.line_height,
                glyphs,
            });
        }

        result
    }

    /// Returns the URL of the markdown link under a click position.
    ///
    /// `position` is relative to the text area (the widget padding is already
    /// subtracted), which is exactly the coordinate space of the cosmic-text
    /// buffer, so the buffer itself maps the point to a line and a byte index.
    fn link_at(&self, position: Point, text_bounds: Rectangle) -> Option<String> {
        if !text_bounds.contains(position) {
            return None;
        }

        let (line_start, index) = {
            let editor = self.content.editor();
            let buffer = editor.buffer();
            let hit = buffer.hit(position.x, position.y)?;
            // The hit is a line index plus a byte index inside that line;
            // walk the preceding lines to turn it into a document offset.
            let line_start: usize = buffer
                .lines
                .iter()
                .take(hit.line)
                .map(|line| line.text().len() + line.ending().as_str().len())
                .sum();
            (line_start, hit.index)
        };

        link_at_offset(&self.content.text(), line_start + index)
    }
}

/// Colors used to render the editor surface and its WYSIWYG overlays.
#[derive(Debug, Clone, Copy)]
pub struct EditorTheme {
    /// Main editor background.
    pub background: Color,
    /// Main text color.
    pub text: Color,
    /// Code block / inline code background.
    pub code_bg: Color,
    /// Accent color (links, headings, emphasis).
    pub accent: Color,
    /// Selection highlight.
    pub selection: Color,
    /// Borders and table separators.
    pub border: Color,
    /// Search match highlight.
    pub highlight: Color,
}

impl Default for EditorTheme {
    fn default() -> Self {
        Self {
            background: Color::WHITE,
            text: Color::BLACK,
            code_bg: Color::from_rgb(0.96, 0.96, 0.96),
            accent: Color::from_rgb(0.22, 0.48, 0.87),
            selection: Color::from_rgba(0.22, 0.48, 0.87, 0.3),
            border: Color::from_rgb(0.85, 0.85, 0.86),
            highlight: Color::from_rgba(1.0, 0.82, 0.25, 0.45),
        }
    }
}

/// Blends `tint` into `base` by `amount` (0..=1).
fn mix(base: Color, tint: Color, amount: f32) -> Color {
    let amount = amount.clamp(0.0, 1.0);
    Color {
        r: base.r + (tint.r - base.r) * amount,
        g: base.g + (tint.g - base.g) * amount,
        b: base.b + (tint.b - base.b) * amount,
        a: 1.0,
    }
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    Color { a: alpha, ..color }
}

struct WidgetState {
    focus: Option<Focus>,
    last_click: Option<Click>,
    drag_click: Option<mouse::click::Kind>,
    partial_scroll: f32,
    modifiers: keyboard::Modifiers,
}

struct Focus {
    is_window_focused: bool,
    now: Instant,
    updated_at: Instant,
}

impl Focus {
    const BLINK_MS: u128 = 500;

    fn now() -> Self {
        let now = Instant::now();
        Self {
            is_window_focused: true,
            now,
            updated_at: now,
        }
    }

    fn is_cursor_visible(&self) -> bool {
        if !self.is_window_focused {
            return true;
        }
        ((self.now - self.updated_at).as_millis() / Self::BLINK_MS).is_multiple_of(2)
    }
}

enum Update {
    Click(Click),
    Drag(Point),
    Release,
    Scroll(f32),
    ImeToggle,
    ImePreedit {
        _content: String,
        _selection: Option<Range<usize>>,
    },
    ImeCommit(String),
    Action(Action),
    Unfocus,
    Paste,
    Copy,
    Cut,
}

impl Update {
    fn from_event(
        event: &Event,
        state: &WidgetState,
        bounds: Rectangle,
        padding: Padding,
        cursor: mouse::Cursor,
    ) -> Option<Self> {
        match event {
            Event::Mouse(mouse_event) => match mouse_event {
                mouse::Event::ButtonPressed(mouse::Button::Left) => {
                    if let Some(pos) = cursor.position_in(bounds) {
                        let pos = pos - Vector::new(padding.left, padding.top);
                        let click = Click::new(pos, mouse::Button::Left, state.last_click);
                        Some(Update::Click(click))
                    } else if state.focus.is_some() {
                        Some(Update::Unfocus)
                    } else {
                        None
                    }
                }
                mouse::Event::ButtonReleased(mouse::Button::Left) => Some(Update::Release),
                mouse::Event::CursorMoved { .. } => match state.drag_click {
                    Some(mouse::click::Kind::Single) => {
                        let pos =
                            cursor.position_in(bounds)? - Vector::new(padding.left, padding.top);
                        Some(Update::Drag(pos))
                    }
                    _ => None,
                },
                mouse::Event::WheelScrolled { delta } if cursor.is_over(bounds) => {
                    let lines = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => {
                            if y.abs() > 0.0 {
                                y.signum() * -(y.abs() * 4.0).max(1.0)
                            } else {
                                0.0
                            }
                        }
                        mouse::ScrollDelta::Pixels { y, .. } => -y / 4.0,
                    };
                    Some(Update::Scroll(lines))
                }
                _ => None,
            },
            Event::InputMethod(ime_event) => match ime_event {
                input_method::Event::Opened | input_method::Event::Closed => {
                    Some(Update::ImeToggle)
                }
                input_method::Event::Preedit(content, selection) if state.focus.is_some() => {
                    Some(Update::ImePreedit {
                        _content: content.clone(),
                        _selection: selection.clone(),
                    })
                }
                input_method::Event::Commit(content) if state.focus.is_some() => {
                    Some(Update::ImeCommit(content.clone()))
                }
                _ => None,
            },
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: key_val,
                modifiers,
                text,
                ..
            }) => {
                state.focus.as_ref()?;

                let action = match key_val.as_ref() {
                    keyboard::Key::Named(key::Named::Enter) => Some(Action::Edit(Edit::Enter)),
                    keyboard::Key::Named(key::Named::Backspace) => {
                        Some(Action::Edit(Edit::Backspace))
                    }
                    keyboard::Key::Named(key::Named::Delete) => Some(Action::Edit(Edit::Delete)),
                    // Space arrives as a named key, not as character text.
                    keyboard::Key::Named(key::Named::Space) => {
                        Some(Action::Edit(Edit::Insert(' ')))
                    }
                    keyboard::Key::Named(key::Named::Escape) => return Some(Update::Unfocus),
                    keyboard::Key::Named(key::Named::Tab) => {
                        Some(Action::Edit(if modifiers.shift() {
                            Edit::Unindent
                        } else {
                            Edit::Indent
                        }))
                    }
                    keyboard::Key::Named(key::Named::ArrowLeft) => Some(if modifiers.shift() {
                        Action::Select(Motion::Left)
                    } else {
                        Action::Move(Motion::Left)
                    }),
                    keyboard::Key::Named(key::Named::ArrowRight) => Some(if modifiers.shift() {
                        Action::Select(Motion::Right)
                    } else {
                        Action::Move(Motion::Right)
                    }),
                    keyboard::Key::Named(key::Named::ArrowUp) => Some(if modifiers.shift() {
                        Action::Select(Motion::Up)
                    } else {
                        Action::Move(Motion::Up)
                    }),
                    keyboard::Key::Named(key::Named::ArrowDown) => Some(if modifiers.shift() {
                        Action::Select(Motion::Down)
                    } else {
                        Action::Move(Motion::Down)
                    }),
                    keyboard::Key::Named(key::Named::Home) => Some(if modifiers.shift() {
                        Action::Select(Motion::Home)
                    } else {
                        Action::Move(Motion::Home)
                    }),
                    keyboard::Key::Named(key::Named::End) => Some(if modifiers.shift() {
                        Action::Select(Motion::End)
                    } else {
                        Action::Move(Motion::End)
                    }),
                    keyboard::Key::Named(key::Named::PageUp) => Some(if modifiers.shift() {
                        Action::Select(Motion::PageUp)
                    } else {
                        Action::Move(Motion::PageUp)
                    }),
                    keyboard::Key::Named(key::Named::PageDown) => Some(if modifiers.shift() {
                        Action::Select(Motion::PageDown)
                    } else {
                        Action::Move(Motion::PageDown)
                    }),
                    keyboard::Key::Character(c) => {
                        if modifiers.command() {
                            match c {
                                "a" => Some(Action::SelectAll),
                                "c" => return Some(Update::Copy),
                                "v" => return Some(Update::Paste),
                                "x" => return Some(Update::Cut),
                                _ => None,
                            }
                        } else if let Some(text) = text {
                            let mut chars = text.chars();
                            match (chars.next(), chars.next()) {
                                (Some(c), None) => Some(Action::Edit(Edit::Insert(c))),
                                _ => None,
                            }
                        } else {
                            None
                        }
                    }
                    _ => None,
                };

                action.map(Update::Action)
            }
            _ => None,
        }
    }
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for EditorWidget<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<WidgetState>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(WidgetState {
            focus: None,
            last_click: None,
            drag_click: None,
            partial_scroll: 0.0,
            modifiers: keyboard::Modifiers::default(),
        })
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(self.width).height(self.height);
        let bounds = limits.max();
        let text_bounds = Size::new(
            (bounds.width - self.padding.left - self.padding.right).max(0.0),
            (bounds.height - self.padding.top - self.padding.bottom).max(0.0),
        );

        // The editor is created with 1px metrics; without this update the
        // whole document is drawn one pixel tall.
        self.content.configure(
            text_bounds,
            iced::Font::default(),
            self.text_size.unwrap_or_else(|| renderer.default_size()),
            self.line_height,
            self.wrapping,
        );

        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _iced_theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<WidgetState>();
        let text_size = self.text_size.unwrap_or_else(|| renderer.default_size());
        let text_bounds = bounds.shrink(self.padding);
        let theme = self.theme;

        // Background.
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            },
            theme.background,
        );

        // Real per-line layout straight from the editor's cosmic-text buffer.
        // Every overlay below is positioned from these glyph positions instead
        // of guessing a monospace character width.
        let lines = self.line_metrics();
        let full_text = self.content.text();
        let full_lines: Vec<&str> = full_text
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .collect();

        // ── Block overlays ──────────────────────────────────────────────
        // Backgrounds for markdown block types, positioned from the real
        // glyph layout of each line.
        // Filled by the pre-pass below; the inline pass reuses it to skip
        // code lines.
        let mut code_plan: Vec<Option<CodeLineKind>> = Vec::with_capacity(full_lines.len());
        if !self.source_mode {
            // Pre-process: find code blocks, highlight them, and record what
            // each line is so the draw pass never re-derives block boundaries
            // from the visible lines alone.
            let mut code_blocks: Vec<Vec<Vec<crate::syntax::HighlightSegment>>> = Vec::new();
            {
                let mut cur_lang: Option<String> = None;
                let mut cur_lines: Vec<String> = Vec::new();
                let mut in_code = false;

                for line in &full_lines {
                    if line.trim_start().starts_with("```") {
                        code_plan.push(Some(CodeLineKind::Fence));
                        if !in_code {
                            cur_lang = if line
                                .trim_start()
                                .trim_start_matches('`')
                                .trim()
                                .is_empty()
                            {
                                None
                            } else {
                                Some(line.trim_start().trim_start_matches('`').trim().to_string())
                            };
                            cur_lines.clear();
                            in_code = true;
                        } else {
                            let code = cur_lines.join("\n");
                            let segments =
                                self.highlighter.highlight_block(&code, cur_lang.as_deref());
                            code_blocks.push(segments);
                            in_code = false;
                        }
                    } else if in_code {
                        cur_lines.push((*line).to_string());
                        code_plan.push(Some(CodeLineKind::Code {
                            block: code_blocks.len(),
                            line: cur_lines.len() - 1,
                        }));
                    } else {
                        code_plan.push(None);
                    }
                }
            }

            for (i, line) in full_lines.iter().enumerate() {
                let Some(metrics) = lines.get(i).and_then(Option::as_ref) else {
                    continue;
                };

                // Fences only get the block background; syntax segments are
                // reserved for real code lines.
                let code_line = code_plan.get(i).copied().flatten();

                if let Some(CodeLineKind::Fence) = code_line {
                    fill_line(renderer, text_bounds, metrics, theme.code_bg);
                } else if let Some(CodeLineKind::Code {
                    block,
                    line: code_line_in_block,
                }) = code_line
                {
                    fill_line(renderer, text_bounds, metrics, theme.code_bg);

                    if let Some(segments) = code_blocks
                        .get(block)
                        .and_then(|block| block.get(code_line_in_block))
                    {
                        for seg in segments {
                            let color = Color::from_rgba(seg.r, seg.g, seg.b, 0.35);
                            for rect in metrics.span_rects_bytes(seg.start, seg.end) {
                                renderer.fill_quad(
                                    renderer::Quad {
                                        bounds: Rectangle::new(
                                            Point::new(
                                                text_bounds.x + rect.x,
                                                text_bounds.y + rect.y + 1.0,
                                            ),
                                            Size::new(rect.width, (rect.height - 2.0).max(1.0)),
                                        ),
                                        ..renderer::Quad::default()
                                    },
                                    color,
                                );
                            }
                        }
                    }
                } else if line.starts_with('#') {
                    fill_line(
                        renderer,
                        text_bounds,
                        metrics,
                        mix(theme.background, theme.accent, 0.10),
                    );
                } else if line.starts_with('>') {
                    fill_line(
                        renderer,
                        text_bounds,
                        metrics,
                        mix(theme.background, theme.accent, 0.06),
                    );
                    for visual in &metrics.visuals {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: Rectangle::new(
                                    Point::new(text_bounds.x, text_bounds.y + visual.top),
                                    Size::new(3.0, visual.height),
                                ),
                                ..renderer::Quad::default()
                            },
                            with_alpha(theme.accent, 0.6),
                        );
                    }
                } else if line.contains('|') && line.trim().starts_with('|') {
                    // Table row: alternating backgrounds + column separators.
                    let bg = if i.is_multiple_of(2) {
                        mix(theme.background, theme.border, 0.20)
                    } else {
                        mix(theme.background, theme.border, 0.40)
                    };
                    fill_line(renderer, text_bounds, metrics, bg);

                    for (ci, c) in line.chars().enumerate() {
                        if c == '|'
                            && let Some((x, top, height)) = metrics.char_pos(ci)
                        {
                            renderer.fill_quad(
                                renderer::Quad {
                                    bounds: Rectangle::new(
                                        Point::new(text_bounds.x + x - 0.5, text_bounds.y + top),
                                        Size::new(1.0, height),
                                    ),
                                    ..renderer::Quad::default()
                                },
                                theme.border,
                            );
                        }
                    }
                }
            }
        }

        // ── Search highlights ──────────────────────────────────────────
        // Translucent marks behind the glyphs for the matches of the search
        // bar. Offsets are document bytes, so each line gets its local slice.
        if !self.highlights.is_empty() {
            let mut line_starts = Vec::with_capacity(full_lines.len());
            let mut offset = 0;
            for line in &full_lines {
                line_starts.push(offset);
                offset += line.len();
                while offset < full_text.len()
                    && matches!(full_text.as_bytes()[offset], b'\r' | b'\n')
                {
                    offset += 1;
                }
            }
            for &(start, end) in &self.highlights {
                for (i, &line_start) in line_starts.iter().enumerate() {
                    let Some(metrics) = lines.get(i).and_then(Option::as_ref) else {
                        continue;
                    };
                    let line_len = full_lines.get(i).map(|line| line.len()).unwrap_or(0);
                    if end <= line_start || start >= line_start + line_len {
                        continue;
                    }
                    let local_start = start.saturating_sub(line_start).min(line_len);
                    let local_end = end.saturating_sub(line_start).min(line_len);
                    for rect in metrics.span_rects_bytes(local_start, local_end) {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: Rectangle::new(
                                    Point::new(text_bounds.x + rect.x, text_bounds.y + rect.y),
                                    rect.size(),
                                ),
                                ..renderer::Quad::default()
                            },
                            theme.highlight,
                        );
                    }
                }
            }
        }

        // ── Text ────────────────────────────────────────────────────────
        // Drawn after the backgrounds so highlights sit behind the glyphs.
        {
            let editor = self.content.editor();
            renderer.fill_editor(&editor, text_bounds.position(), theme.text, text_bounds);
        }

        // ── Inline formatting ───────────────────────────────────────────
        // Tinted backgrounds for `code`, **bold**, *italic* and [links](url),
        // measured from the shaped glyphs instead of an average char width.
        if !self.source_mode {
            for (i, metrics) in lines.iter().enumerate() {
                let Some(metrics) = metrics else { continue };
                let Some(line) = full_lines.get(i) else {
                    continue;
                };
                if code_plan.get(i).copied().flatten().is_some() {
                    continue;
                }

                let chars: Vec<char> = line.chars().collect();
                let mut i = 0;
                while i < chars.len() {
                    // Inline code `...`
                    if chars[i] == '`'
                        && let Some(end) = find_closing(&chars, i + 1, '`')
                    {
                        draw_span(
                            renderer,
                            text_bounds,
                            metrics,
                            i,
                            end + 1,
                            mix(theme.background, theme.code_bg, 0.9),
                            2.0,
                        );
                        i = end + 1;
                        continue;
                    }
                    // Bold **...**
                    if chars[i] == '*'
                        && i + 1 < chars.len()
                        && chars[i + 1] == '*'
                        && let Some(end) = find_double_close(&chars, i + 2)
                    {
                        draw_span(
                            renderer,
                            text_bounds,
                            metrics,
                            i,
                            end + 1,
                            with_alpha(theme.accent, 0.20),
                            2.0,
                        );
                        i = end + 1;
                        continue;
                    }
                    // Italic *...* (single, not double)
                    if chars[i] == '*'
                        && !(i + 1 < chars.len() && chars[i + 1] == '*')
                        && let Some(end) = find_closing(&chars, i + 1, '*')
                    {
                        draw_span(
                            renderer,
                            text_bounds,
                            metrics,
                            i,
                            end + 1,
                            with_alpha(theme.accent, 0.12),
                            2.0,
                        );
                        i = end + 1;
                        continue;
                    }
                    // Link [text](url)
                    if chars[i] == '['
                        && let Some(bracket_end) = find_closing(&chars, i + 1, ']')
                        && bracket_end + 1 < chars.len()
                        && chars[bracket_end + 1] == '('
                        && let Some(paren_end) = find_closing(&chars, bracket_end + 2, ')')
                    {
                        draw_span(
                            renderer,
                            text_bounds,
                            metrics,
                            i,
                            paren_end + 1,
                            with_alpha(theme.accent, 0.16),
                            2.0,
                        );
                        i = paren_end + 1;
                        continue;
                    }
                    i += 1;
                }
            }
        }

        // ── Images ──────────────────────────────────────────────────────
        // Detect `![alt](url)` and draw the real image (or an error
        // placeholder) under the line it appears on.
        if !self.source_mode {
            let line_height: f32 = self.line_height.to_absolute(text_size).into();

            for (i, metrics) in lines.iter().enumerate() {
                let Some(metrics) = metrics else { continue };
                let Some(line) = full_lines.get(i) else {
                    continue;
                };
                let chars: Vec<char> = line.chars().collect();
                let mut i = 0;
                while i + 1 < chars.len() {
                    if chars[i] == '!'
                        && chars[i + 1] == '['
                        && let Some(bracket_end) = find_closing(&chars, i + 2, ']')
                        && bracket_end + 1 < chars.len()
                        && chars[bracket_end + 1] == '('
                        && let Some(paren_end) = find_closing(&chars, bracket_end + 2, ')')
                    {
                        let url: String = chars[bracket_end + 2..paren_end].iter().collect();
                        let (x, top, height) =
                            metrics.char_pos(i).unwrap_or((0.0, 0.0, line_height));
                        let alt: String = chars[i + 2..bracket_end].iter().collect();

                        let img_h = line_height * 4.0;
                        let img_w = img_h * 16.0 / 9.0;
                        let img_rect = Rectangle::new(
                            Point::new(text_bounds.x + x, text_bounds.y + top + height),
                            Size::new(img_w, img_h),
                        );

                        // Try to load and draw the real image.
                        let handle = iced::advanced::image::Handle::from_path(&url);
                        if let Ok(allocation) = renderer.load_image(&handle) {
                            let sz = allocation.size();
                            let aspect = sz.width as f32 / sz.height.max(1) as f32;
                            let draw_w = (img_h * aspect).min((text_bounds.width - x).max(1.0));
                            let draw_rect = Rectangle::new(
                                Point::new(text_bounds.x + x, text_bounds.y + top + height),
                                Size::new(draw_w, img_h),
                            );

                            renderer.draw_image(
                                iced::advanced::image::Image::new(handle),
                                draw_rect,
                                text_bounds,
                            );
                        } else {
                            // Image failed to load — draw error placeholder.
                            renderer.fill_quad(
                                renderer::Quad {
                                    bounds: img_rect,
                                    border: iced::Border {
                                        color: with_alpha(theme.accent, 0.5),
                                        width: 1.0,
                                        radius: 4.0.into(),
                                    },
                                    ..renderer::Quad::default()
                                },
                                mix(theme.background, theme.accent, 0.08),
                            );
                        }

                        // Draw alt text label inside placeholder.
                        let label = format!("🖼 {alt}");
                        renderer.fill_text(
                            iced::advanced::Text {
                                content: label,
                                bounds: img_rect.size(),
                                size: iced::Pixels(12.0),
                                line_height: text::LineHeight::default(),
                                font: iced::Font::default(),
                                align_x: iced::alignment::Horizontal::Center.into(),
                                align_y: iced::alignment::Vertical::Center,
                                shaping: text::Shaping::Advanced,
                                wrapping: text::Wrapping::default(),
                            },
                            img_rect.position(),
                            with_alpha(theme.text, 0.6),
                            img_rect,
                        );

                        i = paren_end + 1;
                        continue;
                    }
                    i += 1;
                }
            }
        }

        // Cursor & selection.
        if let Some(focus) = state.focus.as_ref() {
            let editor = self.content.editor();
            let translation = text_bounds.position() - Point::ORIGIN;

            match editor.selection() {
                Selection::Caret(position) if focus.is_cursor_visible() => {
                    let cursor_rect = Rectangle::new(
                        position + translation,
                        Size::new(1.0, self.line_height.to_absolute(text_size).into()),
                    );
                    if let Some(clipped) = text_bounds.intersection(&cursor_rect) {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: clipped,
                                ..renderer::Quad::default()
                            },
                            theme.text,
                        );
                    }
                }
                Selection::Range(ranges) => {
                    for range in ranges
                        .into_iter()
                        .filter_map(|r| text_bounds.intersection(&(r + translation)))
                    {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: range,
                                ..renderer::Quad::default()
                            },
                            theme.selection,
                        );
                    }
                }
                Selection::Caret(_) => {}
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        clipboard: &mut dyn clipboard::Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<WidgetState>();

        // Mouse events do not carry modifier state, so remember the last
        // keyboard modifiers for the Ctrl+click link gesture.
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            state.modifiers = *modifiers;
        }

        // Ctrl+click on a markdown link hands the URL to the application
        // instead of moving the caret. Handled before the `on_edit` check so
        // the gesture also works when only `on_link_click` is configured.
        if let Some(on_link_click) = self.on_link_click.as_ref()
            && state.modifiers.command()
            && let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(position) = cursor.position_in(layout.bounds())
        {
            let position = position - Vector::new(self.padding.left, self.padding.top);
            let click = Click::new(position, mouse::Button::Left, state.last_click);

            // Only single clicks open a link; a Ctrl+double-click keeps its
            // usual word-selection behavior.
            if click.kind() == mouse::click::Kind::Single {
                let text_bounds =
                    Rectangle::new(Point::ORIGIN, layout.bounds().shrink(self.padding).size());

                if let Some(url) = self.link_at(position, text_bounds) {
                    state.last_click = Some(click);
                    shell.publish(on_link_click(url));
                    shell.capture_event();
                    return;
                }
            }
        }

        let Some(on_edit) = self.on_edit.as_ref() else {
            return;
        };

        match event {
            Event::Window(window::Event::Unfocused) => {
                if let Some(focus) = &mut state.focus {
                    focus.is_window_focused = false;
                }
            }
            Event::Window(window::Event::Focused) => {
                if let Some(focus) = &mut state.focus {
                    focus.is_window_focused = true;
                    focus.updated_at = Instant::now();
                    shell.request_redraw();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if let Some(focus) = &mut state.focus
                    && focus.is_window_focused
                {
                    focus.now = *now;
                    let ms = Focus::BLINK_MS
                        - (focus.now - focus.updated_at).as_millis() % Focus::BLINK_MS;
                    shell.request_redraw_at(focus.now + Duration::from_millis(ms as u64));
                }
            }
            _ => {}
        }

        let Some(update) = Update::from_event(event, state, layout.bounds(), self.padding, cursor)
        else {
            return;
        };

        match update {
            Update::Click(click) => {
                let action = match click.kind() {
                    mouse::click::Kind::Single => Action::Click(click.position()),
                    mouse::click::Kind::Double => Action::SelectWord,
                    mouse::click::Kind::Triple => Action::SelectLine,
                };
                state.focus = Some(Focus::now());
                state.last_click = Some(click);
                state.drag_click = Some(click.kind());
                shell.publish(on_edit(action));
                shell.capture_event();
            }
            Update::Drag(position) => {
                shell.publish(on_edit(Action::Drag(position)));
            }
            Update::Release => {
                state.drag_click = None;
            }
            Update::Scroll(lines) => {
                let lines = lines + state.partial_scroll;
                state.partial_scroll = lines.fract();
                shell.publish(on_edit(Action::Scroll {
                    lines: lines as i32,
                }));
            }
            Update::ImeToggle | Update::ImePreedit { .. } => {
                shell.request_redraw();
            }
            Update::ImeCommit(text) => {
                shell.publish(on_edit(Action::Edit(Edit::Paste(std::sync::Arc::new(
                    text,
                )))));
            }
            Update::Action(action) => {
                shell.publish(on_edit(action));
                shell.capture_event();
            }
            Update::Unfocus => {
                state.focus = None;
                shell.request_redraw();
            }
            Update::Paste => {
                if let Some(text) = clipboard.read(clipboard::Kind::Standard) {
                    shell.publish(on_edit(Action::Edit(Edit::Paste(std::sync::Arc::new(
                        text,
                    )))));
                }
            }
            Update::Copy => {
                if let Some(text) = self.content.editor().copy() {
                    clipboard.write(clipboard::Kind::Standard, text);
                }
            }
            Update::Cut => {
                if let Some(text) = self.content.editor().copy() {
                    clipboard.write(clipboard::Kind::Standard, text);
                    shell.publish(on_edit(Action::Edit(Edit::Backspace)));
                }
            }
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

/// Finds the index of the next `target` character after `start`.
fn find_closing(chars: &[char], start: usize, target: char) -> Option<usize> {
    for (i, &c) in chars.iter().enumerate().skip(start) {
        if c == target {
            return Some(i);
        }
    }
    None
}

/// Finds the index of the next `**` after `start`.
fn find_double_close(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i + 1 < chars.len() {
        if chars[i] == '*' && chars[i + 1] == '*' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// One inline markdown link found by [`find_links`].
struct LinkSpan {
    /// Byte range of the whole `[text](url)` construct.
    span: Range<usize>,
    /// Byte range of the URL between the parentheses.
    url: Range<usize>,
}

/// Returns the URL of the inline markdown link containing `offset`.
fn link_at_offset(text: &str, offset: usize) -> Option<String> {
    find_links(text)
        .into_iter()
        .find(|link| link.span.contains(&offset))
        .map(|link| text[link.url].trim().to_string())
        .filter(|url| !url.is_empty())
}

/// Scans `text` for inline markdown links (`[text](url)`), returning the byte
/// ranges of each construct and of its URL.
///
/// Backtick runs are treated as code: a run of N backticks is closed by the
/// next run of exactly N, and nothing in between counts as a link. That covers
/// both inline code spans and fenced code blocks. Image syntax
/// (`![alt](url)`) is skipped as well since images are rendered as images, not
/// links. The bracket and parenthesis matching is deliberately naive (the
/// first `]`, then `(` and the first `)`) to stay in sync with the link tint
/// drawn in `draw`.
fn find_links(text: &str) -> Vec<LinkSpan> {
    let bytes = text.as_bytes();
    let mut links = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'`' => {
                let open = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                let mut j = i + open;
                let mut close = None;
                while j < bytes.len() {
                    if bytes[j] == b'`' {
                        let run = bytes[j..].iter().take_while(|&&b| b == b'`').count();
                        if run == open {
                            close = Some(j + run);
                            break;
                        }
                        j += run;
                    } else {
                        j += 1;
                    }
                }
                // An unmatched run is literal text: keep scanning after it.
                i = close.unwrap_or(i + open);
            }
            b'[' => {
                let image = i > 0 && bytes[i - 1] == b'!';
                if let Some(bracket_end) = find_byte(bytes, i + 1, b']')
                    && bracket_end + 1 < bytes.len()
                    && bytes[bracket_end + 1] == b'('
                    && let Some(paren_end) = find_byte(bytes, bracket_end + 2, b')')
                {
                    if !image {
                        links.push(LinkSpan {
                            span: i..paren_end + 1,
                            url: bracket_end + 2..paren_end,
                        });
                    }
                    i = paren_end + 1;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }

    links
}

/// Finds the first `needle` byte at or after `start`.
fn find_byte(bytes: &[u8], start: usize, needle: u8) -> Option<usize> {
    bytes
        .get(start..)?
        .iter()
        .position(|&b| b == needle)
        .map(|pos| pos + start)
}

/// What a line means to the code-block overlay in `draw`.
#[derive(Clone, Copy)]
enum CodeLineKind {
    /// Opening or closing fence: full-width background only.
    Fence,
    /// A real code line: background plus the syntax segments stored at
    /// `code_blocks[block][line]`.
    Code { block: usize, line: usize },
}

/// One shaped visual line of the editor, in buffer coordinates.
struct VisualLine {
    top: f32,
    height: f32,
    glyphs: Vec<GlyphInfo>,
}

/// One shaped glyph cluster.
struct GlyphInfo {
    start: usize,
    end: usize,
    x: f32,
    w: f32,
}

/// Shaped layout of one logical line.
struct LineMetrics {
    text: String,
    visuals: Vec<VisualLine>,
}

impl LineMetrics {
    /// Converts a character index into a byte index in the line text.
    fn byte_at(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.text.len())
    }

    /// Returns the screen rectangles covering a byte range, one per visual
    /// line it touches.
    fn span_rects_bytes(&self, start: usize, end: usize) -> Vec<Rectangle> {
        let mut rects = Vec::new();
        if start >= end {
            return rects;
        }

        for visual in &self.visuals {
            let mut x0: Option<f32> = None;
            let mut x1 = 0.0f32;

            for glyph in &visual.glyphs {
                if glyph.end <= start || glyph.start >= end {
                    continue;
                }
                x0.get_or_insert(glyph.x);
                x1 = x1.max(glyph.x + glyph.w);
            }

            if let Some(x0) = x0 {
                rects.push(Rectangle::new(
                    Point::new(x0, visual.top),
                    Size::new((x1 - x0).max(1.0), visual.height),
                ));
            }
        }

        rects
    }

    /// Returns the x position, top and height of the visual line containing a
    /// character index.
    fn char_pos(&self, char_index: usize) -> Option<(f32, f32, f32)> {
        let byte = self.byte_at(char_index);

        for visual in &self.visuals {
            for glyph in &visual.glyphs {
                if byte >= glyph.start && byte < glyph.end {
                    return Some((glyph.x, visual.top, visual.height));
                }
            }
        }

        // End of line (or empty line): fall back to the end of the last run.
        self.visuals.last().map(|visual| {
            (
                visual
                    .glyphs
                    .last()
                    .map(|glyph| glyph.x + glyph.w)
                    .unwrap_or(0.0),
                visual.top,
                visual.height,
            )
        })
    }
}

/// Fills the full width of one logical line (all of its wrapped visual lines).
fn fill_line(
    renderer: &mut iced::Renderer,
    text_bounds: Rectangle,
    metrics: &LineMetrics,
    color: Color,
) {
    for visual in &metrics.visuals {
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(text_bounds.x, text_bounds.y + visual.top),
                    Size::new(text_bounds.width, visual.height),
                ),
                ..renderer::Quad::default()
            },
            color,
        );
    }
}

/// Fills one character span of a line, split across wrapped visual lines.
#[allow(clippy::too_many_arguments)]
fn draw_span(
    renderer: &mut iced::Renderer,
    text_bounds: Rectangle,
    metrics: &LineMetrics,
    start: usize,
    end: usize,
    color: Color,
    inset: f32,
) {
    let start = metrics.byte_at(start);
    let end = metrics.byte_at(end);

    for rect in metrics.span_rects_bytes(start, end) {
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle::new(
                    Point::new(text_bounds.x + rect.x, text_bounds.y + rect.y + inset / 2.0),
                    Size::new(rect.width, (rect.height - inset).max(1.0)),
                ),
                ..renderer::Quad::default()
            },
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_hit_covers_the_whole_construct() {
        let text = "see [docs](https://example.com/a) now";
        let start = text.find('[').unwrap();
        let len = "[docs](https://example.com/a)".len();

        for offset in start..start + len {
            assert_eq!(
                link_at_offset(text, offset).as_deref(),
                Some("https://example.com/a"),
                "offset {offset}"
            );
        }

        assert_eq!(link_at_offset(text, start - 1), None);
        assert_eq!(link_at_offset(text, start + len), None);
    }

    #[test]
    fn links_inside_code_are_ignored() {
        assert_eq!(link_at_offset("`[a](b)`", 1), None);
        assert_eq!(link_at_offset("``[a](b)``", 2), None);
        assert_eq!(link_at_offset("```\n[a](b)\n```", 4), None);
        // An unmatched backtick is literal text, not a code span.
        assert_eq!(link_at_offset("`x [a](b)", 3).as_deref(), Some("b"));
    }

    #[test]
    fn image_syntax_is_not_a_link() {
        assert_eq!(link_at_offset("![alt](image.png)", 2), None);

        let text = "![alt](image.png) then [a](b)";
        assert_eq!(
            link_at_offset(text, text.find("[a]").unwrap()).as_deref(),
            Some("b")
        );
    }

    #[test]
    fn finds_each_link_independently() {
        let text = "[a](one) and [b](two)";
        assert_eq!(link_at_offset(text, 0).as_deref(), Some("one"));
        assert_eq!(
            link_at_offset(text, text.find("[b]").unwrap()).as_deref(),
            Some("two")
        );
        assert_eq!(link_at_offset(text, text.find(" and ").unwrap()), None);
    }

    #[test]
    fn empty_urls_are_not_links() {
        assert_eq!(link_at_offset("[a]()", 1), None);
        assert_eq!(link_at_offset("[a](   )", 1), None);
    }

    #[test]
    fn handles_utf8_and_multiline_documents() {
        let text = "第一行\n[链接](https://例子.com)\n尾";
        let start = text.find('[').unwrap();

        assert_eq!(
            link_at_offset(text, start + 1).as_deref(),
            Some("https://例子.com")
        );
        assert_eq!(link_at_offset(text, 0), None);
    }

    #[test]
    fn wrapping_defaults_to_word_and_is_configurable() {
        let content = Content::new("hello");
        let widget = EditorWidget::<()>::new(&content);
        assert_eq!(widget.wrapping, text::Wrapping::Word);

        let widget = widget.wrapping(text::Wrapping::None);
        assert_eq!(widget.wrapping, text::Wrapping::None);

        let widget = widget.wrapping(text::Wrapping::Glyph);
        assert_eq!(widget.wrapping, text::Wrapping::Glyph);
    }

    #[test]
    fn none_wrapping_keeps_a_long_line_on_one_visual_line() {
        let content = Content::new(&"lorem ipsum ".repeat(20));
        let configure = |wrapping| {
            content.configure(
                Size::new(120.0, 400.0),
                iced::Font::default(),
                iced::Pixels(14.0),
                text::LineHeight::default(),
                wrapping,
            );
        };

        configure(text::Wrapping::Word);
        let word_runs = content.editor().buffer().layout_runs().count();

        configure(text::Wrapping::None);
        let none_runs = content.editor().buffer().layout_runs().count();

        assert_eq!(none_runs, 1, "no wrapping should keep one visual line");
        assert!(
            word_runs >= none_runs,
            "word wrapping cannot produce fewer visual lines ({word_runs}) than no wrapping ({none_runs})"
        );
    }
}
