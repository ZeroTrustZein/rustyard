#!/usr/bin/env bash
set -euo pipefail

review=$1
root=$2
mkdir -p "$root"
jq -r '.[] | select(.target.tag != null) | [.id, .target.owner, .target.repo, .target.tag] | @tsv' "$review" |
while IFS=$'\t' read -r id owner repo tag; do
  [[ $id =~ ^[a-z0-9][a-z0-9-]*$ ]] || continue
  git -c core.hooksPath=/dev/null -c advice.detachedHead=false clone -q --depth 1 \
    --branch "$tag" --no-recurse-submodules "https://github.com/$owner/$repo" "$root/$id" ||
    echo "$id: could not fetch $owner/$repo at $tag"
done
