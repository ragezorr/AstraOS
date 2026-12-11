#!/usr/bin/env bash
# Sign published packages and indexes using an isolated keyring.
set -euo pipefail
: "${GPG_PRIVATE_KEY:?ASTRA_GPG_PRIVATE_KEY is required for signing}"
repo=$(realpath -- "${1:?expected the package repository directory}")
export GNUPGHOME
GNUPGHOME=$(mktemp -d)
cleanup() {
    gpgconf --kill all 2>/dev/null || true
    python3 -c 'import shutil, sys; shutil.rmtree(sys.argv[1])' "$GNUPGHOME"
}
trap cleanup EXIT
# Keep the signing material in this shell and pass it over stdin.
key_data=$GPG_PRIVATE_KEY
passphrase=${GPG_PASSPHRASE:-}
unset GPG_PRIVATE_KEY GPG_PASSPHRASE
printf '%s\n' "$key_data" | gpg --batch --import
unset key_data
key=${GPG_KEY_ID:-$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" && !seen++ { print $10 }')}
: "${key:?no signing key found}"
sign_and_verify() {
    local file=$1
    printf '%s\n' "$passphrase" |
        gpg --batch --yes --pinentry-mode loopback --passphrase-fd 0 \
            --local-user "$key" --detach-sign -- "$file"
    gpg --batch --verify "$file.sig" "$file"
}
cd "$repo"
for package in *.pkg.tar.zst; do
    sign_and_verify "$package"
done

# Embed package signatures before signing the rebuilt indexes.
repo-add --include-sigs astraos.db.tar.gz ./*.pkg.tar.zst
# The previous indexes from repo-add are build artifacts.
rm -f -- astraos.{db,files}.tar.gz.old{,.sig}
for index in astraos.db astraos.files; do
    sign_and_verify "$index.tar.gz"
    install -m644 -- "$index.tar.gz.sig" "$index.sig.copy"
    mv -T -- "$index.sig.copy" "$index.sig"
done
gpg --batch --armor --export "$key" > astraos-signing-key.asc
test -s astraos-signing-key.asc
