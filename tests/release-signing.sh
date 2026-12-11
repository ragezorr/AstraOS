#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
fixture=$(mktemp -d)
mkdir -m700 "$fixture/keyring" "$fixture/repo" "$fixture/package"
cleanup() {
    GNUPGHOME="$fixture/keyring" gpgconf --kill all 2>/dev/null || true
    python3 -c 'import shutil, sys; shutil.rmtree(sys.argv[1])' "$fixture"
}
trap cleanup EXIT
repo=$fixture/repo

cat >"$fixture/package/.PKGINFO" <<'PACKAGE'
pkgname = astraos-test
pkgbase = astraos-test
pkgver = 1-1
pkgdesc = Release signing test package
builddate = 1
size = 1
arch = any
PACKAGE
bsdtar --zstd -cf "$repo/astraos-test-1-1-any.pkg.tar.zst" -C "$fixture/package" .PKGINFO
repo-add "$repo/astraos.db.tar.gz" "$repo/astraos-test-1-1-any.pkg.tar.zst"

check_checksums_and_indexes() (
    cd "$repo"
    sha256sum --check SHA256SUMS
    cmp astraos.db astraos.db.tar.gz
    cmp astraos.files astraos.files.tar.gz
)

GPG_PRIVATE_KEY='' "$root/scripts/prepare-release-assets.sh" "$repo"
check_checksums_and_indexes
test -z "$(find "$repo" -maxdepth 1 \( -name '*.sig' -o -name 'astraos-signing-key.asc' \) -print -quit)"
echo "Unsigned release asset checks passed"

GNUPGHOME="$fixture/keyring" gpg --batch --passphrase '' --quick-generate-key \
    'AstraOS signing test <ci@example.invalid>' ed25519 sign 1d
GPG_PRIVATE_KEY=$(GNUPGHOME="$fixture/keyring" gpg --batch --armor --export-secret-keys) \
    GPG_KEY_ID='' GPG_PASSPHRASE='' "$root/scripts/prepare-release-assets.sh" "$repo"
check_checksums_and_indexes
for file in astraos-test-1-1-any.pkg.tar.zst astraos.db.tar.gz astraos.files.tar.gz; do
    GNUPGHOME="$fixture/keyring" gpg --batch --verify "$repo/$file.sig" "$repo/$file"
done
cmp "$repo/astraos.db.sig" "$repo/astraos.db.tar.gz.sig"
cmp "$repo/astraos.files.sig" "$repo/astraos.files.tar.gz.sig"
test -s "$repo/astraos-signing-key.asc"
test -z "$(find "$repo" -maxdepth 1 -name '*.tar.gz.old*' -print -quit)"
bsdtar -xOf "$repo/astraos.db.tar.gz" '*/desc' >"$fixture/description"
grep -Fxq '%PGPSIG%' "$fixture/description"
echo "Release signing checks passed"
