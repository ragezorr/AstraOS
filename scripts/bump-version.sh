#!/usr/bin/env bash
# Check or bump AstraOS lockstep release version across Cargo.toml,
# packages/astraos/PKGBUILD, and image/archiso/profiledef.sh.
set -euo pipefail

repo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)

cargo_toml="$repo_dir/Cargo.toml"
core_pkgbuild="$repo_dir/packages/astraos/PKGBUILD"
profiledef="$repo_dir/image/archiso/profiledef.sh"
cursor_pkgbuild="$repo_dir/packages/astra-cursor-theme/PKGBUILD"
plymouth_pkgbuild="$repo_dir/packages/astra-plymouth-theme/PKGBUILD"

read_cargo_ver() {
    awk '
        /^\[workspace\.package\]/ { in_sec = 1; next }
        /^\[/ { in_sec = 0 }
        in_sec && /^version[[:space:]]*=/ {
            gsub(/^[^"]*"|".*$/, "")
            print
            exit
        }
    ' "$cargo_toml"
}

read_pkgver() {
    sed -n 's/^pkgver=//p' "$1" | head -n 1
}

read_iso_ver() {
    sed -n 's/^iso_version="\([^"]*\)"/\1/p' "$profiledef" | head -n 1
}

usage() {
    cat <<'EOF'
Usage:
  scripts/bump-version.sh --check [--tag vX.Y.Z]
  scripts/bump-version.sh <X.Y.Z> [--with-themes]
EOF
}

if [[ $# -lt 1 ]]; then
    usage >&2
    exit 1
fi

if [[ "$1" == "-h" || "$1" == "--help" ]]; then
    usage
    exit 0
fi

if [[ "$1" == "--check" ]]; then
    shift
    expected_tag=""
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --tag)
                expected_tag="${2:?missing value for --tag}"
                shift 2
                ;;
            *)
                printf 'Unknown option: %s\n' "$1" >&2
                exit 1
                ;;
        esac
    done

    cargo_ver=$(read_cargo_ver)
    pkg_ver=$(read_pkgver "$core_pkgbuild")
    iso_ver=$(read_iso_ver)

    if [[ -z "$cargo_ver" || "$cargo_ver" != "$pkg_ver" || "$cargo_ver" != "$iso_ver" ]]; then
        printf 'Version mismatch:\n  Cargo.toml:                 %s\n  packages/astraos/PKGBUILD:  %s\n  image/archiso/profiledef.sh:%s\n' \
            "$cargo_ver" "$pkg_ver" "$iso_ver" >&2
        exit 1
    fi

    if [[ -n "$expected_tag" ]]; then
        tag_ver="${expected_tag#v}"
        if [[ "$tag_ver" != "$cargo_ver" ]]; then
            printf 'Tag version (%s) does not match workspace version (%s).\n' \
                "$expected_tag" "$cargo_ver" >&2
            exit 1
        fi
    fi

    printf 'AstraOS version OK: %s\n' "$cargo_ver"
    exit 0
fi

new_ver="$1"
shift
with_themes=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --with-themes)
            with_themes=1
            shift
            ;;
        *)
            printf 'Unknown option: %s\n' "$1" >&2
            exit 1
            ;;
    esac
done

if [[ ! "$new_ver" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$ ]]; then
    printf 'Invalid SemVer version: %s\n' "$new_ver" >&2
    exit 1
fi

python3 - "$new_ver" "$cargo_toml" "$core_pkgbuild" "$profiledef" "$with_themes" "$cursor_pkgbuild" "$plymouth_pkgbuild" <<'PY'
import pathlib, re, sys

new_ver, cargo_p, core_pkg_p, profile_p, with_themes, cursor_p, plymouth_p = sys.argv[1:]

def sub_once(path_str: str, pattern: str, repl: str) -> None:
    p = pathlib.Path(path_str)
    text = p.read_text(encoding="utf-8")
    new_text, count = re.subn(pattern, repl, text, count=1, flags=re.M)
    if count != 1:
        raise SystemExit(f"Expected 1 match in {path_str} for {pattern!r}, got {count}")
    p.write_text(new_text, encoding="utf-8")

sub_once(cargo_p, r'(?s)(\[workspace\.package\][^\[]*?^version\s*=\s*)"[^"]+"', rf'\1"{new_ver}"')
sub_once(core_pkg_p, r'^pkgver=.*$', f'pkgver={new_ver}')
sub_once(core_pkg_p, r'^pkgrel=.*$', 'pkgrel=1')
sub_once(profile_p, r'^iso_version="[^"]*"$', f'iso_version="{new_ver}"')

if with_themes == "1":
    for tp in (cursor_p, plymouth_p):
        sub_once(tp, r'^pkgver=.*$', f'pkgver={new_ver}')
        sub_once(tp, r'^pkgrel=.*$', 'pkgrel=1')
PY

if command -v cargo >/dev/null 2>&1; then
    cargo metadata --manifest-path "$cargo_toml" --format-version=1 >/dev/null
fi

printf 'Updated AstraOS version to %s\n' "$new_ver"
