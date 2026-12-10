#!/usr/bin/env bash
# Build all AstraOS Arch Linux packages (core split workspace + themes + optional yay)
# and generate a pacman repository database (<repo-name>.db.tar.gz).
set -euo pipefail

repo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
repo_name="astraos"
binary_dir="${ASTRA_BINARY_DIR:-}"
sign_key="${ASTRA_GPG_KEY:-}"
with_yay=0
output_dir=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --repo-name)
            repo_name="${2:?missing value for --repo-name}"
            shift 2
            ;;
        --binary-dir)
            binary_dir="${2:?missing value for --binary-dir}"
            shift 2
            ;;
        --sign-key)
            sign_key="${2:?missing value for --sign-key}"
            shift 2
            ;;
        --with-yay)
            with_yay=1
            shift
            ;;
        -h|--help)
            cat <<'EOF'
Usage: packages/build-repo.sh [OPTIONS] [OUTPUT_DIR]

Options:
  --repo-name NAME    Pacman repository database name (default: astraos)
  --binary-dir DIR    Reuse prebuilt release binaries instead of running cargo build
  --sign-key KEYID    GPG key ID for signing packages and repository database
  --with-yay          Also build/reuse yay package via packages/astra-yay/build-local-repo.sh
EOF
            exit 0
            ;;
        -*)
            printf 'Unknown option: %s\n' "$1" >&2
            exit 1
            ;;
        *)
            output_dir="$1"
            shift
            ;;
    esac
done

output_dir=$(realpath -m -- "${output_dir:-$repo_dir/out/repo}")

for tool in makepkg repo-add; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf '%s is required (Arch package: pacman).\n' "$tool" >&2
        exit 1
    fi
done

mkdir -p -- "$output_dir"

if [[ -z "$binary_dir" ]]; then
    target_dir="${CARGO_TARGET_DIR:-$repo_dir/out/rust}"
    cargo build --manifest-path "$repo_dir/Cargo.toml" --locked --release \
        --target-dir "$target_dir" --workspace
    binary_dir="$target_dir/release"
fi
binary_dir=$(realpath -e -- "$binary_dir")

work_dir=$(mktemp -d "${TMPDIR:-/tmp}/astraos-repo.XXXXXXXX")
trap 'rm -rf -- "$work_dir"' EXIT
pkg_stage="$work_dir/pkgs"
build_stage="$work_dir/build"
src_stage="$work_dir/src"
srcpkg_stage="$work_dir/srcpkgs"
log_stage="$work_dir/log"
mkdir -p -- "$pkg_stage" "$build_stage" "$src_stage" "$srcpkg_stage" "$log_stage"

if [[ $(id -u) -eq 0 ]]; then
    id -u astrabuild >/dev/null 2>&1 || useradd -m -r -s /bin/bash astrabuild
    chown -R astrabuild:astrabuild "$work_dir"
fi

run_makepkg() {
    local pkg_dir="$1"
    local -a args=(--nodeps --nocheck --force --clean --noconfirm)
    if [[ -n "$sign_key" ]]; then
        args+=(--sign --key "$sign_key")
    fi

    if [[ $(id -u) -eq 0 ]]; then
        local epoch_env=""
        if [[ -n "${SOURCE_DATE_EPOCH:-}" ]]; then
            epoch_env="SOURCE_DATE_EPOCH='$SOURCE_DATE_EPOCH'"
        fi
        su -s /bin/bash astrabuild -c "
            set -euo pipefail
            cd '$pkg_dir'
            PKGEXT='.pkg.tar.zst' \
            PKGDEST='$pkg_stage' \
            BUILDDIR='$build_stage' \
            SRCDEST='$src_stage' \
            SRCPKGDEST='$srcpkg_stage' \
            LOGDEST='$log_stage' \
            ASTRA_SOURCE_DIR='$repo_dir' \
            ASTRA_BINARY_DIR='$binary_dir' \
            $epoch_env \
            makepkg ${args[*]}
        "
    else
        (
            cd -- "$pkg_dir"
            PKGEXT='.pkg.tar.zst' \
            PKGDEST="$pkg_stage" \
            BUILDDIR="$build_stage" \
            SRCDEST="$src_stage" \
            SRCPKGDEST="$srcpkg_stage" \
            LOGDEST="$log_stage" \
            ASTRA_SOURCE_DIR="$repo_dir" \
            ASTRA_BINARY_DIR="$binary_dir" \
            makepkg "${args[@]}"
        )
    fi
}

for pkg_dir in \
    "$repo_dir/packages/astraos" \
    "$repo_dir/packages/astra-cursor-theme" \
    "$repo_dir/packages/astra-plymouth-theme"; do
    run_makepkg "$pkg_dir"
done

if [[ $with_yay -eq 1 && -x "$repo_dir/packages/astra-yay/build-local-repo.sh" ]]; then
    yay_cache="${ASTRA_YAY_CACHE:-$output_dir/.yay-cache}"
    if [[ ! -d "$yay_cache" ]]; then
        mkdir -p -- "$yay_cache"
        shopt -s nullglob
        old_yay=("$output_dir"/yay*.pkg.tar.*)
        if [[ ${#old_yay[@]} -gt 0 ]]; then
            cp -f -- "${old_yay[@]}" "$yay_cache/"
        fi
        shopt -u nullglob
    fi
    bash "$repo_dir/packages/astra-yay/build-local-repo.sh" "$yay_cache"
    for yay_pkg in "$yay_cache"/yay*.pkg.tar.zst; do
        [[ -f "$yay_pkg" ]] || continue
        cp -f -- "$yay_pkg" "$pkg_stage/"
        if [[ -n "$sign_key" ]]; then
            gpg --batch --yes --detach-sign --local-user "$sign_key" \
                --output "$pkg_stage/${yay_pkg##*/}.sig" "$pkg_stage/${yay_pkg##*/}"
        fi
    done
fi

# Replace previous repository artifacts cleanly in output_dir.
find "$output_dir" -maxdepth 1 \( \
    -name 'astra-*.pkg.tar.*' -o \
    -name 'yay*.pkg.tar.*' -o \
    -name "${repo_name}.db*" -o \
    -name "${repo_name}.files*" \
\) -delete

cp -a -- "$pkg_stage"/*.pkg.tar.zst "$output_dir/"
shopt -s nullglob
sigs=("$pkg_stage"/*.pkg.tar.zst.sig)
if [[ ${#sigs[@]} -gt 0 ]]; then
    cp -a -- "${sigs[@]}" "$output_dir/"
fi
shopt -u nullglob

repo_args=()
if [[ -n "$sign_key" ]]; then
    repo_args+=(--sign --key "$sign_key")
fi

repo-add "${repo_args[@]}" "$output_dir/${repo_name}.db.tar.gz" "$output_dir"/*.pkg.tar.zst

printf 'Built pacman repository: %s (%d packages)\n' \
    "$output_dir/${repo_name}.db.tar.gz" \
    "$(find "$output_dir" -maxdepth 1 -name '*.pkg.tar.zst' | wc -l)"
