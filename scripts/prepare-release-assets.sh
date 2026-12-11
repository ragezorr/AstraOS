#!/usr/bin/env bash
set -euo pipefail

repo=${1:?expected the package repository directory}
if [[ -n "${GPG_PRIVATE_KEY:-}" ]]; then
    "$(dirname -- "${BASH_SOURCE[0]}")/sign-release.sh" "$repo"
fi

cd -- "$repo"
for index in astraos.db astraos.files; do
    cp --remove-destination "$index.tar.gz" "$index"
done
sha256sum -- *.pkg.tar.zst astraos.db.tar.gz astraos.files.tar.gz > SHA256SUMS
