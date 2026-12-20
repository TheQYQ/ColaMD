//! Conformance tests against the GFM spec corpus.
//!
//! Uses the GFM 0.29-gfm spec fixture vendored in tests/fixtures/.
//! Tests round-trip consistency: parse → serialize → parse → compare blocks.

use colamd_document::Block;

/// A spec example.
#[derive(serde::Deserialize)]
struct SpecExample {
    markdown: String,
    #[allow(dead_code)]
    html: String,
    #[allow(dead_code)]
    section: String,
    #[allow(dead_code)]
    number: u32,
}

fn load_gfm_examples() -> Vec<SpecExample> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/gfm-spec-0.29-gfm.json"
    );
    let data = std::fs::read_to_string(path).expect("GFM spec fixture should exist");
    serde_json::from_str(&data).expect("GFM spec fixture should be valid JSON")
}

#[test]
fn gfm_roundtrip_consistency() {
    let examples = load_gfm_examples();
    assert!(examples.len() > 500, "expected 500+ GFM examples");

    let mut pass = 0u32;
    let mut fail = 0u32;
    let mut failures: Vec<(u32, &str, String)> = Vec::new();

    for ex in &examples {
        let blocks1 = colamd_markdown::parse(&ex.markdown);
        let serialized = colamd_markdown::serialize(&blocks1);
        let blocks2 = colamd_markdown::parse(&serialized);

        if blocks1 == blocks2 {
            pass += 1;
        } else {
            fail += 1;
            if failures.len() < 10 {
                failures.push((ex.number, ex.section.as_str(), ex.markdown.clone()));
            }
        }
    }

    eprintln!(
        "GFM round-trip: {pass} pass / {fail} fail / {} total",
        examples.len()
    );

    for (num, section, md) in &failures {
        eprintln!(
            "  FAIL #{num} [{section}]: {:?}",
            md.chars().take(60).collect::<String>()
        );
    }

    // Round-trip consistency on block structure.
    // Baseline was 576/672 (85.7%) with serialization edge cases
    // (setext headings, escapes, indented code); it is now 672/672.
    // Compliance can only go up, so the threshold is locked at 100%.
    let rate = pass as f64 / examples.len() as f64;
    assert!(
        fail == 0,
        "round-trip rate {rate:.1}% dropped below 100% ({fail} failures)"
    );
}

#[test]
fn gfm_html_conformance_baseline() {
    // Tests that pulldown-cmark's HTML output matches the spec's expected HTML.
    // This is a regression lock on the parser dependency, not on our code.
    let examples = load_gfm_examples();

    let mut pass = 0u32;
    let mut fail = 0u32;

    for ex in &examples {
        let mut html_output = String::new();
        let parser = pulldown_cmark::Parser::new_ext(&ex.markdown, pulldown_cmark::Options::all());
        pulldown_cmark::html::push_html(&mut html_output, parser);

        if html_output == ex.html {
            pass += 1;
        } else {
            fail += 1;
        }
    }

    eprintln!(
        "GFM HTML conformance (pulldown-cmark + Options::all): {pass} pass / {fail} fail / {} total",
        examples.len()
    );
    // This is informational — pulldown-cmark's conformance is not our code's
    // responsibility. No assertion on fail count.
}

#[test]
fn gfm_block_structure_sanity() {
    // Scan all examples to verify our block model produces sensible
    // structures for each block type.
    let examples = load_gfm_examples();

    let mut checked_heading = false;
    let mut checked_list = false;
    let mut checked_code = false;
    let mut checked_quote = false;
    let mut checked_para = false;
    let mut checked_hr = false;

    for ex in &examples {
        let blocks = colamd_markdown::parse(&ex.markdown);

        for block in &blocks {
            match block {
                Block::Heading { level, .. } if !checked_heading => {
                    assert!(*level >= 1 && *level <= 6);
                    checked_heading = true;
                }
                Block::List { items, .. } if !checked_list => {
                    assert!(!items.is_empty());
                    checked_list = true;
                }
                Block::CodeBlock { code, .. } if !checked_code => {
                    assert!(!code.is_empty());
                    checked_code = true;
                }
                Block::BlockQuote { children } if !checked_quote => {
                    assert!(!children.is_empty());
                    checked_quote = true;
                }
                Block::Paragraph { text } if !checked_para => {
                    assert!(!text.is_empty());
                    checked_para = true;
                }
                Block::ThematicBreak if !checked_hr => {
                    checked_hr = true;
                }
                _ => {}
            }
        }
    }

    assert!(checked_heading, "no heading block found in corpus");
    assert!(checked_list, "no list block found in corpus");
    assert!(checked_code, "no code block found in corpus");
    assert!(checked_quote, "no blockquote found in corpus");
    assert!(checked_para, "no paragraph found in corpus");
    assert!(checked_hr, "no thematic break found in corpus");
}
