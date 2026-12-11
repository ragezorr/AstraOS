#!/usr/bin/env bash
# Check both the package set and the files pacman will request.
set -euo pipefail
repo=${1:-out/repo}
expected=$(sed -n 's/^pkgver=//p' packages/astraos/PKGBUILD)
rel=$(sed -n 's/^pkgrel=//p' packages/astraos/PKGBUILD)
files=$(bsdtar -xOf "$repo/astraos.db.tar.gz" '*/desc' | awk '/^%FILENAME%$/ { getline; print }')
for pkg in astra-info astra-compositor astra-shell astra-greeter astra-files \
           astra-terminal astra-settings astra-installer astra-desktop \
           astra-cursor-theme astra-plymouth-theme; do
    if [[ "$pkg" == *-theme ]]; then
        version=$(sed -n 's/^pkgver=//p' "packages/$pkg/PKGBUILD")
        revision=$(sed -n 's/^pkgrel=//p' "packages/$pkg/PKGBUILD")
        file="$pkg-$version-$revision-any.pkg.tar.zst"
    else
        arch=x86_64
        if [[ "$pkg" == astra-desktop ]]; then arch=any; fi
        file="$pkg-$expected-$rel-$arch.pkg.tar.zst"
    fi
    if [[ ! -s "$repo/$file" ]] || ! grep -Fxq "$file" <<< "$files"; then
        echo "Missing package or database entry: $file" >&2
        exit 1
    fi
    printf '%s\n' "$file"
done
