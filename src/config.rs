//! Preprocess the config once. No shell command or network lookup runs inside git-cliff.

use std::fmt::Write;

use anyhow::{Context, Result, ensure};
use toml::{Table, Value};

use crate::{Entry, Snapshot};

/// Use the project's release template when present. Otherwise reproduce the
/// Keep a Changelog layout of release-plz 0.4.3, including scopes and PR links.
const DEFAULT_BODY: &str = include_str!("default.tera");

/// Keep each PR in one list item, including multiline examples and sublists.
fn markdown(repository: &str, number: u64, text: &str) -> String {
    let link = format!("[#{number}](https://github.com/{repository}/pull/{number})");
    let ordered = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let numbered_list =
        ordered.len() < text.len() && (ordered.starts_with(". ") || ordered.starts_with(") "));
    if numbered_list || text.contains('\n') || text.starts_with(['-', '*', '+', '#', '>']) {
        let mut item = format!("- {link}\n");
        for line in text.lines() {
            item.push('\n');
            if !line.is_empty() {
                item.push_str("  ");
                item.push_str(line);
            }
        }
        item
    } else {
        format!("- {text} ({link})")
    }
}

/// Check the added lines in a release diff for notes dropped by package or commit filters.
pub fn verify(data: &Snapshot, diff: &str) -> Result<()> {
    let mut added = String::new();
    for line in diff.lines() {
        if let Some(content) = line.strip_prefix('+') {
            writeln!(added, "{content}")?;
        }
    }
    ensure!(!added.contains("RELEASE_NOTE_"), "unresolved note marker");
    let mut missing = Vec::new();
    for entry in &data.entries {
        for (title, text) in [
            ("Breaking changes", &entry.notes.breaking),
            ("Upgrade notes", &entry.notes.upgrade),
        ] {
            if text.is_empty() {
                continue;
            }
            let expected = markdown(&data.repository, entry.number, text);
            let section = format!("### {title}\n");
            let found = added.split(&section).skip(1).any(|rest| {
                let body = rest.split("\n### ").next().unwrap_or_default();
                body.contains(&expected)
            });
            if !found {
                missing.push(format!("#{} {title}", entry.number));
            }
        }
    }
    ensure!(
        missing.is_empty(),
        "Missing from the changelog diff: {}",
        missing.join(", ")
    );
    Ok(())
}

/// Select the notes that belong to a generated changelog.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Include notes only for commits selected by release-plz.
    Package,
    /// Include the entire snapshot once in a single shared changelog.
    Shared,
}

/// Insert placeholders so Markdown never becomes template code.
fn append_section(
    body: &mut String,
    processors: &mut Vec<Value>,
    title: &str,
    data: &Snapshot,
    scope: Scope,
    note: fn(&Entry) -> &str,
) -> Result<()> {
    if data.entries.iter().all(|entry| note(entry).is_empty()) {
        return Ok(());
    }

    match scope {
        Scope::Package => {
            body.push_str("{% set_global notes_started = false %}{% for item in commits %}")
        }
        Scope::Shared => writeln!(body, "\n### {title}")?,
    }
    for entry in &data.entries {
        let text = note(entry);
        if text.is_empty() {
            continue;
        }
        let sha = &entry.sha;
        ensure!(
            matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid commit ID"
        );
        let marker = format!("RELEASE_NOTE_{}_{}", title.replace(' ', "_"), sha);
        match scope {
            Scope::Package => write!(
                body,
                r#"{{% if item.id == "{sha}" %}}{{% if not notes_started %}}
### {title}
{{% set_global notes_started = true %}}{{% endif %}}
{marker}
{{% endif %}}"#
            )?,
            Scope::Shared => writeln!(body, "\n{marker}")?,
        }
        // Interpolate PR content only after Tera has finished. Regex replacements
        // interpret dollar signs as capture references unless doubled.
        let mut processor = Table::new();
        processor.insert("pattern".into(), Value::String(marker));
        ensure!(
            !text.contains("RELEASE_NOTE_"),
            "PR #{} contains a reserved marker",
            entry.number
        );
        let markdown = markdown(&data.repository, entry.number, text);
        processor.insert("replace".into(), Value::String(markdown.replace('$', "$$")));
        processors.push(Value::Table(processor));
    }
    if scope == Scope::Package {
        body.push_str("{% endfor %}");
    }
    Ok(())
}

/// Keep the caller's config intact on disk. A run without notes is a byte-for-byte pass-through.
pub fn prepare(config: &str, data: &Snapshot, scope: Scope) -> Result<String> {
    if data.entries.iter().all(|e| e.notes.is_empty()) {
        return Ok(config.to_owned());
    }
    let mut root: Table = toml::from_str(config)?;
    let changelog = root
        .entry("changelog")
        .or_insert(Value::Table(Table::new()))
        .as_table_mut()
        .context("expected [changelog]")?;
    let mut body = match changelog.remove("body") {
        Some(Value::String(body)) if !body.is_empty() => body,
        Some(Value::String(_)) | None => DEFAULT_BODY.to_owned(),
        _ => anyhow::bail!("expected a changelog body template"),
    };
    let processors = changelog
        .entry("postprocessors")
        .or_insert(Value::Array(Vec::new()))
        .as_array_mut()
        .context("expected an array of postprocessors")?;
    // Keep a trailing Tera whitespace trim from consuming the heading separator.
    if scope == Scope::Shared {
        body.push_str("{# Shared notes #}");
    }
    append_section(
        &mut body,
        processors,
        "Breaking changes",
        data,
        scope,
        |e| &e.notes.breaking,
    )?;
    append_section(&mut body, processors, "Upgrade notes", data, scope, |e| {
        &e.notes.upgrade
    })?;
    changelog.insert("body".into(), Value::String(body));

    // Opt a docs-only follow-up with explicit notes back into the changelog.
    // The full ID leaves every unrelated docs commit subject to the existing rules.
    if let Some(parsers) = changelog
        .get_mut("commit_parsers")
        .and_then(Value::as_array_mut)
    {
        for entry in &data.entries {
            if entry.docs && !entry.notes.is_empty() {
                let mut parser = Table::new();
                parser.insert("sha".into(), Value::String(entry.sha.clone()));
                parser.insert("group".into(), Value::String("Documentation".into()));
                parsers.insert(0, Value::Table(parser));
            }
        }
    }
    Ok(toml::to_string(&root)?)
}
