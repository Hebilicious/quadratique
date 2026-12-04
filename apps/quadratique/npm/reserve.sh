#!/bin/sh
# Publishes version 0.0.0 of each npm package it is given, holding only a README, so that the
# package exists and can get a trusted publisher on npmjs.com. Run it once per new package, logged
# in to npm (`npm login`). The release workflow publishes every later version.
#
# usage: sh reserve.sh <package>...    for example: sh reserve.sh @quadratique/linux-x64
set -eu
[ $# -gt 0 ] || { echo "usage: sh reserve.sh <package>..." >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
repository=$(cd "$here/../../.." && pwd)
mkdir -p "$repository/.tmp"
work=$(mktemp -d "$repository/.tmp/npm-reserve.XXXXXX")
trap 'rm -rf "$work"' EXIT

for name in "$@"; do
  folder="$work/$(echo "$name" | tr '/@' '__')"
  mkdir -p "$folder"
  NAME=$name node -e '
    const manifest = {
      name: process.env.NAME,
      version: "0.0.0",
      description: "Reserves the name. Install the package quadratique.",
      license: "MIT",
      repository: { type: "git", url: "git+https://github.com/Hebilicious/quadratique.git" },
    };
    process.stdout.write(JSON.stringify(manifest, null, 2) + "\n");
  ' > "$folder/package.json"
  printf '# %s\n\nThis version only reserves the name. Install the package [`quadratique`](https://www.npmjs.com/package/quadratique).\n' "$name" > "$folder/README.md"
  (cd "$folder" && npm publish --access public --ignore-scripts)
  echo "Published $name 0.0.0. Now add its trusted publisher: https://www.npmjs.com/package/$name/access"
done
