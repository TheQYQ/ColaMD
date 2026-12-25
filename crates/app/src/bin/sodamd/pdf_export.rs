//! Markdown pagination and text-based PDF export.
//!
//! The exporter deliberately uses only parser events and embedded font bytes;
//! it never launches a browser, fetches remote resources or renders pages to
//! images. Positions are calculated from the top of an A4 page and converted
//! to PDF's bottom-left origin when emitting operations.

use std::path::Path;

use printpdf::{
    Actions, Color, ColorArray, FontId, LinkAnnotation, Mm, Op, PaintMode, ParsedFont, PdfDocument,
    PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, RawImage, Rect, Rgb, TextItem,
    XObjectTransform,
};
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};

const PAGE_WIDTH: f32 = 595.276;
const PAGE_HEIGHT: f32 = 841.89;
const MARGIN: f32 = 52.0;
const CONTENT_BOTTOM: f32 = 782.0;
const CONTENT_WIDTH: f32 = PAGE_WIDTH - MARGIN * 2.0;

const INTER_REGULAR: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/Inter-Regular.ttf"
));
const INTER_BOLD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/Inter-Bold.ttf"
));
const NOTO_REGULAR: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/NotoSansSC-Regular.subset.ttf"
));
const NOTO_BOLD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/NotoSansSC-Bold.subset.ttf"
));
const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/JetBrainsMono-Regular.ttf"
));
const EMOJI: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/NotoEmoji-Regular.ttf"
));

/// Renders Markdown to an A4 PDF with selectable, searchable text.
///
/// `source` is the Markdown file when known. Relative image paths are resolved
/// from its parent; unsaved documents use the PDF destination's directory.
pub fn write_pdf(
    markdown: &str,
    title: &str,
    destination: &Path,
    source: Option<&Path>,
) -> Result<(), String> {
    let mut document = PdfDocument::new(title);
    let fonts = Fonts::new(&mut document)?;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let mut parser = Events::new(Parser::new_ext(markdown, options));
    let blocks = parse_blocks(&mut parser, None);
    let base_dir = source
        .and_then(|path| path.parent())
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| destination.parent().unwrap_or_else(|| Path::new(".")));

    let mut layout = Layout {
        document: &mut document,
        fonts: &fonts,
        base_dir,
        pages: vec![Vec::new()],
        y: MARGIN,
    };
    layout.draw_blocks(&blocks, MARGIN, CONTENT_WIDTH);
    layout.finish(title);
    let pages = std::mem::take(&mut layout.pages)
        .into_iter()
        .map(|ops| PdfPage::new(Mm(210.0), Mm(297.0), ops))
        .collect();
    document.with_pages(pages);

    let mut warnings = Vec::new();
    let bytes = document.save(&PdfSaveOptions::default(), &mut warnings);
    sodamd_fs::atomic_write(destination, &bytes).map_err(|error| error.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Regular,
    Bold,
    Mono,
}

struct Face {
    parsed: ParsedFont,
    id: FontId,
}

struct Fonts {
    faces: Vec<Face>,
}

impl Fonts {
    fn new(document: &mut PdfDocument) -> Result<Self, String> {
        let sources = [
            INTER_REGULAR,
            INTER_BOLD,
            MONO,
            NOTO_REGULAR,
            NOTO_BOLD,
            EMOJI,
        ];
        let mut faces = Vec::with_capacity(sources.len());
        for bytes in sources {
            let parsed = ParsedFont::from_bytes(bytes, 0, &mut Vec::new())
                .ok_or_else(|| "embedded PDF font could not be parsed".to_string())?;
            let id = document.add_font(&parsed);
            faces.push(Face { parsed, id });
        }
        Ok(Self { faces })
    }

    fn select(&self, role: Role, character: char) -> usize {
        let primary = match role {
            Role::Regular => 0,
            Role::Bold => 1,
            Role::Mono => 2,
        };
        let fallback = match role {
            Role::Bold => 4,
            _ => 3,
        };
        for index in [primary, fallback, 5, 0] {
            if self.faces[index]
                .parsed
                .lookup_glyph_index(u32::from(character))
                .is_some()
            {
                return index;
            }
        }
        primary
    }

    fn glyph_width(&self, face: usize, character: char, size: f32) -> f32 {
        let parsed = &self.faces[face].parsed;
        let units = f32::from(parsed.font_metrics.units_per_em.max(1));
        let glyph = parsed.lookup_glyph_index(u32::from(character)).unwrap_or(0);
        let advance = parsed
            .get_glyph_width_internal(glyph)
            .map(|width| width as f32)
            .unwrap_or(units * 0.5);
        advance / units * size
    }

    fn text_width(&self, text: &str, role: Role, size: f32) -> f32 {
        text.chars()
            .map(|character| {
                let face = self.select(role, character);
                self.glyph_width(face, character, size)
            })
            .sum()
    }
}

#[derive(Clone, Debug)]
struct Span {
    text: String,
    role: Role,
    link: Option<String>,
}

#[derive(Clone, Debug)]
enum Inline {
    Text(Span),
    Break,
    Image { alt: String, source: String },
}

#[derive(Clone, Debug)]
enum Block {
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Code(String),
    Quote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Table {
        alignments: Vec<Alignment>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

struct Events<'a> {
    parser: Parser<'a>,
    pending: std::collections::VecDeque<Event<'a>>,
}

impl<'a> Iterator for Events<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.pending.pop_front().or_else(|| self.parser.next())
    }
}

impl<'a> Events<'a> {
    fn new(parser: Parser<'a>) -> Self {
        Self {
            parser,
            pending: std::collections::VecDeque::new(),
        }
    }

    fn peek(&mut self) -> Option<&Event<'a>> {
        if self.pending.is_empty()
            && let Some(event) = self.parser.next()
        {
            self.pending.push_back(event);
        }
        self.pending.front()
    }

    fn push_back(&mut self, event: Event<'a>) {
        self.pending.push_front(event);
    }
}

#[derive(Clone, Copy)]
enum BlockStop {
    Item,
    Quote,
}

fn parse_blocks(parser: &mut Events<'_>, stop: Option<BlockStop>) -> Vec<Block> {
    let mut blocks = Vec::new();
    while let Some(event) = parser.next() {
        match event {
            Event::Start(Tag::Paragraph) => {
                blocks.push(Block::Paragraph(parse_inlines(
                    parser,
                    InlineStop::Paragraph,
                )));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let content = parse_inlines(parser, InlineStop::Heading);
                blocks.push(Block::Heading {
                    level: level as u8,
                    content,
                });
            }
            Event::Start(Tag::CodeBlock(_)) => {
                let mut code = String::new();
                for event in parser.by_ref() {
                    match event {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(text) | Event::Code(text) => code.push_str(&text),
                        Event::SoftBreak | Event::HardBreak => code.push('\n'),
                        _ => {}
                    }
                }
                blocks.push(Block::Code(code));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                blocks.push(Block::Quote(parse_blocks(parser, Some(BlockStop::Quote))));
            }
            Event::Start(Tag::List(start)) => {
                blocks.push(parse_list(parser, start));
            }
            Event::Start(Tag::Table(alignments)) => {
                blocks.push(parse_table(parser, alignments));
            }
            Event::Rule => blocks.push(Block::Rule),
            Event::End(end)
                if stop.is_some_and(|stop| match stop {
                    BlockStop::Item => matches!(end, TagEnd::Item),
                    BlockStop::Quote => matches!(end, TagEnd::BlockQuote(_)),
                }) =>
            {
                return blocks;
            }
            _ => {}
        }
    }
    blocks
}

fn parse_list(parser: &mut Events<'_>, start: Option<u64>) -> Block {
    let mut items = Vec::new();
    while let Some(event) = parser.next() {
        match event {
            Event::Start(Tag::Item) => {
                let mut item = Vec::new();
                if !matches!(parser.peek(), Some(Event::Start(Tag::Paragraph))) {
                    let (tight, ended) = parse_inlines_until(parser, InlineStop::Item);
                    if !tight.is_empty() {
                        item.push(Block::Paragraph(tight));
                    }
                    if ended {
                        items.push(item);
                        continue;
                    }
                }
                item.extend(parse_blocks(parser, Some(BlockStop::Item)));
                items.push(item);
            }
            Event::End(TagEnd::List(_)) => break,
            _ => {}
        }
    }
    Block::List {
        ordered: start.is_some(),
        start: start.unwrap_or(1),
        items,
    }
}

fn parse_table(parser: &mut Events<'_>, alignments: Vec<Alignment>) -> Block {
    let mut rows = Vec::new();
    let mut row: Option<Vec<Vec<Inline>>> = None;
    while let Some(event) = parser.next() {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => row = Some(Vec::new()),
            Event::Start(Tag::TableCell) => {
                let cell = parse_inlines(parser, InlineStop::TableCell);
                if let Some(row) = row.as_mut() {
                    row.push(cell);
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                if let Some(row) = row.take() {
                    rows.push(row);
                }
            }
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }
    Block::Table { alignments, rows }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineStop {
    Paragraph,
    Heading,
    TableCell,
    Link,
    Emphasis,
    Strong,
    Item,
}

fn parse_inlines(parser: &mut Events<'_>, stop: InlineStop) -> Vec<Inline> {
    parse_inlines_until(parser, stop).0
}

fn parse_inlines_until(parser: &mut Events<'_>, stop: InlineStop) -> (Vec<Inline>, bool) {
    let mut content = Vec::new();
    let mut role = Role::Regular;
    let mut link = None;
    let ended = parse_inlines_inner(parser, stop, &mut content, &mut role, &mut link);
    (content, ended)
}

fn parse_inlines_inner(
    parser: &mut Events<'_>,
    stop: InlineStop,
    output: &mut Vec<Inline>,
    role: &mut Role,
    link: &mut Option<String>,
) -> bool {
    while let Some(event) = parser.next() {
        if stop == InlineStop::Item
            && matches!(
                event,
                Event::Start(
                    Tag::List(_)
                        | Tag::BlockQuote(_)
                        | Tag::CodeBlock(_)
                        | Tag::Table(_)
                        | Tag::Heading { .. }
                )
            )
        {
            parser.push_back(event);
            return false;
        }
        match event {
            Event::End(end) if inline_end_matches(stop, &end) => return true,
            Event::Start(Tag::Strong) => {
                let previous = *role;
                *role = Role::Bold;
                parse_inlines_inner(parser, InlineStop::Strong, output, role, link);
                *role = previous;
            }
            Event::Start(Tag::Emphasis) => {
                parse_inlines_inner(parser, InlineStop::Emphasis, output, role, link);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let previous = link.replace(dest_url.to_string());
                parse_inlines_inner(parser, InlineStop::Link, output, role, link);
                *link = previous;
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let mut alt = String::new();
                let mut depth = 1;
                for event in parser.by_ref() {
                    match event {
                        Event::Start(Tag::Image { .. }) => depth += 1,
                        Event::End(TagEnd::Image) => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                        Event::SoftBreak | Event::HardBreak => alt.push(' '),
                        _ => {}
                    }
                }
                output.push(Inline::Image {
                    alt,
                    source: dest_url.to_string(),
                });
            }
            Event::Text(text) => push_text(output, &text, *role, link.clone()),
            Event::Code(code) => push_text(output, &code, Role::Mono, link.clone()),
            Event::SoftBreak => output.push(Inline::Text(Span {
                text: if stop == InlineStop::Item {
                    "\n".to_string()
                } else {
                    " ".to_string()
                },
                role: *role,
                link: link.clone(),
            })),
            Event::HardBreak => output.push(Inline::Break),
            Event::TaskListMarker(checked) => push_text(
                output,
                if checked { "[x] " } else { "[ ] " },
                Role::Mono,
                link.clone(),
            ),
            Event::Html(html) => push_text(output, &html, *role, link.clone()),
            _ => {}
        }
    }
    false
}

fn inline_end_matches(stop: InlineStop, end: &TagEnd) -> bool {
    match stop {
        InlineStop::Paragraph => matches!(end, TagEnd::Paragraph),
        InlineStop::Heading => matches!(end, TagEnd::Heading(_)),
        InlineStop::TableCell => matches!(end, TagEnd::TableCell),
        InlineStop::Link => matches!(end, TagEnd::Link),
        InlineStop::Emphasis => matches!(end, TagEnd::Emphasis),
        InlineStop::Strong => matches!(end, TagEnd::Strong),
        InlineStop::Item => matches!(end, TagEnd::Item),
    }
}

fn push_text(output: &mut Vec<Inline>, text: &str, role: Role, link: Option<String>) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text(previous)) = output.last_mut()
        && previous.role == role
        && previous.link == link
    {
        previous.text.push_str(text);
        return;
    }
    output.push(Inline::Text(Span {
        text: text.to_string(),
        role,
        link,
    }));
}

#[derive(Clone, Debug)]
struct Run {
    text: String,
    role: Role,
    link: Option<String>,
}

impl Run {
    fn style_key(&self) -> (Role, Option<&str>) {
        (self.role, self.link.as_deref())
    }
}

type Line = Vec<Run>;

struct Layout<'a> {
    document: &'a mut PdfDocument,
    fonts: &'a Fonts,
    base_dir: &'a Path,
    pages: Vec<Vec<Op>>,
    y: f32,
}

impl Layout<'_> {
    fn finish(&mut self, title: &str) {
        let title_size = 8.5;
        let running_title = title;
        for (index, ops) in self.pages.iter_mut().enumerate() {
            if index > 0 {
                append_text(
                    ops,
                    self.fonts,
                    MARGIN,
                    PAGE_HEIGHT - 34.0,
                    title_size,
                    &[Run {
                        text: running_title.to_string(),
                        role: Role::Regular,
                        link: None,
                    }],
                    gray(0.42),
                );
            }
            let page_number = (index + 1).to_string();
            let width = self
                .fonts
                .text_width(&page_number, Role::Regular, title_size);
            let x = (PAGE_WIDTH - width) / 2.0;
            append_text(
                ops,
                self.fonts,
                x,
                PAGE_HEIGHT - 34.0,
                title_size,
                &[Run {
                    text: page_number,
                    role: Role::Regular,
                    link: None,
                }],
                gray(0.42),
            );
        }
    }

    fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.y = MARGIN;
    }

    fn ensure(&mut self, height: f32) {
        if self.y + height > CONTENT_BOTTOM && self.y > MARGIN + 0.5 {
            self.new_page();
        }
    }

    fn ops(&mut self) -> &mut Vec<Op> {
        let page = self.pages.len() - 1;
        &mut self.pages[page]
    }

    fn draw_blocks(&mut self, blocks: &[Block], left: f32, width: f32) {
        for block in blocks {
            match block {
                Block::Heading { level, content } => {
                    let size = heading_size(*level);
                    let before = if self.y <= MARGIN + 1.0 {
                        0.0
                    } else {
                        match level {
                            1 => 14.0,
                            2 => 12.0,
                            _ => 9.0,
                        }
                    };
                    self.y += before;
                    let lines = self.wrap_inlines(content, width, size);
                    let line_height = size * 1.35;
                    self.ensure(line_height * lines.len() as f32 + 8.0);
                    for line in &lines {
                        self.draw_line(line, left, size, line_height, gray(0.1));
                    }
                    self.y += 7.0;
                }
                Block::Paragraph(content) => {
                    self.draw_paragraph(content, left, width, 10.8, 17.2, 7.0);
                }
                Block::Code(code) => self.draw_code(code, left, width),
                Block::Quote(children) => {
                    let start = self.y;
                    self.draw_blocks(children, left + 16.0, width - 16.0);
                    let end = self.y - 4.0;
                    if end > start {
                        push_fill_rect(self.ops(), left + 3.0, start, 2.0, end - start, gray(0.72));
                    }
                    self.y += 4.0;
                }
                Block::List {
                    ordered,
                    start,
                    items,
                } => {
                    for (index, item) in items.iter().enumerate() {
                        let marker = if *ordered {
                            format!("{}.", start.saturating_add(index as u64))
                        } else {
                            "•".to_string()
                        };
                        let marker_size = 10.5;
                        self.ensure(18.0);
                        let marker_width =
                            self.fonts.text_width(&marker, Role::Regular, marker_size);
                        let marker_line = vec![Run {
                            text: marker,
                            role: Role::Regular,
                            link: None,
                        }];
                        let marker_top = self.y;
                        self.draw_text_at(
                            &marker_line,
                            left + 14.0 - marker_width.min(14.0),
                            marker_top,
                            marker_size,
                            gray(0.25),
                        );
                        self.draw_blocks(item, left + 18.0, width - 18.0);
                        self.y += 2.0;
                    }
                    self.y += 5.0;
                }
                Block::Table { alignments, rows } => {
                    self.draw_table(alignments, rows, left, width);
                }
                Block::Rule => {
                    self.ensure(18.0);
                    self.y += 7.0;
                    let top = self.y;
                    push_fill_rect(self.ops(), left, top, width, 0.7, gray(0.78));
                    self.y += 11.0;
                }
            }
        }
    }

    fn draw_paragraph(
        &mut self,
        content: &[Inline],
        left: f32,
        width: f32,
        size: f32,
        line_height: f32,
        after: f32,
    ) {
        if let Some((_, source)) = single_image(content)
            && let Some(raw) = self.load_image(source)
        {
            let natural_width = raw.width.max(1) as f32;
            let natural_height = raw.height.max(1) as f32;
            let scale = (width / natural_width).min(340.0 / natural_height).min(1.0);
            let image_height = natural_height * scale;
            self.ensure(image_height + 10.0);
            let top = self.y;
            let id = self.document.add_image(&raw);
            self.ops().push(Op::UseXobject {
                id,
                transform: XObjectTransform {
                    translate_x: Some(Pt(left)),
                    translate_y: Some(Pt(PAGE_HEIGHT - top - image_height)),
                    scale_x: Some(scale),
                    scale_y: Some(scale),
                    dpi: Some(72.0),
                    ..Default::default()
                },
            });
            self.y += image_height + 9.0;
            return;
        }

        let fallback;
        let content = if single_image(content).is_some() {
            fallback = vec![Inline::Text(Span {
                text: inline_text(content),
                role: Role::Regular,
                link: None,
            })];
            &fallback
        } else {
            content
        };

        let lines = self.wrap_inlines(content, width, size);
        for line in &lines {
            self.ensure(line_height);
            self.draw_line(line, left, size, line_height, gray(0.12));
        }
        self.y += after;
    }

    fn load_image(&self, source: &str) -> Option<RawImage> {
        const MAX_PDF_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
        const MAX_PDF_IMAGE_DIM: u32 = 16_384;
        const MAX_PDF_IMAGE_PIXELS: u64 = 33_554_432;

        let lower = source.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("data:")
            || source.starts_with("//")
            || source.starts_with(r"\\")
            || lower.starts_with(r"\\?\unc\")
        {
            return None;
        }
        let local_source = if lower.starts_with("file://") {
            let rest = &source["file://".len()..];
            if !rest.starts_with('/') {
                // Reject `file://host/share` URIs that trigger network requests.
                return None;
            }
            #[cfg(windows)]
            {
                let trimmed = rest.strip_prefix('/').unwrap_or(rest);
                if trimmed.as_bytes().get(1) == Some(&b':') {
                    trimmed
                } else {
                    rest
                }
            }
            #[cfg(not(windows))]
            {
                rest
            }
        } else if lower.starts_with("file:") {
            return None;
        } else {
            source
        };
        let path = Path::new(local_source);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.base_dir.join(path)
        };
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() > MAX_PDF_IMAGE_BYTES
        {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w > MAX_PDF_IMAGE_DIM
            || h > MAX_PDF_IMAGE_DIM
            || (w as u64) * (h as u64) > MAX_PDF_IMAGE_PIXELS
        {
            return None;
        }
        RawImage::decode_from_bytes(&bytes, &mut Vec::new()).ok()
    }

    fn draw_code(&mut self, code: &str, left: f32, width: f32) {
        const SIZE: f32 = 9.0;
        const LEADING: f32 = 13.5;
        self.y += 4.0;
        for source_line in code.split('\n') {
            let line = vec![Run {
                text: if source_line.is_empty() {
                    " ".to_string()
                } else {
                    source_line.trim_end_matches('\r').to_string()
                },
                role: Role::Mono,
                link: None,
            }];
            let wrapped = self.wrap_line(&line, width - 20.0, SIZE);
            for visual_line in wrapped {
                self.ensure(LEADING + 2.0);
                let top = self.y;
                push_fill_rect(self.ops(), left, top, width, LEADING + 2.0, gray(0.955));
                self.draw_text_at(&visual_line, left + 10.0, top, SIZE, gray(0.16));
                self.y += LEADING + 2.0;
            }
        }
        self.y += 8.0;
    }

    fn draw_table(
        &mut self,
        alignments: &[Alignment],
        rows: &[Vec<Vec<Inline>>],
        left: f32,
        width: f32,
    ) {
        if rows.is_empty() {
            return;
        }
        let columns = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(alignments.len());
        if columns == 0 {
            return;
        }
        let sizes = self.table_column_widths(rows, columns, width);
        let mut drawn_header = false;
        for (row_index, row) in rows.iter().enumerate() {
            let is_header = row_index == 0;
            let cell_lines = self.table_cell_lines(row, columns, &sizes, is_header);
            let height = table_row_height(&cell_lines);
            if self.y + height > CONTENT_BOTTOM && self.y > MARGIN + 1.0 {
                self.new_page();
                if drawn_header && !is_header {
                    let header_lines = self.table_cell_lines(&rows[0], columns, &sizes, true);
                    let header_height = table_row_height(&header_lines);
                    self.draw_table_row(
                        &header_lines,
                        alignments,
                        &sizes,
                        left,
                        MARGIN,
                        header_height,
                        true,
                    );
                    self.y += header_height;
                }
            }
            let top = self.y;
            self.draw_table_row(
                &cell_lines,
                alignments,
                &sizes,
                left,
                top,
                height,
                is_header,
            );
            self.y += height;
            if is_header {
                drawn_header = true;
            }
        }
        self.y += 10.0;
    }

    fn table_column_widths(
        &self,
        rows: &[Vec<Vec<Inline>>],
        columns: usize,
        width: f32,
    ) -> Vec<f32> {
        let mut weights = vec![42.0_f32; columns];
        for row in rows {
            for (column, cell) in row.iter().enumerate() {
                let text = inline_text(cell);
                let widest = text
                    .split_whitespace()
                    .map(|word| self.fonts.text_width(word, Role::Regular, 9.3))
                    .fold(0.0_f32, f32::max);
                weights[column] = weights[column].max((widest + 14.0).min(190.0));
            }
        }
        let total: f32 = weights.iter().sum();
        weights
            .iter()
            .map(|weight| width * weight / total)
            .collect()
    }

    fn table_cell_lines(
        &self,
        row: &[Vec<Inline>],
        columns: usize,
        widths: &[f32],
        header: bool,
    ) -> Vec<Vec<Line>> {
        (0..columns)
            .map(|column| {
                let cell = row.get(column).map(Vec::as_slice).unwrap_or(&[]);
                let role = if header { Role::Bold } else { Role::Regular };
                let mut lines = self.wrap_inlines_with_role(cell, widths[column] - 12.0, 9.3, role);
                if header {
                    for line in &mut lines {
                        for run in line {
                            if run.role != Role::Mono {
                                run.role = Role::Bold;
                            }
                        }
                    }
                }
                lines
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_table_row(
        &mut self,
        cells: &[Vec<Line>],
        alignments: &[Alignment],
        widths: &[f32],
        left: f32,
        top: f32,
        height: f32,
        header: bool,
    ) {
        if header {
            push_fill_rect(
                self.ops(),
                left,
                top,
                widths.iter().sum(),
                height,
                gray(0.955),
            );
        }
        let mut x = left;
        for (column, lines) in cells.iter().enumerate() {
            let cell_width = widths[column];
            push_stroke_rect(self.ops(), x, top, cell_width, height, gray(0.78));
            for (index, line) in lines.iter().enumerate() {
                let line_width = line_width(line, self.fonts, 9.3);
                let alignment = alignments.get(column).unwrap_or(&Alignment::None);
                let text_x = match alignment {
                    Alignment::Center => x + 6.0 + (cell_width - 12.0 - line_width) / 2.0,
                    Alignment::Right => x + cell_width - 6.0 - line_width,
                    _ => x + 6.0,
                };
                let line_top = top + 5.0 + index as f32 * 13.4;
                self.draw_text_at(line, text_x, line_top, 9.3, gray(0.13));
            }
            x += cell_width;
        }
    }

    fn wrap_inlines(&self, content: &[Inline], width: f32, size: f32) -> Vec<Line> {
        wrap_inlines_with_role(self.fonts, content, width, size, Role::Regular)
    }

    fn wrap_inlines_with_role(
        &self,
        content: &[Inline],
        width: f32,
        size: f32,
        default_role: Role,
    ) -> Vec<Line> {
        wrap_inlines_with_role(self.fonts, content, width, size, default_role)
    }

    fn wrap_line(&self, line: &Line, width: f32, size: f32) -> Vec<Line> {
        let text = line.iter().map(|run| run.text.as_str()).collect::<String>();
        wrap_inlines_with_role(
            self.fonts,
            &[Inline::Text(Span {
                text,
                role: Role::Mono,
                link: None,
            })],
            width,
            size,
            Role::Mono,
        )
    }

    fn draw_line(&mut self, line: &Line, left: f32, size: f32, leading: f32, color: Color) {
        self.draw_text_at(line, left, self.y, size, color);
        self.y += leading;
    }

    fn draw_text_at(&mut self, line: &Line, left: f32, top: f32, size: f32, color: Color) {
        let fonts = self.fonts;
        let ops = self.ops();
        append_text(
            ops,
            fonts,
            left,
            PAGE_HEIGHT - top - size,
            size,
            line,
            color,
        );
    }
}

fn wrap_inlines_with_role(
    fonts: &Fonts,
    content: &[Inline],
    width: f32,
    size: f32,
    default_role: Role,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current = Line::new();
    let mut current_width = 0.0;

    for inline in content {
        match inline {
            Inline::Break => finish_line(&mut lines, &mut current, &mut current_width, fonts, size),
            Inline::Image { alt, .. } => push_wrapped_text(
                fonts,
                &mut lines,
                &mut current,
                &mut current_width,
                alt,
                default_role,
                None,
                width,
                size,
            ),
            Inline::Text(span) => push_wrapped_text(
                fonts,
                &mut lines,
                &mut current,
                &mut current_width,
                &span.text,
                span.role,
                span.link.clone(),
                width,
                size,
            ),
        }
    }
    finish_line(&mut lines, &mut current, &mut current_width, fonts, size);
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn push_wrapped_text(
    fonts: &Fonts,
    lines: &mut Vec<Line>,
    current: &mut Line,
    current_width: &mut f32,
    text: &str,
    role: Role,
    link: Option<String>,
    width: f32,
    size: f32,
) {
    for token in line_tokens(text) {
        if token == "\n" {
            finish_line(lines, current, current_width, fonts, size);
            continue;
        }
        let mut run = Run {
            text: token.to_string(),
            role,
            link: link.clone(),
        };
        let token_width = fonts.text_width(token, role, size);
        let leading_space = token.chars().next().is_some_and(char::is_whitespace);
        if leading_space && current.is_empty() {
            continue;
        }
        if *current_width + token_width <= width || current.is_empty() {
            if token_width > width && !token.chars().all(char::is_whitespace) {
                for character in token.chars() {
                    let character = character.to_string();
                    let character_width = fonts.text_width(&character, role, size);
                    if *current_width + character_width > width && !current.is_empty() {
                        finish_line(lines, current, current_width, fonts, size);
                    }
                    push_run(
                        current,
                        &mut Run {
                            text: character,
                            role,
                            link: link.clone(),
                        },
                    );
                    *current_width += character_width;
                }
            } else {
                push_run(current, &mut run);
                *current_width += token_width;
            }
        } else {
            while current
                .last()
                .is_some_and(|run| run.text.chars().all(char::is_whitespace))
            {
                if let Some(run) = current.pop() {
                    *current_width -= fonts.text_width(&run.text, role, size);
                }
            }
            finish_line(lines, current, current_width, fonts, size);
            if !leading_space {
                push_run(current, &mut run);
                *current_width += token_width;
            }
        }
    }
}

fn heading_size(level: u8) -> f32 {
    match level {
        1 => 23.0,
        2 => 18.5,
        3 => 15.5,
        4 => 13.2,
        5 => 11.8,
        _ => 11.0,
    }
}

fn single_image(content: &[Inline]) -> Option<(&str, &str)> {
    let mut found = None;
    for inline in content {
        match inline {
            Inline::Image { alt, source } if found.is_none() => {
                found = Some((alt.as_str(), source.as_str()))
            }
            Inline::Text(span) if span.text.trim().is_empty() => {}
            _ => return None,
        }
    }
    found
}

fn inline_text(content: &[Inline]) -> String {
    let mut output = String::new();
    for inline in content {
        match inline {
            Inline::Text(span) => output.push_str(&span.text),
            Inline::Break => output.push(' '),
            Inline::Image { alt, .. } => output.push_str(alt),
        }
    }
    output
}

fn table_row_height(lines: &[Vec<Line>]) -> f32 {
    let line_count = lines.iter().map(Vec::len).max().unwrap_or(1).max(1);
    10.0 + line_count as f32 * 13.4
}

fn line_width(line: &Line, fonts: &Fonts, size: f32) -> f32 {
    line.iter()
        .map(|run| fonts.text_width(&run.text, run.role, size))
        .sum()
}

fn finish_line(
    lines: &mut Vec<Line>,
    current: &mut Line,
    width: &mut f32,
    fonts: &Fonts,
    size: f32,
) {
    while current
        .last()
        .is_some_and(|run| run.text.chars().all(char::is_whitespace))
    {
        if let Some(run) = current.pop() {
            *width -= fonts.text_width(&run.text, run.role, size);
        }
    }
    if !current.is_empty() {
        lines.push(std::mem::take(current));
    }
    *width = 0.0;
}

fn push_run(line: &mut Line, run: &mut Run) {
    if let Some(previous) = line.last_mut()
        && previous.style_key() == run.style_key()
    {
        previous.text.push_str(&run.text);
        return;
    }
    line.push(run.clone());
}

fn line_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut ascii_word = false;
    for (index, character) in text.char_indices() {
        let whitespace = character.is_whitespace();
        let group = character.is_ascii_alphanumeric() || (!character.is_ascii() && !whitespace);
        if let Some(begin) = start {
            if whitespace || group != ascii_word || (!group && !whitespace) {
                tokens.push(&text[begin..index]);
                start = Some(index);
                ascii_word = group;
            }
        } else {
            start = Some(index);
            ascii_word = group;
        }
        if whitespace {
            tokens.push(&text[index..index + character.len_utf8()]);
            start = None;
        }
    }
    if let Some(start) = start {
        tokens.push(&text[start..]);
    }
    tokens
}

fn append_text(
    ops: &mut Vec<Op>,
    fonts: &Fonts,
    x: f32,
    baseline: f32,
    size: f32,
    line: &[Run],
    color: Color,
) {
    let mut cursor_x = x;
    for run in line {
        let mut segments: Vec<(usize, String)> = Vec::new();
        for character in run.text.chars() {
            let face = fonts.select(run.role, character);
            if segments
                .last()
                .is_some_and(|(previous, text)| *previous == face && !text.ends_with('\n'))
            {
                segments
                    .last_mut()
                    .expect("segment checked")
                    .1
                    .push(character);
            } else {
                segments.push((face, character.to_string()));
            }
        }
        for (face, text) in segments {
            let font = PdfFontHandle::External(fonts.faces[face].id.clone());
            let width = fonts.text_width(&text, run.role, size);
            ops.push(Op::SaveGraphicsState);
            ops.push(Op::StartTextSection);
            ops.push(Op::SetFont {
                font,
                size: Pt(size),
            });
            ops.push(Op::SetFillColor {
                col: if run.link.is_some() {
                    Color::Rgb(Rgb {
                        r: 0.05,
                        g: 0.32,
                        b: 0.62,
                        icc_profile: None,
                    })
                } else {
                    color.clone()
                },
            });
            ops.push(Op::SetTextCursor {
                pos: Point {
                    x: Pt(cursor_x),
                    y: Pt(baseline),
                },
            });
            ops.push(Op::ShowText {
                items: vec![TextItem::Text(text)],
            });
            ops.push(Op::EndTextSection);
            ops.push(Op::RestoreGraphicsState);
            if let Some(url) = &run.link
                && is_safe_pdf_uri(url)
            {
                let top = PAGE_HEIGHT - baseline - size * 0.85;
                let height = size * 1.3;
                ops.push(Op::LinkAnnotation {
                    link: LinkAnnotation::new(
                        Rect::from_xywh(
                            Pt(cursor_x),
                            Pt(PAGE_HEIGHT - top - height),
                            Pt(width.max(2.0)),
                            Pt(height),
                        ),
                        Actions::uri(url.clone()),
                        None,
                        Some(ColorArray::Rgb([0.05, 0.32, 0.62])),
                        None,
                    ),
                });
            }
            cursor_x += width;
        }
    }
}

fn is_safe_pdf_uri(url: &str) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn gray(value: f32) -> Color {
    Color::Rgb(Rgb {
        r: value,
        g: value,
        b: value,
        icc_profile: None,
    })
}

fn push_fill_rect(ops: &mut Vec<Op>, left: f32, top: f32, width: f32, height: f32, color: Color) {
    ops.push(Op::SetFillColor { col: color });
    ops.push(Op::DrawRectangle {
        rectangle: Rect {
            x: Pt(left),
            y: Pt(PAGE_HEIGHT - top - height),
            width: Pt(width),
            height: Pt(height),
            mode: Some(PaintMode::Fill),
            winding_order: None,
        },
    });
}

fn push_stroke_rect(ops: &mut Vec<Op>, left: f32, top: f32, width: f32, height: f32, color: Color) {
    ops.push(Op::SetOutlineColor { col: color });
    ops.push(Op::SetOutlineThickness { pt: Pt(0.55) });
    ops.push(Op::DrawRectangle {
        rectangle: Rect {
            x: Pt(left),
            y: Pt(PAGE_HEIGHT - top - height),
            width: Pt(width),
            height: Pt(height),
            mode: Some(PaintMode::Stroke),
            winding_order: None,
        },
    });
}

#[cfg(test)]
mod tests {
    use super::{PdfDocument, Role, write_pdf};
    use std::path::{Path, PathBuf};

    fn destination(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("sodamd-pdf-{name}-{}.pdf", std::process::id()))
    }

    fn export(markdown: &str, path: &Path) {
        write_pdf(markdown, "测试 PDF", path, None).expect("PDF written");
    }

    fn read_pdf(path: &Path) -> printpdf::PdfDocument {
        let bytes = std::fs::read(path).expect("PDF read back");
        assert!(bytes.starts_with(b"%PDF-"));
        printpdf::PdfDocument::parse(
            &bytes,
            &printpdf::PdfParseOptions::default(),
            &mut Vec::new(),
        )
        .expect("generated PDF parses")
    }

    fn visible_text(document: &printpdf::PdfDocument) -> String {
        document
            .extract_text()
            .into_iter()
            .map(|page| page.concat())
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    #[test]
    fn writes_searchable_chinese_english_and_code() {
        let path = destination("basic");
        let markdown = "# 标题 Title\n\n中文段落与 English paragraph。\n\n\
                        ```rust\nfn main() { println!(\"代码\"); }\n```\n\n\
                        [链接](https://example.com) ![缺失图片](missing.png)";
        export(markdown, &path);
        let document = read_pdf(&path);
        let text = visible_text(&document);
        assert!(text.contains("标题Title"), "{text}");
        assert!(text.contains("中文段落与Englishparagraph"), "{text}");
        assert!(text.contains("fnmain(){println!(\"代码\");}"), "{text}");
        assert!(text.contains("链接"), "{text}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn compact_and_nested_list_items_keep_their_text() {
        let path = destination("lists");
        export(
            "- first item\n- second item\n  1. nested one\n  2. nested two\n\n\
             - loose item\n\n  continuation\n",
            &path,
        );
        let text = visible_text(&read_pdf(&path));
        for expected in [
            "firstitem",
            "seconditem",
            "nestedone",
            "nestedtwo",
            "looseitem",
            "continuation",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_image_only_replaces_that_image() {
        let path = destination("broken-image");
        export(
            "before\n\n![**可显示的** `替代文字`](definitely-missing.png)\n\nafter",
            &path,
        );
        let text = visible_text(&read_pdf(&path));
        assert!(text.contains("可显示的替代文字"), "{text}");
        assert!(text.contains("before") && text.contains("after"), "{text}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn relative_local_image_is_embedded_as_xobject() {
        let directory = std::env::temp_dir().join(format!(
            "sodamd-pdf-image-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&directory).expect("temporary image directory");
        let image_path = directory.join("pixel.png");
        image::RgbImage::new(48, 24)
            .save(&image_path)
            .expect("write fixture PNG");
        let markdown_path = directory.join("document.md");
        std::fs::write(&markdown_path, "![local](pixel.png)").expect("write source");
        let pdf_path = directory.join("document.pdf");
        write_pdf(
            "![local](pixel.png)",
            "image",
            &pdf_path,
            Some(&markdown_path),
        )
        .expect("PDF with image");
        let bytes = std::fs::read(&pdf_path).expect("read PDF");
        let compact = bytes.windows(14).any(|window| window == b"/Subtype/Image");
        let spaced = bytes.windows(15).any(|window| window == b"/Subtype /Image");
        assert!(compact || spaced, "PDF has no image XObject");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn rejects_unc_image_paths_and_unsafe_link_schemes() {
        let mut document = PdfDocument::new("test");
        let fonts = super::Fonts::new(&mut document).expect("fonts");
        let layout = super::Layout {
            document: &mut document,
            fonts: &fonts,
            base_dir: Path::new("."),
            pages: vec![Vec::new()],
            y: super::MARGIN,
        };
        for blocked in [
            r"\\attacker\share\a.png",
            "//attacker/share/a.png",
            r"\\?\UNC\attacker\share\a.png",
            "file://attacker/share/a.png",
            "HTTPS://example.com/a.png",
            "DATA:image/png;base64,AAAA",
        ] {
            assert!(layout.load_image(blocked).is_none(), "blocked {blocked}");
        }
        assert!(super::is_safe_pdf_uri("https://example.com"));
        assert!(super::is_safe_pdf_uri("HTTP://example.com"));
        assert!(super::is_safe_pdf_uri("mailto:a@example.com"));
        assert!(!super::is_safe_pdf_uri("javascript:alert(1)"));
        assert!(!super::is_safe_pdf_uri("file:///etc/passwd"));
    }

    #[test]
    fn long_document_gets_multiple_pages_and_page_numbers() {
        let path = destination("pagination");
        let markdown = (0..120)
            .map(|i| format!("第 {i} 段 Chinese paragraph with enough words to wrap.\n\n"))
            .collect::<String>();
        export(&markdown, &path);
        let document = read_pdf(&path);
        assert!(document.pages.len() > 1, "expected several pages");
        let text = visible_text(&document);
        assert!(text.contains("第119段"), "{text}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn breaks_long_ascii_without_losing_characters() {
        let fonts = FontsForTest::new();
        let line = "x".repeat(1_000);
        let lines = fonts.wrap(&line, 100.0);
        assert!(lines.len() > 5);
        let reconstructed: String = lines
            .iter()
            .flat_map(|line| line.iter().map(|run| run.text.as_str()))
            .collect();
        assert_eq!(reconstructed, line);
    }

    #[test]
    fn embedded_cjk_subsets_cover_non_gb2312_gbk_hanzi() {
        let samples = "喆镕堃垚玥珺旻犇骉繁體臺灣電腦軟體網閱讀編輯・";
        for (name, bytes) in [
            ("NotoSansSC-Regular", super::NOTO_REGULAR),
            ("NotoSansSC-Bold", super::NOTO_BOLD),
        ] {
            let parsed = super::ParsedFont::from_bytes(bytes, 0, &mut Vec::new())
                .unwrap_or_else(|| panic!("{name} failed to parse"));
            let missing: String = samples
                .chars()
                .filter(|ch| parsed.lookup_glyph_index(u32::from(*ch)).is_none())
                .collect();
            assert!(missing.is_empty(), "{name} missing glyphs: {missing}");
        }
    }

    struct FontsForTest(super::Fonts);

    impl FontsForTest {
        fn new() -> Self {
            let mut document = PdfDocument::new("test");
            Self(super::Fonts::new(&mut document).expect("fonts"))
        }

        fn wrap(&self, text: &str, width: f32) -> Vec<Vec<super::Run>> {
            super::wrap_inlines_with_role(
                &self.0,
                &[super::Inline::Text(super::Span {
                    text: text.to_string(),
                    role: Role::Regular,
                    link: None,
                })],
                width,
                10.0,
                Role::Regular,
            )
        }
    }
}
