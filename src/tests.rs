//! Exercise the sections as they appear in PR Markdown.

use super::*;

/// A review section must never leak across the next top-level heading.
#[test]
fn separates_release_text_from_review_material() {
    let source = "## Summary\ncontext\n\n## Breaking changes\n\nOne.\n\n## Upgrade notes\n\nTwo.\n\n## Tests\nprivate";
    let notes = sections(source).unwrap();
    assert_eq!(notes.breaking, "One.");
    assert_eq!(notes.upgrade, "Two.");
}

/// Markdown examples, quoted headings and nested lists are ordinary review material.
#[test]
fn ignores_nested_headings() {
    for input in [
        "```md\n## Upgrade notes\nexample\n```",
        "> ## Upgrade notes\n> quoted",
        "- ## Breaking changes\n  list item",
        "<!--\n## Upgrade notes\nsecret\n-->",
        "### Upgrade notes\nsubsection",
        "## Upgrade notes\n\n## Tests\npassed",
    ] {
        assert!(sections(input).unwrap().is_empty(), "{input}");
    }
}

/// Preserve internal formatting, even if a fenced example contains a heading.
#[test]
fn preserves_markdown_until_next_peer() {
    let source = "## Upgrade notes\r\n\r\nUse `new`.\r\n\r\n```md\r\n## Example\r\n```\r\n# Review\r\nprivate";
    assert_eq!(
        sections(source).unwrap().upgrade,
        "Use `new`.\n\n```md\n## Example\n```"
    );
    assert!(sections("## Upgrade notes\nOne\n## Upgrade notes\nTwo").is_err());
}

/// A multi-page response can include unmerged and unrelated PRs.
#[test]
fn selects_only_the_merged_commit() {
    let pages = serde_json::from_str(r#"[
        [{"number":1,"merge_commit_sha":"abc"},{"number":2,"merged_at":"date","merge_commit_sha":"xyz"}],
        [{"number":3,"merged_at":"date","merge_commit_sha":"abc"}]
    ]"#).unwrap();
    assert_eq!(associated(pages, "abc").unwrap().unwrap().number, 3);
    assert!(associated(vec![vec![]], "abc").unwrap().is_none());
}

/// A notes-free run preserves all original TOML including comments.
#[test]
fn preserves_config_without_notes() {
    let data: Snapshot =
        serde_json::from_str(r#"{"repository":"o/r","base":"a","head":"b","entries":[]}"#).unwrap();
    let input = "# Project settings\n[workspace]\npr_draft = true\n";
    assert_eq!(
        config::prepare(input, &data, Scope::Package).unwrap(),
        input
    );
}

/// User Markdown must stay out of executable templates and replacement syntax.
#[test]
fn inserts_notes_as_data_and_preserves_existing_config() {
    let data: Snapshot = serde_json::from_str(
        r#"{
        "repository":"o/r","base":"a","head":"b","entries":[{
            "number":45,"sha":"0123456789012345678901234567890123456789","docs":true,
            "notes":{"breaking":"","upgrade":"Keep {{ version }} and $1."}
        }]}
    "#,
    )
    .unwrap();
    let input = r#"[changelog]
body = "Existing body"
commit_parsers = [{message="^docs", skip=true}]
postprocessors = [{pattern="old", replace="new"}]"#;
    let out: toml::Table =
        toml::from_str(&config::prepare(input, &data, Scope::Package).unwrap()).unwrap();
    let cfg = &out["changelog"];
    let template = cfg["body"].as_str().unwrap();
    assert!(template.starts_with("Existing body"));
    assert!(!template.contains("Keep"));
    assert!(!template.contains("### Breaking changes"));
    assert_eq!(cfg["postprocessors"][0]["pattern"].as_str(), Some("old"));
    assert!(
        cfg["postprocessors"][1]["replace"]
            .as_str()
            .unwrap()
            .contains("Keep {{ version }} and $$1.")
    );
    assert_eq!(
        cfg["commit_parsers"][0]["sha"].as_str(),
        Some(data.entries[0].sha.as_str())
    );
}

/// Markdown errors must never absorb the trailing verification block.
#[test]
fn rejects_unclosed_blocks_and_removes_template_comments() {
    for opener in ["```rust", "~~~", "<!--"] {
        let pr = format!("## Upgrade notes\n{opener}\n\n## Tests\nprivate");
        assert!(sections(&pr).is_err(), "{opener}");
    }
    let html = "## Upgrade notes\n<details>\n## Tests\nprivate";
    assert!(sections(html).is_err());
    let body = "## Upgrade notes\n<!-- optional -->\n\n## Tests\nprivate";
    assert!(sections(body).unwrap().is_empty());
    let template = "## Upgrade notes\n<!--\noptional\n-->\n\nKeep this.";
    assert_eq!(sections(template).unwrap().upgrade, "Keep this.");
    let body = "## Upgrade notes\nUse `<!--example-->`. <!-- private -->\n\n## Tests";
    assert_eq!(sections(body).unwrap().upgrade, "Use `<!--example-->`.");
}

/// Only newly added notes in the correct section satisfy verification.
#[test]
fn detects_filtered_notes() {
    let snapshot: Snapshot = serde_json::from_str(
        r#"{
        "repository":"o/r","base":"a","head":"b","entries":[{
            "number":45,"sha":"0123456789012345678901234567890123456789","docs":false,
            "notes":{"breaking":"","upgrade":"Keep this."}
        }]}
    "#,
    )
    .unwrap();
    let diff = "+### Upgrade notes\n+\n+- Keep this. ([#45](https://github.com/o/r/pull/45))\n";
    config::verify(&snapshot, diff).unwrap();
    for invalid in [
        diff.replace('+', "-"),
        diff.replace("Upgrade notes", "Breaking changes"),
        format!("{diff}+RELEASE_NOTE_X"),
    ] {
        assert!(config::verify(&snapshot, &invalid).is_err());
    }
}
