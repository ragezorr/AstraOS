#!/usr/bin/env bash
# Simulate Actions in a disposable local repository with no network or remote.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
tmp=$(mktemp -d)
trap 'python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1])" "$tmp"' EXIT
export GITHUB_OUTPUT="$tmp/outputs" CARGO_NET_OFFLINE=true
cd "$tmp"
git init -q -b main project
cd project
git config user.name 'AstraOS test'
git config user.email 'ci@example.invalid'
mkdir -p scripts src image/archiso packages/{astraos,astra-cursor-theme,astra-plymouth-theme}
cp "$root"/scripts/{bump-version,prepare-release}.sh scripts/
cp "$root/rust-toolchain.toml" .
cat > Cargo.toml <<'TOML'
[workspace]
[workspace.package]
version = "0.6.1"
[package]
name = "astra-release-test"
edition = "2024"
version.workspace = true
TOML
touch src/lib.rs
cargo generate-lockfile --offline
for pkg in packages/*; do printf 'pkgver=0.6.1\npkgrel=1\n' > "$pkg/PKGBUILD"; done
echo 'iso_version="0.6.1"' > image/archiso/profiledef.sh
git add .
git commit -qm base
git tag v0.6.1
git tag pacman-x86_64

plan() {
    : > "$GITHUB_OUTPUT"
    ./scripts/prepare-release.sh "$1"
    cat "$GITHUB_OUTPUT"
}
expect() { grep -Fxq "$1" "$GITHUB_OUTPUT"; }

git commit --allow-empty -qm 'first push'
first=$(git rev-parse HEAD)
plan auto
expect tag=v0.6.2
expect push_tag=true
expect rolling=true
[[ "$(git rev-parse main)" == "$first" && "$(git rev-parse v0.6.2^)" == "$first" ]]
cargo check --locked --offline
grep -Fxq pkgver=0.6.2 packages/astra-cursor-theme/PKGBUILD

git checkout -q main
plan auto
expect tag=v0.6.2
expect push_tag=false
[[ "$(git rev-parse HEAD)" == "$(git rev-parse v0.6.2)" ]]

git checkout -q main
git commit --allow-empty -qm 'second push'
plan auto
expect tag=v0.6.3
git checkout -q --detach "$first"
plan auto
expect skip=true

git checkout -q --detach v0.6.2
GITHUB_REF_NAME=v0.6.2 plan tag
expect rolling=false
git checkout -q main
plan artifact
expect tag=
./scripts/bump-version.sh 0.7.0
git commit -qam 'select next minor'
plan auto
expect tag=v0.7.0
GITHUB_REF_NAME=v0.7.0 plan tag
expect rolling=true
echo 'Release checks passed'
