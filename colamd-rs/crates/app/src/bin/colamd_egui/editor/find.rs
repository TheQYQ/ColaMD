//! Case-insensitive text search for the find bar.

use std::ops::Range;

/// Every non-overlapping match of `query` in `text`, as byte ranges.
///
/// Matching folds case character by character, so offsets are always
/// valid slices of `text`. A match never spans a line break: the find bar
/// searches one line at a time, which is what lets each match be drawn as
/// a single-row highlight.
pub fn all(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = query.chars().collect();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut matches = Vec::new();
    if needle.is_empty() {
        return matches;
    }
    let mut at = 0;
    while at + needle.len() <= chars.len() {
        let hit = needle.iter().enumerate().all(|(offset, wanted)| {
            let (_, found) = chars[at + offset];
            found != '\n' && found.to_lowercase().eq(wanted.to_lowercase())
        });
        if hit {
            let start = chars[at].0;
            let end = chars
                .get(at + needle.len())
                .map_or(text.len(), |(byte, _)| *byte);
            matches.push(start..end);
            at += needle.len();
        } else {
            at += 1;
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::all;

    #[test]
    fn finds_every_occurrence_in_order() {
        assert_eq!(all("a cat and a CAT", "cat"), vec![2..5, 12..15]);
        assert_eq!(all("中文字中", "中"), vec![0..3, 9..12]);
    }

    #[test]
    fn matches_never_overlap() {
        assert_eq!(all("aaaa", "aa"), vec![0..2, 2..4]);
    }

    #[test]
    fn a_match_never_spans_a_line_break() {
        assert!(all("ab\ncd", "b\nc").is_empty());
        assert_eq!(all("ab\nab", "ab"), vec![0..2, 3..5]);
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        assert!(all("text", "").is_empty());
    }

    #[test]
    fn a_match_at_the_end_of_the_text_is_found() {
        assert_eq!(all("abc", "c"), vec![2..3]);
    }

    #[test]
    fn case_folding_keeps_byte_offsets_of_the_original() {
        // Ä is two bytes: the match reports the original text's offsets.
        assert_eq!(all("xÄpfel", "äPFEL"), vec![1..7]);
    }
}
