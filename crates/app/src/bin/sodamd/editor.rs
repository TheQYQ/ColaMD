//! The editing surface: the document's text, laid out token by token.
//!
//! `markdown` turns the Markdown source into semantic spans (heading,
//! emphasis, code, …), `layout` turns those spans into an egui text job styled
//! from the design tokens, and `view` draws the editable page.

pub mod assets;
mod decorations;
pub mod find;
pub mod images;
mod layout;
mod markdown;
mod math;
mod syntax;
mod table_grid;
mod view;

pub use view::{
    Found, Jump, Page, active_range, byte_in_code_or_front_matter, clear_state, edit_id, feed_undo,
    focus, has_editor_focus, has_text_focus, history_available, history_key, history_step,
    is_segmented, navigate_table, page_padding, reset_state, select_chars, selection, show,
    text_replaced,
};

#[cfg(test)]
mod tests {
    use sodamd_theme::Tokens;

    use super::{layout, markdown};

    /// The two halves must agree: whatever spans the parser reports, the job
    /// still covers the source exactly once, so egui's cursor offsets match
    /// the string being edited.
    #[test]
    fn markdown_document_lays_out_without_gaps() {
        let text = "# 标题 Heading\n\n中文 **加粗** 与 `代码`、[链接](https://example.com)。\n\n\
                    > 引用\n\n```rust\nfn main() {}\n```\n\n- 列表一\n- 列表二\n";
        let spans = markdown::spans(text);
        let job = layout::job_revealing(text, &spans, &Tokens::light(), 16.0, 640.0, &(0..0));
        assert_eq!(job.text, text);
        let mut at = 0;
        for section in &job.sections {
            assert_eq!(section.byte_range.start, at, "gap or overlap at {at}");
            assert!(section.byte_range.end > section.byte_range.start);
            at = section.byte_range.end;
        }
        assert_eq!(at, text.len());
        // Styled constructs really produced styled sections, not one body run.
        assert!(job.sections.len() > 5);
    }
}
