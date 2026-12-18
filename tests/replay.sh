#!/usr/bin/env bash
# End-to-end test against the installed release-plz. No GitHub or registry access.
set -euo pipefail
cd "$(dirname "$0")/.."
echo "Testing $(release-plz --version) against the 0.4.3 layout"
cargo build --locked
bin="$(cargo metadata --no-deps --format-version 1 | jq -r .target_directory)/debug/release-plz-pr-notes"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export CARGO_NET_OFFLINE=true
export GIT_CONFIG_GLOBAL=/dev/null
mkdir -p "$root/src/src" "$root/bin"
cd "$root/src"
git init -q --object-format=sha1 -b main
git config user.name Fixture
git config user.email test@example.org
git remote add origin https://github.com/example/widgets.git

cat > Cargo.toml <<'TOML'
[package]
name = "fixture-widgets"
version = "0.1.0"
edition = "2024"
repository = "https://github.com/example/widgets"
TOML
cat > release-plz.toml <<'TOML'
[changelog]
commit_parsers = [
  { message = "^docs", skip = true },
  { message = "^feat", group = "Added" },
  { message = ".*", group = "Changed" },
]
TOML
echo '//! Widget library.' > src/lib.rs
cargo generate-lockfile
git add Cargo.toml Cargo.lock release-plz.toml src/lib.rs
git commit -qm 'chore: initial release'
git tag v0.1.0
git clone -q --local . "$root/baseline"

echo 'pub struct Widget;' >> src/lib.rs
git commit -qam 'feat: add widgets (#7)'
FEATURE_SHA=$(git rev-parse HEAD)
export FEATURE_SHA
printf '%s\n' '//! Widget usage.' 'pub struct Widget;' > src/lib.rs
git commit -qam 'docs: explain widgets (#8)'

# Derive expected versions from release-plz itself with the original configuration.
git clone -q --local . "$root/control"
(
  cd "$root/control"
  git remote set-url origin https://github.com/example/widgets.git
  release-plz update --registry-manifest-path "$root/baseline/Cargo.toml"
)

# Emulate the paginated GitHub API using the commit IDs from this fixture.
cat > "$root/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -eu
test "$1 $2 $3" = "api --paginate --slurp"
if [[ ${FAIL_LOOKUP:-0} == 1 ]]; then exit 37; fi
sha=$(basename "$(dirname "$4")")
if [[ "$sha" == "$FEATURE_SHA" ]]; then
  number=7
  body=$'## Breaking changes\n\nUse `Widget`.\n\n## Upgrade notes\n\nKeep `$1` and `{{ version }}`.\n\n## Tests\nEXCLUDED'
else
  number=8
  body=$'## Upgrade notes\n\n- Check the example.\n- Run the example.\n\n## Review\nEXCLUDED'
fi
jq -n --arg sha "$sha" --arg body "$body" --argjson n "$number" \
  '[[{number:$n,merged_at:"2026-01-02",merge_commit_sha:$sha,body:$body}]]'
STUB
chmod +x "$root/bin/gh"
if FAIL_LOOKUP=1 PATH="$root/bin:$PATH" "$bin" snapshot example/widgets v0.1.0 HEAD > "$root/failed.json" 2>&1; then
  exit 1
fi
PATH="$root/bin:$PATH" "$bin" snapshot example/widgets v0.1.0 HEAD > "$root/notes.json"
"$bin" prepare release-plz.toml "$root/notes.json" > "$root/config.toml"
release-plz update --config "$root/config.toml" --registry-manifest-path "$root/baseline/Cargo.toml"
git diff --no-index -- /dev/null CHANGELOG.md > "$root/changes.diff" || test "$?" -eq 1
"$bin" verify "$root/notes.json" < "$root/changes.diff"
cat CHANGELOG.md
cmp Cargo.toml "$root/control/Cargo.toml"
cmp Cargo.lock "$root/control/Cargo.lock"
# Only the explicit docs opt-in and note sections may extend this fixture.
jq -Rs 'sub("\\s+$";"")' "$root/control/CHANGELOG.md" > "$root/expected"
jq -Rs 'split("\n### Documentation\n")[0] | sub("\\s+$";"")' CHANGELOG.md > "$root/actual"
cmp "$root/expected" "$root/actual"
grep -qF '  - Run the example.' CHANGELOG.md
grep -qF 'add widgets ([#7](https://github.com/example/widgets/pull/7))' CHANGELOG.md
test "$(grep -c '^### Upgrade notes$' CHANGELOG.md)" = 1
# shellcheck disable=SC2016 # Literal Markdown, including backticks.
grep -qF 'Use `Widget`.' CHANGELOG.md
# shellcheck disable=SC2016 # Confirm the captured text was never expanded.
grep -qF 'Keep `$1` and `{{ version }}`.' CHANGELOG.md
grep -qF 'Check the example.' CHANGELOG.md
if grep -qE 'EXCLUDED|RELEASE_NOTE_' CHANGELOG.md; then exit 1; fi
