#!/bin/sh
# Sets the version in Cargo.toml and README.md, commits, and tags it: scripts/release.sh 0.2.0
# Pushing the tag publishes the release.
set -eu
cd "$(dirname "$0")/.."

version=${1:?usage: scripts/release.sh X.Y.Z}
version=${version#v}
git diff --quiet HEAD || {
  echo "commit your changes first" >&2
  exit 1
}

sed -i '' "s/^version = \".*\"$/version = \"$version\"/" Cargo.toml
sed -i '' "s/\"\\^[0-9.]*\"/\"^$version\"/" README.md
cargo update --workspace --offline --quiet
git commit -qam "chore: release v$version"
git tag "v$version"
echo "tagged v$version, publish it with: git push origin main v$version"
