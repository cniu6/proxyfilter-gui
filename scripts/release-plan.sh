#!/usr/bin/env bash
# Decides what a run of .github/workflows/ci.yml does: check, package, publish.
# A version is released once, by either
#   - a push to main whose display version has no tag yet and has release notes
#     in docs/releases/v<version>.md, or
#   - a pushed version tag.
# It only reads. Run from the repository root.
#   EVENT, REF, REPO (owner/name) and, for a manual run, MODE come from the run.
# Writes check, package, publish, prerelease, tag and previous to GITHUB_OUTPUT.
set -euo pipefail
source "$(cd "$(dirname "$0")/.." && pwd)/installer/unix/version.sh"

die() { echo "::error::$*" >&2; exit 1; }
# Is version $1 newer than version $2?
newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n 1)" = "$1" ]; }

proxyfilter_versions Cargo.toml
version=$PF_DISPLAY_VERSION
check=false package=false publish=false prerelease=false tag= previous=

published=$(gh api "repos/$REPO/releases?per_page=100" \
  --jq '.[] | select((.draft or .prerelease) | not) | .tag_name' | sed 's/^v//' | sort -V)
latest=$(printf '%s\n' "$published" | tail -n 1)

case "$EVENT $REF" in
  workflow_dispatch\ *)
    check=true
    if [ "${MODE:-test}" = build ]; then package=true; fi
    ;;
  push\ refs/tags/v*)
    tag=${REF#refs/tags/}
    disp=${version//./\\.}
    num=${PF_NUMERIC_VERSION//./\\.}
    if [ "$tag" = "v$version" ]; then
      if [ -n "$latest" ] && ! newer "$version" "$latest"; then
        die "$tag is not newer than the published v$latest"
      fi
    elif [[ "$tag" =~ ^v(${disp}|${num})-[0-9A-Za-z.-]+$ ]]; then
      prerelease=true
    else
      die "Tag $tag does not match v$version or a prerelease v$PF_NUMERIC_VERSION-*"
    fi
    check=true package=true publish=true
    ;;
  push\ refs/heads/main)
    tag=v$version
    refs=$(gh api "repos/$REPO/git/matching-refs/tags/$tag" --jq '.[].ref')
    if printf '%s\n' "$refs" | grep -qxF "refs/tags/$tag"; then
      echo "$tag already has a tag: nothing to release"
    elif [ ! -f "docs/releases/$tag.md" ]; then
      echo "::notice::No docs/releases/$tag.md yet, so $tag is not released"
    elif [ -n "$latest" ] && ! newer "$version" "$latest"; then
      echo "::warning::$tag is not newer than the published v$latest, so it is not released"
    else
      check=true package=true publish=true
    fi
    ;;
  *) die "Unexpected event $EVENT on $REF" ;;
esac

# The release an installed copy is upgraded from.
if [ "$package" = true ]; then
  for candidate in $published; do
    if newer "$version" "$candidate"; then previous=v$candidate; fi
  done
fi

printf '%s\n' "check=$check" "package=$package" "publish=$publish" \
  "prerelease=$prerelease" "tag=$tag" "previous=$previous" | tee -a "$GITHUB_OUTPUT"
