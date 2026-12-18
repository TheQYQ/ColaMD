//! Plain-text find and replace helpers.
//!
//! These operate on the raw document text with byte offsets and do not depend
//! on the iced widget, so search UI can run over `Content::text()` results.

/// Options controlling how a query is matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchOptions {
    /// Match case exactly.
    pub case_sensitive: bool,
    /// Only accept matches surrounded by non-word characters.
    pub whole_word: bool,
    /// Interpret the query as a regular expression.
    ///
    /// The workspace has no `regex` dependency, so this crate currently
    /// degrades regex queries to literal matching.
    pub regex: bool,
}

/// A single match as a half-open byte range into the searched text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    /// Byte offset of the first matched byte.
    pub start: usize,
    /// Byte offset one past the last matched byte (exclusive).
    pub end: usize,
}

/// Finds every non-overlapping match of `query` in `text`, ordered by start.
///
/// An empty query yields no matches. Scanning resumes at the end of each
/// match, so matches never overlap. `options.regex` is currently ignored:
/// without a regex engine in the workspace the query is matched literally.
pub fn find_all(text: &str, query: &str, options: SearchOptions) -> Vec<SearchMatch> {
    let mut matches = Vec::new();

    if query.is_empty() {
        return matches;
    }

    let mut start = 0;

    while start < text.len() {
        let Some(end) = match_at(text, start, query, options.case_sensitive) else {
            start = next_char_boundary(text, start);
            continue;
        };

        if options.whole_word && !surrounded_by_non_word(text, start, end) {
            start = next_char_boundary(text, start);
            continue;
        }

        matches.push(SearchMatch { start, end });
        start = end;
    }

    matches
}

/// Returns the index of the next match after `current`, wrapping around.
///
/// With `forward` set the following match is returned, otherwise the previous
/// one. `None` starts at the first match (forward) or the last one (backward).
/// Returns `None` when `matches` is empty.
pub fn step(matches: &[SearchMatch], current: Option<usize>, forward: bool) -> Option<usize> {
    let len = matches.len();

    if len == 0 {
        return None;
    }

    match current {
        None if forward => Some(0),
        None => Some(len - 1),
        Some(index) => {
            let index = index % len;

            Some(if forward {
                (index + 1) % len
            } else {
                (index + len - 1) % len
            })
        }
    }
}

/// Replaces the matched byte range with `replacement`.
///
/// Does nothing when the range is empty, out of bounds, or no longer aligned
/// to char boundaries (a stale match computed from older text).
pub fn replace_match(text: &mut String, m: &SearchMatch, replacement: &str) {
    if is_valid_range(text, m) {
        text.replace_range(m.start..m.end, replacement);
    }
}

/// Replaces every valid match and returns how many replacements were made.
///
/// Ranges are processed from the end so the offsets of earlier matches stay
/// valid while the text changes length. Invalid or overlapping ranges are
/// skipped and not counted.
pub fn replace_all(text: &mut String, matches: &[SearchMatch], replacement: &str) -> usize {
    let mut replaced = 0;
    // Start of the last replaced range; earlier matches must end by here.
    let mut limit = text.len();

    for m in matches.iter().rev() {
        if !is_valid_range(text, m) || m.end > limit {
            continue;
        }

        text.replace_range(m.start..m.end, replacement);
        limit = m.start;
        replaced += 1;
    }

    replaced
}

/// Returns `true` when `m` is a non-empty, in-bounds, char-aligned range.
fn is_valid_range(text: &str, m: &SearchMatch) -> bool {
    m.start < m.end
        && m.end <= text.len()
        && text.is_char_boundary(m.start)
        && text.is_char_boundary(m.end)
}

/// Tries to match `query` at `start`, returning the end offset of the match.
fn match_at(text: &str, start: usize, query: &str, case_sensitive: bool) -> Option<usize> {
    let mut text_chars = text[start..].char_indices();
    let mut end = start;

    for query_char in query.chars() {
        let (offset, text_char) = text_chars.next()?;

        if !chars_eq(text_char, query_char, case_sensitive) {
            return None;
        }

        end = start + offset + text_char.len_utf8();
    }

    Some(end)
}

/// Compares two characters, optionally ignoring case.
fn chars_eq(a: char, b: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

/// Returns `true` when neither neighbouring character is a word character.
fn surrounded_by_non_word(text: &str, start: usize, end: usize) -> bool {
    !text[..start].chars().next_back().is_some_and(is_word_char)
        && !text[end..].chars().next().is_some_and(is_word_char)
}

/// Word characters for whole-word matching: alphanumerics and `_`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Returns the next char boundary after `index`.
fn next_char_boundary(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map_or(text.len(), |c| index + c.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_finds_nothing() {
        assert!(find_all("abc", "", SearchOptions::default()).is_empty());
        assert!(find_all("", "abc", SearchOptions::default()).is_empty());
    }

    #[test]
    fn case_sensitivity() {
        let text = "Hello hello HELLO";
        let insensitive = find_all(text, "hello", SearchOptions::default());

        assert_eq!(
            insensitive,
            vec![
                SearchMatch { start: 0, end: 5 },
                SearchMatch { start: 6, end: 11 },
                SearchMatch { start: 12, end: 17 },
            ]
        );

        let sensitive = find_all(
            text,
            "hello",
            SearchOptions {
                case_sensitive: true,
                ..SearchOptions::default()
            },
        );

        assert_eq!(sensitive, vec![SearchMatch { start: 6, end: 11 }]);
    }

    #[test]
    fn whole_word() {
        let text = "cat concatenate cat_cat cat";
        let options = SearchOptions {
            whole_word: true,
            ..SearchOptions::default()
        };

        assert_eq!(
            find_all(text, "cat", options),
            vec![
                SearchMatch { start: 0, end: 3 },
                SearchMatch { start: 24, end: 27 },
            ]
        );
    }

    #[test]
    fn unicode_offsets() {
        // `é` and `ö` are two bytes each, so offsets are not char counts.
        let text = "héllo wörld";

        assert_eq!(
            find_all(text, "wörld", SearchOptions::default()),
            vec![SearchMatch { start: 7, end: 13 }]
        );
        assert_eq!(
            find_all(text, "WÖRLD", SearchOptions::default()),
            vec![SearchMatch { start: 7, end: 13 }]
        );

        let quoted = "«wörld»";

        assert_eq!(
            find_all(
                quoted,
                "wörld",
                SearchOptions {
                    whole_word: true,
                    ..SearchOptions::default()
                }
            ),
            vec![SearchMatch { start: 2, end: 8 }]
        );
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(
            find_all("aaa", "aa", SearchOptions::default()),
            vec![SearchMatch { start: 0, end: 2 }]
        );
        assert_eq!(
            find_all("aaaa", "aa", SearchOptions::default()),
            vec![
                SearchMatch { start: 0, end: 2 },
                SearchMatch { start: 2, end: 4 },
            ]
        );
    }

    #[test]
    fn stepping_wraps() {
        let matches = [
            SearchMatch { start: 0, end: 1 },
            SearchMatch { start: 2, end: 3 },
            SearchMatch { start: 4, end: 5 },
        ];

        assert_eq!(step(&matches, None, true), Some(0));
        assert_eq!(step(&matches, None, false), Some(2));
        assert_eq!(step(&matches, Some(0), true), Some(1));
        assert_eq!(step(&matches, Some(2), true), Some(0));
        assert_eq!(step(&matches, Some(0), false), Some(2));
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn replace_match_splices() {
        let mut text = String::from("hello world");

        replace_match(&mut text, &SearchMatch { start: 0, end: 5 }, "goodbye");
        assert_eq!(text, "goodbye world");

        // Stale range: past the end of the text.
        let unchanged = text.clone();
        replace_match(&mut text, &SearchMatch { start: 0, end: 99 }, "x");
        assert_eq!(text, unchanged);

        // Empty range.
        replace_match(&mut text, &SearchMatch { start: 3, end: 3 }, "x");
        assert_eq!(text, unchanged);

        // Not on a char boundary: `é` occupies bytes 0..2.
        let mut accented = String::from("é");
        replace_match(&mut accented, &SearchMatch { start: 1, end: 2 }, "x");
        assert_eq!(accented, "é");
    }

    #[test]
    fn replace_all_handles_length_changes() {
        let text = "foo bar foo baz foo";
        let matches = find_all(text, "foo", SearchOptions::default());
        assert_eq!(matches.len(), 3);

        // Shorter replacement.
        let mut shorter = text.to_string();
        assert_eq!(replace_all(&mut shorter, &matches, "X"), 3);
        assert_eq!(shorter, "X bar X baz X");

        // Longer replacement: earlier offsets stay valid because work goes
        // from the end of the text towards the start.
        let mut longer = text.to_string();
        assert_eq!(replace_all(&mut longer, &matches, "foobar"), 3);
        assert_eq!(longer, "foobar bar foobar baz foobar");

        // Overlapping ranges: only the later one is replaced and counted.
        let mut overlapping = String::from("abcdef");
        let count = replace_all(
            &mut overlapping,
            &[
                SearchMatch { start: 0, end: 3 },
                SearchMatch { start: 2, end: 5 },
            ],
            "-",
        );
        assert_eq!(count, 1);
        assert_eq!(overlapping, "ab-f");
    }
}
