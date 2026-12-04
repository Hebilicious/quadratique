#!/bin/sh
# Packs the npm packages with a stand-in binary for this machine's platform, installs them into a
# throwaway project from the tarballs only, and checks that the launcher runs the binary with its
# arguments, its exit status and its standard streams.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repository=$(cd "$here/../../.." && pwd)
mkdir -p "$repository/.tmp"
work=$(mktemp -d "$repository/.tmp/npm-test.XXXXXX")
trap 'rm -rf "$work"' EXIT

case $(uname -s)-$(uname -m) in
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  Linux-aarch64) target=aarch64-unknown-linux-gnu ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  *) echo "npm ships no binary for $(uname -s)-$(uname -m): nothing to test." ; exit 0 ;;
esac
version=$(node -p 'require(process.argv[1]).version' "$here/quadratique/package.json")

# release-please sets the version of the crates and of the npm packages together.
crates=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/../Cargo.toml")
[ "$version" = "$crates" ] || { echo "FAIL: quadratique/package.json is at $version, the crates at $crates" >&2; exit 1; }

# The stand-in prints its arguments and a line on standard error, and exits with status 3.
cat > "$work/quadratique" <<'STANDIN'
#!/bin/sh
echo "args: $*"
echo "to stderr" >&2
exit 3
STANDIN
chmod 755 "$work/quadratique"

node "$here/pack.mjs" --version "$version" --out "$work/packed" "$target=$work/quadratique" > /dev/null

fail() { echo "FAIL: $*" >&2; exit 1; }

[ "$(node -p 'require(process.argv[1]).length' "$work/packed/packages.json")" = 2 ] \
  || fail "packages.json does not list the platform package and quadratique"

# Each tarball holds exactly the files that it should, and the binary keeps its executable bit.
listing() { tar -tzvf "$1" | awk '{ print $1, $NF }' | LC_ALL=C sort | tr '\n' ' '; }
platform_tarball=$(ls "$work/packed"/quadratique-*-"$version".tgz)
[ "$(listing "$platform_tarball")" = "-rw-r--r-- package/LICENSE -rw-r--r-- package/README.md -rw-r--r-- package/package.json -rwxr-xr-x package/bin/quadratique " ] \
  || fail "the platform tarball holds: $(listing "$platform_tarball")"
[ "$(listing "$work/packed/quadratique-$version.tgz")" = "-rw-r--r-- package/LICENSE -rw-r--r-- package/README.md -rw-r--r-- package/package.json -rwxr-xr-x package/bin/quadratique.js " ] \
  || fail "the quadratique tarball holds: $(listing "$work/packed/quadratique-$version.tgz")"

# Installs from the tarballs only: the platform package by its file, then quadratique, whose
# optional dependency is then already satisfied, with no registry.
mkdir "$work/project"
cd "$work/project"
echo '{"name":"npm-test","private":true}' > package.json
npm install --offline --no-audit --no-fund --ignore-scripts "$platform_tarball" "$work/packed/quadratique-$version.tgz" > /dev/null 2>&1 \
  || fail "npm could not install the tarballs"

status=0
./node_modules/.bin/quadratique one "two words" > "$work/out" 2> "$work/err" || status=$?
[ "$status" = 3 ] || fail "the launcher exited with $status, not the binary's 3"
[ "$(cat "$work/out")" = "args: one two words" ] || fail "standard output was: $(cat "$work/out")"
[ "$(cat "$work/err")" = "to stderr" ] || fail "standard error was: $(cat "$work/err")"

# Without the platform package, the launcher says what to do.
rm -rf "node_modules/@quadratique"
status=0
./node_modules/.bin/quadratique > /dev/null 2> "$work/err" || status=$?
[ "$status" = 1 ] || fail "with no platform package the launcher exited with $status, not 1"
grep -q "is not installed" "$work/err" || fail "with no platform package the launcher said: $(cat "$work/err")"

echo "ok: the npm packages install from their tarballs and run the binary of $target"
