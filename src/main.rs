//! Collect reviewed notes once, then prepare a release-plz configuration offline.

use std::{env, fs, io, process::Command};

use anyhow::{Context, Result, bail, ensure};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
use serde::{Deserialize, Serialize};

mod config;

use config::Scope;

/// Only these sections cross the boundary from Markdown to the release draft.
#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
struct Notes {
    /// What changed for downstream users.
    breaking: String,
    /// What downstream users should do.
    upgrade: String,
}

/// Extract top-level sections, preserving the original Markdown inside each one.
fn sections(body: &str) -> Result<Notes> {
    // An unclosed fence or HTML block consumes this final heading. Reject
    // incomplete notes before the next review section can leak into them.
    let terminated = format!("{body}\n\n## end\n");
    let mut notes = Notes::default();
    let mut active = None;
    let mut depth = 0;
    for (event, span) in Parser::new(&terminated).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0
                    && let Tag::Heading { level, .. } = tag
                {
                    let heading = terminated[span.clone()].trim();
                    if matches!(level, HeadingLevel::H1 | HeadingLevel::H2) {
                        if let Some((start, target)) = active.take() {
                            read_section(&terminated[start..span.start], target)?;
                        }
                        let target = match heading {
                            "## Breaking changes" => Some(&mut notes.breaking),
                            "## Upgrade notes" => Some(&mut notes.upgrade),
                            _ => None,
                        };
                        active = target.map(|field| (span.end, field));
                    }
                    let name = heading
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim_matches('#')
                        .trim();
                    if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "breaking changes" | "upgrade notes"
                    ) && !matches!(heading, "## Breaking changes" | "## Upgrade notes")
                    {
                        eprintln!(
                            "Unrecognized release heading {heading:?}. Use ## Breaking changes or ## Upgrade notes."
                        );
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    ensure!(active.is_none(), "unterminated Markdown block in PR notes");
    Ok(notes)
}

/// Remove template comments without changing literal comments in code examples.
fn read_section(source: &str, target: &mut String) -> Result<()> {
    let mut text = String::new();
    let mut start = 0;
    for (event, span) in Parser::new(source).into_offset_iter() {
        if span.start >= start
            && matches!(event, Event::Html(_) | Event::InlineHtml(_))
            && source[span.start..].starts_with("<!--")
        {
            // A block comment can span several HTML events.
            let end = source[span.start..]
                .find("-->")
                .context("unterminated HTML comment in PR notes")?;
            text.push_str(&source[start..span.start]);
            start = span.start + end + "-->".len();
        } else if span.start >= start
            && let Event::Html(html) = event
        {
            // A missing blank line after a raw HTML block can swallow a peer heading.
            ensure!(
                !html.lines().any(|line| line.trim_start().starts_with("# ")
                    || line.trim_start().starts_with("## ")),
                "heading inside HTML in PR notes, separate the blocks with a blank line"
            );
        }
    }
    text.push_str(&source[start..]);
    let text = text.trim();
    if !text.is_empty() {
        ensure!(target.is_empty(), "duplicate release section");
        *target = text.replace("\r\n", "\n");
    }
    Ok(())
}

impl Notes {
    /// Whether this PR has text to add to the generated changelog.
    fn is_empty(&self) -> bool {
        self.breaking.is_empty() && self.upgrade.is_empty()
    }
}

/// Fields from GitHub's commit-to-PR association endpoint.
#[derive(Deserialize)]
struct Pull {
    /// Repository-local PR number.
    number: u64,
    /// Absent for unmerged PRs.
    merged_at: Option<String>,
    /// GitHub assigns this to the resulting commit on merge.
    merge_commit_sha: Option<String>,
    /// Markdown description, if supplied.
    body: Option<String>,
}

/// A squash commit and its optional notes. The rest of the PR is discarded.
#[derive(Serialize, Deserialize)]
struct Entry {
    /// Full Git object ID for package selection.
    sha: String,
    /// Repository-local PR number.
    number: u64,
    /// Documentation-only change that may be filtered by the project.
    docs: bool,
    /// Requested release sections.
    notes: Notes,
}

/// Pin the source repository and commit range alongside the reviewed text.
#[derive(Serialize, Deserialize)]
struct Snapshot {
    /// GitHub owner/repository.
    repository: String,
    /// Last release commit, exclusive.
    base: String,
    /// Candidate commit, inclusive.
    head: String,
    /// Matched PRs in first-parent order.
    entries: Vec<Entry>,
}

/// Run a read-only command. A failed lookup must stop before release generation.
fn read(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .context(program.to_owned())?;
    ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// Accept only the PR actually squash-merged at this commit.
fn associated(pages: Vec<Vec<Pull>>, sha: &str) -> Result<Option<Pull>> {
    let mut matched = pages
        .into_iter()
        .flatten()
        .filter(|pr| pr.merged_at.is_some() && pr.merge_commit_sha.as_deref() == Some(sha));
    let selected = matched.next();
    ensure!(matched.next().is_none(), "multiple merged PRs for {sha}");
    Ok(selected)
}

/// Snapshot each first-parent commit once, independent of the number of crates.
fn snapshot(repository: &str, base: &str, head: &str) -> Result<Snapshot> {
    let resolve = |revision: &str| -> Result<String> {
        Ok(read(
            "git",
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{revision}^{{commit}}"),
            ],
        )?
        .trim()
        .to_owned())
    };
    let base = resolve(base)?;
    let head = resolve(head)?;
    read("git", &["merge-base", "--is-ancestor", &base, &head])
        .context("base must be an ancestor of head")?;
    let log = read(
        "git",
        &[
            "log",
            "--first-parent",
            "--format=%H %s",
            &format!("{base}..{head}"),
        ],
    )?;
    let mut entries = Vec::new();
    for line in log.lines() {
        let (sha, subject) = line.split_once(' ').context("missing commit subject")?;
        let path = format!("repos/{repository}/commits/{sha}/pulls");
        let raw = read("gh", &["api", "--paginate", "--slurp", &path]).context(path)?;
        let Some(pr) = associated(serde_json::from_str(&raw)?, sha)? else {
            eprintln!("{sha}: no matching merged PR");
            continue;
        };
        let notes = sections(pr.body.as_deref().unwrap_or_default())
            .with_context(|| format!("PR #{}", pr.number))?;
        if !notes.breaking.is_empty()
            && !subject
                .split_once(':')
                .is_some_and(|(prefix, _)| prefix.ends_with('!'))
        {
            eprintln!(
                "PR #{} has breaking notes. Check the version bump because its title lacks !.",
                pr.number
            );
        }
        let docs = subject.starts_with("docs:") || subject.starts_with("docs(");
        entries.push(Entry {
            sha: sha.to_owned(),
            number: pr.number,
            docs,
            notes,
        });
    }
    Ok(Snapshot {
        repository: repository.to_owned(),
        base,
        head,
        entries,
    })
}

/// Preview PR text, capture a release range or prepare a temporary configuration.
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "preview" => {
            let notes = sections(&io::read_to_string(io::stdin())?)?;
            println!("{}", serde_json::to_string_pretty(&notes)?);
        }
        [cmd, repo, base, head] if cmd == "snapshot" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&snapshot(repo, base, head)?)?
            );
        }
        [cmd, rest @ ..] if cmd == "prepare" => {
            let (scope, file, input) = match rest {
                [file, input] => (Scope::Package, file, input),
                [flag, file, input] if flag == "--shared" => (Scope::Shared, file, input),
                _ => bail!("expected prepare [--shared] release-plz.toml snapshot.json"),
            };
            let data = serde_json::from_slice(&fs::read(input)?)?;
            print!(
                "{}",
                config::prepare(&fs::read_to_string(file)?, &data, scope)?
            );
        }
        [cmd, input] if cmd == "verify" => {
            let data = serde_json::from_slice(&fs::read(input)?)?;
            config::verify(&data, &io::read_to_string(io::stdin())?)?;
        }
        _ => bail!(
            "expected preview, snapshot OWNER/REPO BASE HEAD, prepare [--shared] release-plz.toml snapshot.json or verify snapshot.json"
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
