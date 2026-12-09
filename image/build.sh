#!/usr/bin/env bash
set -euo pipefail

repo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
output_dir=$(realpath -m -- "${1:-$repo_dir/out}")
profile_dir="$repo_dir/image/archiso"

if ! command -v mkarchiso >/dev/null; then
    printf 'mkarchiso is required (Arch package: archiso).\n' >&2
    exit 1
fi

snapshot=$(sed -n 's|^Server = https://archive.archlinux.org/repos/\([0-9/]*\)/.*|\1|p' \
    "$profile_dir/pacman.conf" | sort -u)
if [[ ! $snapshot =~ ^[0-9]{4}/[0-9]{2}/[0-9]{2}$ ]]; then
    printf 'Expected one Arch Linux Archive date in pacman.conf.\n' >&2
    exit 1
fi
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(date -u -d "${snapshot//\//-} 00:00:00" +%s)}

if [[ -z ${ASTRA_BINARY_DIR:-} ]]; then
    cargo build --manifest-path "$repo_dir/Cargo.toml" --locked --release \
        --target-dir "$output_dir/rust" --workspace
    ASTRA_BINARY_DIR="$output_dir/rust/release"
fi

mkdir -p -- "$output_dir"
local_repo=${ASTRA_LOCAL_REPO:-"$output_dir/local-repo"}
bash "$repo_dir/packages/build-repo.sh" \
    --repo-name astraos \
    --binary-dir "$ASTRA_BINARY_DIR" \
    --with-yay \
    "$local_repo"

build_dir=$(mktemp -d "${TMPDIR:-/var/tmp}/astraos.XXXXXXXX")
trap 'rm -rf -- "$build_dir"' EXIT
cp -R -- "$profile_dir" "$build_dir/profile"

# Install ISO bootloader (EFI GRUB) theme outside airootfs.
plymouth_pkg="$repo_dir/packages/astra-plymouth-theme"
install -Dm644 -- "$plymouth_pkg/plymouthd.conf" \
    "$build_dir/profile/airootfs/etc/plymouth/plymouthd.conf"
install -dm755 -- \
    "$build_dir/profile/grub/themes/astraos" \
    "$build_dir/profile/grub/fonts"
install -m644 -- "$plymouth_pkg/grub/astraos/theme.txt" "$plymouth_pkg/grub/astraos/"*.png \
    "$build_dir/profile/grub/themes/astraos/"
if [[ -f /usr/share/grub/unicode.pf2 ]]; then
    install -m644 -- /usr/share/grub/unicode.pf2 "$build_dir/profile/grub/fonts/unicode.pf2"
fi

printf '\n[astraos]\nSigLevel = Optional TrustAll\nServer = file://%s\n' "$local_repo" \
    >> "$build_dir/profile/pacman.conf"
printf 'astra-desktop\nastra-installer\n' >> "$build_dir/profile/packages.x86_64"

if [[ -f "$local_repo/astraos.db.tar.gz" ]]; then
    yay_pkg_name=$(bsdtar -xOf "$local_repo/astraos.db.tar.gz" '*/desc' 2>/dev/null \
        | awk '/^%NAME%$/ { getline; if ($0 ~ /^yay(-bin)?$/) { print; exit } }' || true)
    if [[ -n "$yay_pkg_name" ]]; then
        printf '%s\n' "$yay_pkg_name" >> "$build_dir/profile/packages.x86_64"
    fi
fi

build_log="$output_dir/build.log"
if ! mkarchiso -v -r -w "$build_dir/work" -o "$build_dir/release" \
    "$build_dir/profile" >"$build_log" 2>&1; then
    printf 'ISO build failed. Log: %s\n' "$build_log" >&2
    tail -n 20 "$build_log" >&2
    exit 1
fi

for iso in "$build_dir/release/"*.iso; do
    iso_name=${iso##*/}
    manifest_name="${iso_name%.iso}.packages.txt"
    xorriso -osirrox on -indev "$iso" \
        -extract /astraos/pkglist.x86_64.txt "$build_dir/release/$manifest_name" \
        >>"$build_log" 2>&1
    (cd -- "$build_dir/release" && sha256sum -- "$iso_name" >"$iso_name.sha256")
    install -m644 -- "$build_dir/release/$manifest_name" "$iso" \
        "$build_dir/release/$iso_name.sha256" "$output_dir/"
    printf '%s\n' "$output_dir/$iso_name"
done
