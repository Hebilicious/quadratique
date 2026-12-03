#!/usr/bin/env bash
# Installs with apt the packages among its arguments that the runner's image lacks, and nothing when it has them all:
# the image has them, and a slow mirror once made an apt step take four minutes.
set -euo pipefail
missing=()
for package in "$@"; do
  dpkg-query -W -f='${db:Status-Status}' "$package" 2> /dev/null | grep -qx installed || missing+=("$package")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "installing: ${missing[*]}"
  sudo apt-get update -qq
  sudo apt-get install -y -qq --no-install-recommends "${missing[@]}"
fi
