#!/usr/bin/env bash
# Build an Arch Linux package for yay compatible with the current libalpm
# and populate a local pacman repository (astra-local.db.tar.gz) for archiso.
set -euo pipefail

repo_out=$(realpath -m -- "${1:?usage: build-local-repo.sh <local-repo-dir>}")
mkdir -p -- "$repo_out"

verify_yay_pkg() {
    local pkg="$1"
    local tmp
    tmp=$(mktemp -d)
    local ok=1
    if bsdtar -xf "$pkg" -C "$tmp" usr/bin/yay 2>/dev/null && [[ -x "$tmp/usr/bin/yay" ]]; then
        if ldd "$tmp/usr/bin/yay" | grep -q 'not found'; then
            ldd "$tmp/usr/bin/yay" >&2
        else
            ok=0
        fi
    fi
    rm -rf -- "$tmp"
    return "$ok"
}

# Reuse cached package if it still matches the current libalpm soname.
existing=$(find "$repo_out" -maxdepth 1 -name 'yay*.pkg.tar.*' ! -name '*-debug-*' | head -n 1 || true)
if [[ -n "$existing" ]] && verify_yay_pkg "$existing"; then
    if [[ ! -f "$repo_out/astra-local.db.tar.gz" ]]; then
        rm -f -- "$repo_out"/astra-local.db* "$repo_out"/astra-local.files*
        repo-add "$repo_out/astra-local.db.tar.gz" "$existing"
    fi
    printf 'Reusing cached yay package: %s\n' "$existing"
    exit 0
fi
rm -f -- "$repo_out"/yay*.pkg.tar.* "$repo_out"/astra-local.*

if [[ $(id -u) -eq 0 ]]; then
    pacman -S --needed --noconfirm git base-devel
fi

build_aur_pkg() {
    local aur_name="$1"
    local work
    work=$(mktemp -d "${TMPDIR:-/var/tmp}/astra-yay.XXXXXXXX")
    local ok=1

    if [[ $(id -u) -eq 0 ]]; then
        id -u astrabuild >/dev/null 2>&1 || useradd -m -r -s /bin/bash astrabuild
        chown astrabuild:astrabuild "$work"
        if su -s /bin/bash astrabuild -c "
            set -euo pipefail
            cd '$work'
            git clone --depth=1 'https://aur.archlinux.org/${aur_name}.git' src
            cd src
            PKGEXT='.pkg.tar.zst' makepkg --noconfirm --nocheck --nodeps
        "; then
            ok=0
        fi
    else
        if (
            cd "$work"
            git clone --depth=1 "https://aur.archlinux.org/${aur_name}.git" src
            cd src
            PKGEXT='.pkg.tar.zst' makepkg --noconfirm --nocheck --nodeps
        ); then
            ok=0
        fi
    fi

    if [[ $ok -eq 0 ]]; then
        local pkg
        pkg=$(find "$work/src" -maxdepth 1 -name "${aur_name}-*.pkg.tar.zst" ! -name '*-debug-*' | head -n 1 || true)
        if [[ -n "$pkg" ]] && verify_yay_pkg "$pkg"; then
            cp -f -- "$pkg" "$repo_out/"
        else
            ok=1
        fi
    fi

    rm -rf -- "$work"
    return "$ok"
}

# Try fast prebuilt yay-bin first; if its libalpm soname mismatches the snapshot, compile yay from source.
if ! build_aur_pkg yay-bin; then
    printf 'yay-bin unavailable or incompatible with current libalpm; building yay from source...\n' >&2
    if [[ $(id -u) -eq 0 ]]; then
        pacman -S --needed --noconfirm go
    fi
    build_aur_pkg yay
fi

rm -f -- "$repo_out"/astra-local.db* "$repo_out"/astra-local.files*
repo-add "$repo_out/astra-local.db.tar.gz" "$repo_out"/yay*.pkg.tar.zst
printf 'Built local yay repo: %s\n' "$repo_out/astra-local.db.tar.gz"
