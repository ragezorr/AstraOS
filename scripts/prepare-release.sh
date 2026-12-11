#!/usr/bin/env bash
# Prepare an isolated release checkout. Never push refs from this step.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
: "${GITHUB_OUTPUT:?missing step output file}"
./scripts/bump-version.sh --check

source_sha=$(git rev-parse HEAD)
latest=$(git tag --sort=-version:refname --list 'v*' | sed -nE '/^v[0-9]+\.[0-9]+\.[0-9]+$/p' | sed -n '1p')
mode=${1:?expected auto, tag or artifact}
push_tag=false
rolling=false

case "$mode" in
    auto)
        if [[ -n "$latest" ]] && git merge-base --is-ancestor "$source_sha" "$latest"; then
            # The tag may already exist if publication failed after git push.
            if [[ "$(git log -1 --format='%(trailers:key=AstraOS-Source,valueonly)' "$latest")" == "$source_sha" ]]; then
                tag=$latest
                git checkout --detach "$tag"
            else
                echo "Already covered by $latest. Skipping this push."
                echo 'skip=true' >> "$GITHUB_OUTPUT"
                exit 0
            fi
        else
            base=$(sed -n 's/^pkgver=//p' packages/astraos/PKGBUILD)
            [[ "$base" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Expected stable version: $base" >&2; exit 1; }
            # A higher version explicitly selected in main takes precedence.
            version=$base
            if [[ -n "$latest" && "$(printf '%s\n' "v$base" "$latest" | sort -V | tail -n1)" == "$latest" ]]; then
                version="${latest%.*}.$((10#${latest##*.} + 1))"
                version=${version#v}
            fi
            tag="v$version"
            git checkout --detach "$source_sha"
            ./scripts/bump-version.sh "$version" --with-themes
            git add -- Cargo.toml Cargo.lock image/archiso/profiledef.sh \
                packages/{astraos,astra-cursor-theme,astra-plymouth-theme}/PKGBUILD
            git -c user.name='github-actions[bot]' \
                -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
                commit --allow-empty -m "release: $tag" -m "AstraOS-Source: $source_sha"
            git tag "$tag"
            push_tag=true
        fi
        rolling=true
        ;;
    tag)
        tag=${GITHUB_REF_NAME:?missing release tag}
        [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
        [[ "$(git rev-parse "$tag^{commit}")" == "$source_sha" ]]
        if [[ "$tag" == "$latest" ]]; then
            rolling=true
        fi
        ;;
    artifact)
        echo 'tag=' >> "$GITHUB_OUTPUT"
        exit 0
        ;;
    *) echo "Unknown release mode: $mode" >&2; exit 1 ;;
esac

./scripts/bump-version.sh --check --tag "$tag"
printf 'tag=%s\npush_tag=%s\nrolling=%s\n' "$tag" "$push_tag" "$rolling" >> "$GITHUB_OUTPUT"
