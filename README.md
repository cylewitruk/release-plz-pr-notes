# release-plz-pr-notes

An experimental Rust CLI for squash-merged GitHub projects. Review upgrade
instructions on the PR that changes the API. Keep using the normal merge
button and Conventional Commit titles. A breaking change still needs a
breaking commit title, such as `feat!: change the buffer contract`.

## Authoring

Add either or both headings at the top level in the PR description.

```markdown
## Breaking changes

Custom transports must now implement `Link::frozen_bytes`.

## Upgrade notes

Return a read-only view of the entire frozen send buffer, even during a send.

## Verification

This text stays on the PR.
```

The two heading names are exact. Each section ends at the next top-level
H1 or H2. Fenced examples, quotes and lists cannot start a section.
Keep code fences and comments balanced. HTML template comments are omitted.
Leave out unused sections. Preview a description with
`release-plz-pr-notes preview < description.md`.

## Try it locally

Install from this repository with `cargo install --locked --path .`.
From a disposable checkout
of the target project with full Git history, authenticated `gh` (with
`api --slurp`), and release-plz 0.4.3, select the last release tag and
the candidate commit.

```bash
set -eu
scratch=$(mktemp -d)
release-plz-pr-notes snapshot owner/repo v0.3.1 HEAD > "$scratch/notes.json"
release-plz-pr-notes prepare release-plz.toml "$scratch/notes.json" > "$scratch/release-plz.toml"
release-plz update --config "$scratch/release-plz.toml"
git diff --no-ext-diff --no-textconv --no-color -U0 -- CHANGELOG.md > "$scratch/changes.diff"
release-plz-pr-notes verify "$scratch/notes.json" < "$scratch/changes.diff"
```

Only `update` writes project files. It generates the normal release diff
locally. Use the actual changelog paths for your workspace. For an initial
release include new files in the diff, as shown in [the replay](tests/replay.sh).
For CI, prepare the config outside the project in the release PR job and
pass that path to `release-plz release-pr`. Verify the resulting PR diff with
the same snapshot. Keep the publishing job unchanged.

- `snapshot` looks up merged PRs by full commit ID on the first-parent
  history. GitHub API errors stop the command. Direct commits without a
  matching PR are reported and keep their usual changelog behavior.
- `prepare` runs offline. It returns the original config verbatim if there
  are no notes. Otherwise it extends the changelog body, keeping existing
  commit parsers and PR links. Each section is scoped to commits selected
  for that package. Explicit notes on a `docs:` follow-up opt that commit
  back into the Documentation group when the project defines parsers.
- `verify` reports notes missing from the added lines in the supplied diff
  and unresolved placeholders. It checks for presence across the supplied
  changelogs. Inspect placement when releasing packages independently.
  The text prefix `RELEASE_NOTE_` is reserved for internal placeholders.
- Release-plz owns versioning, changelog files, release PRs and publishing.
  The two headings add prose only. A PR that touches no released package
  may be absent from every package's release.

## Prereleases with one shared changelog

Capture the snapshot from the last stable tag through the candidate commit.
Use `prepare --shared release-plz.toml snapshot.json` when the snapshot
includes commits from earlier prereleases. This inserts all reviewed notes
once per generated changelog, even if release-plz only selects commits since
the most recent prerelease. Ordinary change entries still cover that shorter
range. Run `verify` with the same snapshot.

Use the default `prepare` for separate package changelogs. Shared mode
does no per-package filtering.

## Review and replay

Keep the snapshot with the release run. Reuse it for retries at the same
revision. A new candidate commit starts a new snapshot. It contains selected text and PR numbers.
A fresh capture can see edits to a PR description made after merge. Review the generated diff
before publishing. Notes are public Markdown. Keep private details out
of both sections.

The CLI targets GitHub.com and one release range. Use separate
ranges for independently released packages. Custom templates and filters
need a fixture check before rollout. The fallback layout follows
[release-plz 0.4.3](https://github.com/release-plz/release-plz/blob/release-plz-v0.4.3/crates/release_plz_core/src/changelog.rs).

## Tests

```bash
cargo nextest run --locked
cargo clippy --locked --all-targets -- -D warnings
bash tests/replay.sh
```

The replay uses Git, Bash, jq and release-plz 0.4.3. It runs a temporary
Rust project against a local baseline with simulated GitHub responses.
It compares versions, the lockfile and ordinary changelog entries with an
unmodified release-plz run.

## License

Available under the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE)
license, at your option.
