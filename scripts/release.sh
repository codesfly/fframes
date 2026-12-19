#!/usr/bin/env bash
# Cuts a source-only Zixungou fork release and pushes its tag. GitHub Actions creates the
# GitHub Release; this fork never publishes the upstream crates.io or npm package names.
#
#   ./scripts/release.sh 1.5.0-zxg.1
set -euo pipefail

VERSION="${1:?Usage: ./scripts/release.sh <version> (e.g. 1.5.0-zxg.1)}"

# Strip leading 'v' if provided
VERSION="${VERSION#v}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+-zxg\.[0-9]+$ ]]; then
  echo "Error: fork releases must look like 1.5.0-zxg.1" >&2
  exit 1
fi

TAG="v${VERSION}"

cd "$(dirname "$0")/.."
git pull --ff-only

# Check for clean working tree
if ! git diff --quiet || ! git diff --cached --quiet || [[ -n "$(git status --short)" ]]; then
  echo "Error: Working tree is not clean. Commit or stash changes first."
  exit 1
fi

# Check if tag already exists
if git rev-parse "$TAG" >/dev/null 2>&1; then
  echo "Error: Tag $TAG already exists"
  exit 1
fi

echo "Releasing $VERSION..."

echo "→ Updating the fork release pins"
python3 - "$VERSION" <<'PY'
from pathlib import Path
import re
import sys

version = sys.argv[1]
main_rs = Path("cargo-fframes/src/main.rs")
main_src = main_rs.read_text()
main_updated, main_count = re.subn(
    r'(const FFRAMES_RELEASE_VERSION: &str = ")\d+\.\d+\.\d+-zxg\.\d+(";)',
    rf"\g<1>{version}\g<2>",
    main_src,
)
if main_count != 1:
    raise SystemExit(f"{main_rs}: expected 1 FFRAMES_RELEASE_VERSION pin, found {main_count}")
main_rs.write_text(main_updated)

files = [
    Path("scripts/new-video.sh"),
    Path("README.md"),
    Path("skills/fframes-video/SKILL.md"),
    Path("skills/fframes-video/references/3d.md"),
    Path("skills/fframes-video/references/api.md"),
]
pattern = re.compile(r"\d+\.\d+\.\d+-zxg\.\d+")
for path in files:
    source = path.read_text()
    updated, count = pattern.subn(version, source)
    if count == 0:
        raise SystemExit(f"{path}: no fork version pin found")
    path.write_text(updated)
PY

cargo fmt --manifest-path cargo-fframes/Cargo.toml
cargo test -p cargo-fframes
git add cargo-fframes/src/main.rs scripts/new-video.sh README.md skills/fframes-video/SKILL.md skills/fframes-video/references/3d.md skills/fframes-video/references/api.md
if ! git diff --cached --quiet; then
  git commit -m "chore: release $VERSION"
fi

echo "→ Creating tag $TAG"
git tag -a "$TAG" -m "Release $VERSION"

echo "→ Pushing to origin"
git push origin
git push origin "$TAG"

echo ""
echo "Release $VERSION created and pushed."
echo "CI will create the source-only GitHub Release: https://github.com/codesfly/fframes/actions"
