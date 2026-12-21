//! Byte-accurate source ranges for GFM tables.
//!
//! Row and cell ranges are relative to the whole document. Line ranges exclude
//! the line ending, while a table's range includes its final line ending when
//! present. Pipes inside code spans still need escaping in GFM, so only a
//! backslash-escaped pipe is treated as a cell separator.

use std::ops::Range;

pub use super::ColumnAlign;

/// One parsed row; row ranges exclude the CRLF/LF line ending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRow {
    pub range: Range<usize>,
    pub cells: Vec<TableCell>,
}

/// A cell's raw span and its trimmed content span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCell {
    /// The cell between its delimiters, including surrounding padding.
    pub range: Range<usize>,
    /// The trimmed content, always a valid char boundary range. An empty cell
    /// has a zero-width range at the end of its leading whitespace.
    pub content: Range<usize>,
}

/// A complete header, delimiter and contiguous pipe-bearing body rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    /// From the first header byte through the final row's line ending.
    pub range: Range<usize>,
    pub header: TableRow,
    pub delimiter: TableRow,
    /// Body row zero is source row index 2.
    pub body: Vec<TableRow>,
    /// Delimiter alignments, in header column order; `None` means default.
    pub alignments: Vec<Option<ColumnAlign>>,
}

impl TableBlock {
    /// The number of columns declared by the header and delimiter.
    pub fn column_count(&self) -> usize {
        self.alignments.len()
    }

    /// Source row `0` is the header, `1` the delimiter and `2..` the body.
    pub fn row(&self, row: usize) -> Option<&TableRow> {
        match row {
            0 => Some(&self.header),
            1 => Some(&self.delimiter),
            _ => self.body.get(row - 2),
        }
    }

    /// All editable cells as `(source row, column, cell)`, skipping the
    /// delimiter row. Ragged body rows enumerate only the cells present.
    pub fn editable_cells(&self) -> impl Iterator<Item = (usize, usize, &TableCell)> + '_ {
        let header = self
            .header
            .cells
            .iter()
            .enumerate()
            .map(|(col, cell)| (0, col, cell));
        let body = self.body.iter().enumerate().flat_map(|(row, line)| {
            line.cells
                .iter()
                .enumerate()
                .map(move |(col, cell)| (row + 2, col, cell))
        });
        header.chain(body)
    }
}

/// Identifies an editable cell by table and source row/column indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellLocation {
    pub table: usize,
    /// `0` is the header and `2` is the first body row.
    pub row: usize,
    pub col: usize,
}

/// The result of replacing one cell's trimmed content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellReplacement {
    pub text: String,
    /// The replacement's span in `text`.
    pub content: Range<usize>,
    /// A byte caret at the end of the replacement.
    pub cursor: usize,
}

/// Finds all structurally valid tables outside fenced and indented code.
pub fn tables(text: &str) -> Vec<TableBlock> {
    let lines = source_lines(text);
    let mut blocks = Vec::new();
    let mut index = 0;
    let mut fence: Option<(u8, usize)> = None;

    while index < lines.len() {
        let line = &lines[index];
        let source = &text[line.start..line.end];

        if let Some((byte, length)) = fence_marker(source) {
            match fence {
                None => fence = Some((byte, length)),
                Some((open, width))
                    if byte == open
                        && length >= width
                        && fence_close_has_only_space(source, length) =>
                {
                    fence = None;
                }
                Some(_) => {}
            }
            index += 1;
            continue;
        }
        if fence.is_some() {
            index += 1;
            continue;
        }

        let Some(header) = parse_row(text, line) else {
            index += 1;
            continue;
        };
        let Some(delimiter_line) = lines.get(index + 1) else {
            index += 1;
            continue;
        };
        let Some(delimiter) = parse_row(text, delimiter_line) else {
            index += 1;
            continue;
        };
        let Some(alignments) = delimiter_alignments(text, &delimiter) else {
            index += 1;
            continue;
        };
        if alignments.len() != header.cells.len() {
            index += 1;
            continue;
        }

        let mut body = Vec::new();
        let mut last = index + 1;
        let mut next = index + 2;
        while next < lines.len() {
            let candidate = &lines[next];
            let source = &text[candidate.start..candidate.end];
            if fence_marker(source).is_some() || starts_block_quote(source) {
                break;
            }
            let Some(row) = parse_row(text, candidate) else {
                break;
            };
            body.push(row);
            last = next;
            next += 1;
        }

        blocks.push(TableBlock {
            range: line.start..lines[last].next,
            header,
            delimiter,
            body,
            alignments,
        });
        index = last + 1;
    }

    blocks
}

/// Locates an editable cell at a document byte offset, including padding and
/// the raw end boundary. Delimiter cells, line endings and bytes outside cell
/// ranges return `None`.
pub fn locate_cell(text: &str, byte: usize) -> Option<CellLocation> {
    if byte > text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    for (table, block) in tables(text).iter().enumerate() {
        for (row, col, cell) in block.editable_cells() {
            if cell.range.start <= byte && byte <= cell.range.end {
                return Some(CellLocation { table, row, col });
            }
        }
    }
    None
}

/// Escapes unescaped pipes and converts CR/LF newlines to `<br>`.
///
/// Existing `\|` sequences are preserved; an even backslash run means the
/// following pipe is not yet escaped and receives one additional backslash.
pub fn escape_cell_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek().is_some_and(|(_, next)| *next == '\n') {
                    chars.next();
                }
                out.push_str("<br>");
            }
            '\n' => out.push_str("<br>"),
            '|' => {
                if !pipe_is_escaped(raw, index) {
                    out.push('\\');
                }
                out.push('|');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Replaces one existing header or body cell's trimmed content.
///
/// Only that content byte span changes; padding, pipes, line endings and all
/// bytes outside the cell are copied verbatim. Returns `None` for an invalid
/// table/row/column or an attempt to edit the delimiter row.
pub fn replace_cell(
    text: &str,
    table_index: usize,
    row: usize,
    col: usize,
    raw: &str,
) -> Option<CellReplacement> {
    let blocks = tables(text);
    let block = blocks.get(table_index)?;
    if row == 1 {
        return None;
    }
    let cell = block.row(row)?.cells.get(col)?;
    let content = cell.content.clone();
    let replacement = escape_cell_input(raw);
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..content.start]);
    out.push_str(&replacement);
    out.push_str(&text[content.end..]);
    let new_end = content.start + replacement.len();
    Some(CellReplacement {
        text: out,
        content: content.start..new_end,
        cursor: new_end,
    })
}

#[derive(Clone, Copy, Debug)]
struct SourceLine {
    start: usize,
    end: usize,
    next: usize,
}

fn source_lines(text: &str) -> Vec<SourceLine> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let end = if index > start && text.as_bytes()[index - 1] == b'\r' {
            index - 1
        } else {
            index
        };
        lines.push(SourceLine {
            start,
            end,
            next: index + 1,
        });
        start = index + 1;
    }
    lines.push(SourceLine {
        start,
        end: text.len(),
        next: text.len(),
    });
    lines
}

fn parse_row(text: &str, line: &SourceLine) -> Option<TableRow> {
    let source = &text[line.start..line.end];
    let indent = source.bytes().take_while(|byte| *byte == b' ').count();
    if indent >= 4 || source.starts_with('\t') {
        return None;
    }

    let pipes: Vec<usize> = source
        .char_indices()
        .filter(|(index, ch)| *ch == '|' && !pipe_is_escaped(source, *index))
        .map(|(index, _)| index)
        .collect();
    if pipes.is_empty() {
        return None;
    }

    let leading_outer = pipes
        .first()
        .is_some_and(|pipe| source[..*pipe].trim().is_empty());
    let trailing_outer = pipes
        .last()
        .is_some_and(|pipe| source[*pipe + 1..].trim().is_empty());
    if pipes.len() == 1 && leading_outer && trailing_outer {
        return None;
    }
    let first_separator = usize::from(leading_outer);
    let last_separator = if trailing_outer {
        pipes.len().saturating_sub(1)
    } else {
        pipes.len()
    };

    let mut cells = Vec::new();
    let mut content_start = if leading_outer {
        line.start + pipes[0] + 1
    } else {
        line.start
    };
    for separator in &pipes[first_separator..last_separator] {
        let end = line.start + *separator;
        cells.push(cell_at(text, content_start, end));
        content_start = end + 1;
    }
    let final_end = if trailing_outer && pipes.len() > first_separator {
        line.start + pipes[pipes.len() - 1]
    } else {
        line.end
    };
    cells.push(cell_at(text, content_start, final_end));

    Some(TableRow {
        range: line.start..line.end,
        cells,
    })
}

fn cell_at(text: &str, start: usize, end: usize) -> TableCell {
    let raw = &text[start..end];
    let trimmed = raw.trim();
    let leading = raw.len() - raw.trim_start().len();
    let content_start = start + leading;
    let content_end = content_start + trimmed.len();
    TableCell {
        range: start..end,
        content: content_start..content_end,
    }
}

fn pipe_is_escaped(source: &str, pipe: usize) -> bool {
    source[..pipe]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count()
        % 2
        == 1
}

fn delimiter_alignments(text: &str, row: &TableRow) -> Option<Vec<Option<ColumnAlign>>> {
    row.cells
        .iter()
        .map(|cell| {
            let marker = &text[cell.content.clone()];
            let left = marker.starts_with(':');
            let right = marker.ends_with(':');
            let hyphens = marker.strip_prefix(':').unwrap_or(marker);
            let hyphens = hyphens.strip_suffix(':').unwrap_or(hyphens);
            if hyphens.is_empty() || !hyphens.bytes().all(|byte| byte == b'-') {
                return None;
            }
            let alignment = match (left, right) {
                (true, true) => Some(ColumnAlign::Center),
                (true, false) => Some(ColumnAlign::Left),
                (false, true) => Some(ColumnAlign::Right),
                (false, false) => None,
            };
            Some(alignment)
        })
        .collect()
}

fn starts_block_quote(line: &str) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    indent <= 3 && line[indent..].starts_with('>')
}

fn fence_marker(line: &str) -> Option<(u8, usize)> {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let byte = *rest.as_bytes().first()?;
    if !matches!(byte, b'`' | b'~') {
        return None;
    }
    let length = rest.bytes().take_while(|next| *next == byte).count();
    (length >= 3).then_some((byte, length))
}

fn fence_close_has_only_space(line: &str, length: usize) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    line[indent + length..]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t'))
}

#[cfg(test)]
mod tests {
    use super::{CellLocation, ColumnAlign, escape_cell_input, locate_cell, replace_cell, tables};
    use crate::commands::{
        CellReplacement as RootCellReplacement, TableBlock as RootTableBlock,
        TableCell as RootTableCell, TableRow as RootTableRow,
    };

    fn cell_values<'a>(text: &'a str, row: &super::TableRow) -> Vec<&'a str> {
        row.cells
            .iter()
            .map(|cell| &text[cell.content.clone()])
            .collect()
    }

    #[test]
    fn parses_a_table_with_global_ranges_alignment_and_editable_cells() {
        let text = "before\n| 姓名 | 年龄 |\n| :--- | ---: |\n| 张三 | 20 |\nafter\n";
        let blocks = tables(text);
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        let start = text.find('|').unwrap();
        let end = text.find("after").unwrap();
        assert_eq!(block.range, start..end);
        assert!(text[block.range.clone()].ends_with('\n'));
        assert_eq!(block.column_count(), 2);
        assert_eq!(
            block.alignments,
            vec![Some(ColumnAlign::Left), Some(ColumnAlign::Right)]
        );
        assert_eq!(cell_values(text, &block.header), ["姓名", "年龄"]);
        assert_eq!(cell_values(text, &block.body[0]), ["张三", "20"]);

        let name = &block.header.cells[0];
        let name_start = text.find("姓名").unwrap();
        assert_eq!(name.content, name_start..name_start + "姓名".len());
        assert_eq!(&text[name.range.clone()], " 姓名 ");

        let locations: Vec<_> = block
            .editable_cells()
            .map(|(row, col, _)| (row, col))
            .collect();
        assert_eq!(locations, [(0, 0), (0, 1), (2, 0), (2, 1)]);
    }

    #[test]
    fn omitted_outer_pipes_and_escaped_pipes_do_not_split_cells() {
        let text = "a | `b\\|c` | d\\|e\n--- | --- | ---\n1 | 2 | 3\n";
        let blocks = tables(text);
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        assert_eq!(cell_values(text, &block.header), ["a", "`b\\|c`", "d\\|e"]);
        assert_eq!(cell_values(text, &block.body[0]), ["1", "2", "3"]);

        let trailing_only = "a|\n---|\nb|\n";
        let block = &tables(trailing_only)[0];
        assert_eq!(cell_values(trailing_only, &block.header), ["a"]);
        assert_eq!(cell_values(trailing_only, &block.body[0]), ["b"]);

        // GFM requires the pipe in inline code to be escaped too.
        let code_pipe = "| `a|b` | c |\n| --- | --- | --- |\n";
        let block = &tables(code_pipe)[0];
        assert_eq!(block.header.cells.len(), 3);
    }

    #[test]
    fn handles_crlf_chinese_and_locate_without_touching_the_delimiter() {
        let text = "| 一 | 二 |\r\n| --- | :---: |\r\n| 三 | 四 |\r\n";
        let blocks = tables(text);
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        assert_eq!(block.range, 0..text.len());
        assert_eq!(block.alignments[1], Some(ColumnAlign::Center));
        let cell = &block.body[0].cells[0];
        assert_eq!(&text[cell.content.clone()], "三");
        assert_eq!(
            locate_cell(text, cell.content.start),
            Some(CellLocation {
                table: 0,
                row: 2,
                col: 0
            })
        );
        assert_eq!(
            locate_cell(text, block.delimiter.cells[0].content.start),
            None
        );
        assert_eq!(locate_cell(text, text.len() + 1), None);
        for byte in 0..text.len() {
            let _ = locate_cell(text, byte);
        }
    }

    #[test]
    fn replacement_changes_only_the_content_range_and_returns_the_new_cursor() {
        let text = "intro\n| a | b |\n| --- | --- |\n| c | d |\noutro\n";
        let old = tables(text)[0].body[0].cells[0].content.clone();
        let suffix_len = text.len() - old.end;
        let replacement = replace_cell(text, 0, 2, 0, "c | 中文\nnext").unwrap();
        let escaped = "c \\| 中文<br>next";
        assert_eq!(
            replacement.text,
            "intro\n| a | b |\n| --- | --- |\n| c \\| 中文<br>next | d |\noutro\n"
        );
        assert_eq!(&replacement.text[replacement.content.clone()], escaped);
        assert_eq!(replacement.cursor, replacement.content.end);
        assert_eq!(
            locate_cell(&replacement.text, replacement.cursor),
            Some(CellLocation {
                table: 0,
                row: 2,
                col: 0
            })
        );
        assert_eq!(&replacement.text[..old.start], &text[..old.start]);
        assert_eq!(
            &replacement.text[replacement.text.len() - suffix_len..],
            &text[old.end..]
        );

        let same = replace_cell(text, 0, 2, 0, "c").unwrap();
        assert_eq!(same.text, text);
        assert_eq!(same.content, old);
        assert!(replace_cell(text, 0, 1, 0, "x").is_none());
        assert!(replace_cell(text, 0, 9, 0, "x").is_none());
        assert!(replace_cell(text, 9, 2, 0, "x").is_none());
    }

    #[test]
    fn empty_cells_have_a_valid_zero_width_content_range() {
        let text = "|  | a |\n| --- | --- |\n|  | b |\n";
        let block = &tables(text)[0];
        for (row, col, cell) in block.editable_cells().filter(|(_, col, _)| *col == 0) {
            assert_eq!(cell.content.start, cell.content.end);
            assert_eq!(cell.content.end, cell.range.end);
            let at = cell.content.start;
            let replaced = replace_cell(text, 0, row, col, "x").unwrap();
            assert_eq!(&replaced.text[..at], &text[..at]);
            assert_eq!(&replaced.text[at + 1..], &text[at..]);
        }
    }

    #[test]
    fn escapes_only_unescaped_pipes_and_normalizes_newlines() {
        assert_eq!(
            escape_cell_input("a|b \\|c\nd\r\ne\rf"),
            "a\\|b \\|c<br>d<br>e<br>f"
        );
        assert_eq!(escape_cell_input(r"a\\|b"), r"a\\\|b");
        let once = escape_cell_input("a|b");
        assert_eq!(escape_cell_input(&once), once);
    }

    #[test]
    fn rejects_malformed_and_fenced_tables_but_keeps_ragged_body_cells() {
        let malformed = [
            "| a | b |\n| --- |\n",
            "| a | b |\n| --- | :-- x |\n",
            "```\n| a |\n| --- |\n```\n",
            "    | a |\n    | --- |\n",
        ];
        for text in malformed {
            assert!(tables(text).is_empty(), "unexpected table in {text:?}");
        }

        let text = "| a | b |\n| --- | --- |\n| c |\n";
        let blocks = tables(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].body[0].cells.len(), 1);
        assert!(replace_cell(text, 0, 2, 1, "missing").is_none());
    }

    #[test]
    fn degenerate_pipe_rows_and_invalid_colons_never_panic() {
        for text in ["|", "||", "|||", "| |", "a||b\n---|---\n"] {
            let blocks = tables(text);
            for block in blocks {
                let rows = std::iter::once(block.header)
                    .chain(std::iter::once(block.delimiter))
                    .chain(block.body);
                for row in rows {
                    for cell in row.cells {
                        assert!(cell.content.start <= cell.content.end);
                        assert!(text.is_char_boundary(cell.content.start));
                        assert!(text.is_char_boundary(cell.content.end));
                        assert_eq!(&text[cell.content], text[cell.range].trim());
                    }
                }
            }
            for byte in 0..=text.len() {
                let _ = locate_cell(text, byte);
            }
        }
        assert!(tables("| a | b |\n| ::--- | --- |\n").is_empty());
        assert!(tables("| a | b |\n| ---:: | --- |\n").is_empty());
    }

    #[test]
    fn model_types_are_reexported_from_commands() {
        fn assert_types(
            _: Option<RootTableBlock>,
            _: Option<RootTableRow>,
            _: Option<RootTableCell>,
            _: Option<RootCellReplacement>,
        ) {
        }
        assert_types(None, None, None, None);
    }

    #[test]
    fn indexes_multiple_tables_for_block_and_cell_lookup() {
        let text = "| a |\n| --- |\n\n| b |\n| --- |\n";
        let blocks = tables(text);
        assert_eq!(blocks.len(), 2);
        let b = blocks[1].header.cells[0].content.start;
        assert_eq!(
            locate_cell(text, b),
            Some(CellLocation {
                table: 1,
                row: 0,
                col: 0
            })
        );
        let replaced = replace_cell(text, 1, 0, 0, "B").unwrap();
        assert_eq!(replaced.text, "| a |\n| --- |\n\n| B |\n| --- |\n");
    }
}
