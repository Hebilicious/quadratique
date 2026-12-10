#!/usr/bin/env nu
# Checks the packaging preflight and how build.rs embeds the web app, in the repository and in a packaged crate.

def fail [message: string] {
  print --stderr $"FAIL: ($message)"
  exit 1
}

def pass [message: string] {
  print $"ok: ($message)"
}

# The last lines of a log, for a failure message.
def last-lines [log: string, count: int = 5]: nothing -> string {
  $log | lines | last $count | str join "\n"
}

# The test stages its own copy and must leave a web app that a maintainer staged in this checkout as it was.
def staged-here [root: path]: nothing -> list {
  let folder = $root | path join server web-dist
  if not ($folder | path exists) { return [] }
  glob $"($folder)/**/*"
  | where { ($in | path type) == "file" }
  | each {|file| { file: $file, sha256: (open --raw $file | hash sha256) } }
  | sort-by file
}

# A copy of what the preflight reads, links kept as links. Returns the copy's folder apps/quadratique.
def fixture [scratch: path, root: path, repository: path]: nothing -> path {
  let repo = $scratch | path join repo
  rm -rf $repo
  let fixture = $repo | path join apps quadratique
  mkdir $fixture
  cp ($repository | path join LICENSE) ($repo | path join LICENSE)
  let paths = [
    catalog/quadratique.acidcat.json skill/quadratique core/src/app/quadratique.acidcat.json
    cli/src/skill core/LICENSE server/LICENSE cli/LICENSE web/dist server/preflight.nu
  ]
  for path in $paths {
    mkdir ($fixture | path join ($path | path dirname))
    ^cp -a ($root | path join $path) ($fixture | path join $path)
  }
  ^cp -R ($root | path join web dist) ($fixture | path join server web-dist)
  $fixture
}

# Runs the fixture's preflight on the fixture, with the nu that runs this test.
def preflight [fixture: path]: nothing -> record {
  ^$nu.current-exe ($fixture | path join server preflight.nu) $fixture | complete
}

def preflight-refuses [fixture: path, what: string, says: string] {
  let run = preflight $fixture
  if $run.exit_code == 0 { fail $"the preflight accepts ($what)" }
  if not ($run.stderr | str contains $says) {
    fail $"the preflight refuses ($what) without saying \"($says)\": ($run.stderr)"
  }
  pass $"the preflight refuses ($what) and says why"
}

# build.rs, read from cargo's report of the build script. Returns a record: `ok` is false when cargo or the report
# fails, with the reason in `log`; else `embeds` is `false` when it embeds nothing, or the folder it embeds.
def embedding [target: path, manifest: path, --embedded-web, --patch-core: path]: nothing -> record {
  let features = if $embedded_web { ["--features" "embedded-web"] } else { [] }
  let patch = if $patch_core != null {
    ["--offline" "--config" $"patch.crates-io.quadratique-core.path=\"($patch_core)\""]
  } else {
    ["--locked"]
  }
  let check = (
    with-env { CARGO_TARGET_DIR: $target } {
      ^cargo check --quiet --manifest-path $manifest --message-format=json ...$patch ...$features | complete
    }
  )
  let broken = {|reason| { ok: false, embeds: "", log: $"($check.stderr)\n($reason)" } }
  if $check.exit_code != 0 { return (do $broken "cargo check failed") }

  let reports = (
    $check.stdout
    | lines
    | each { from json }
    | where reason == "build-script-executed"
    | where { $in.package_id? | default "" | str contains "quadratique-server" }
  )
  if ($reports | is-empty) { return (do $broken "cargo reported no build script of quadratique-server") }
  let report = $reports | last

  if "embedded_web" not-in $report.cfgs { return { ok: true, embeds: "false", log: $check.stderr } }

  let generated = $report.out_dir | path join web_app.rs
  if not ($generated | path exists) {
    return (do $broken $"the build script set embedded_web but wrote no ($generated)")
  }
  # The folder of the index.html that the generated source includes, its separator `/` or an escaped `\\`.
  let embeds = (
    open --raw $generated
    | lines
    | parse --regex 'include_bytes!\("(?<folder>.*)(?:/|\\\\)index\.html"\)'
    | get folder
    | str join "\n"
  )
  { ok: true, embeds: $embeds, log: $check.stderr }
}

# A folder as the comparison needs it. On Windows build.rs writes the canonical Windows path, `\\?\D:\a\...` with each
# backslash doubled, and Nushell knows the folder as `D:\a\...`: both become `D:/a/...`.
def comparable [folder: string]: nothing -> string {
  if $folder == "false" or $nu.os-info.name != "windows" { return $folder }
  $folder | str replace --all '\\' '\' | str replace --regex '^\\\\\?\\' '' | str replace --all '\' '/'
}

def expect-embedding [target: path, wanted: string, what: string, manifest: path, --embedded-web, --patch-core: path] {
  let got = embedding $target $manifest --embedded-web=$embedded_web --patch-core=$patch_core
  if not $got.ok { fail $"($what): the build fails: (last-lines $got.log)" }
  if (comparable $got.embeds) != (comparable $wanted) {
    let embeds = if ($got.embeds | is-empty) { "a folder with no index.html" } else { $got.embeds }
    fail $"($what): it embeds ($embeds), not ($wanted)"
  }
  pass $what
}

def expect-refusal [target: path, what: string, manifest: path, --embedded-web, --patch-core: path] {
  let got = embedding $target $manifest --embedded-web=$embedded_web --patch-core=$patch_core
  if $got.ok { fail $"($what): the build succeeds and embeds ($got.embeds)" }
  if not ($got.log | str contains "packaged without its web app") {
    fail $"($what): the build fails without saying to stage the web app: (last-lines $got.log)"
  }
  pass $what
}

def run-tests [scratch: path, root: path, repository: path] {
  let target = $root | path join target package-test

  if not ($root | path join web dist index.html | path exists) {
    fail $"($root)/web/dist has no index.html: run moon run quadratique-web:build"
  }
  let staged_before = staged-here $root

  mut fixture = fixture $scratch $root $repository
  let run = preflight $fixture
  if $run.exit_code != 0 { fail $"the preflight refuses a complete checkout: ($run.stderr)" }
  pass "the preflight accepts a checkout with the staged web app, the links and the licence"

  $fixture = fixture $scratch $root $repository
  rm -rf ($fixture | path join server web-dist)
  preflight-refuses $fixture "a server crate with no staged web app" "quadratique-server:stage-web"

  $fixture = fixture $scratch $root $repository
  "<!-- an older build -->\n" | save --append ($fixture | path join server web-dist index.html)
  preflight-refuses $fixture "a staged web app that is not the current build" "is not the web app in"

  $fixture = fixture $scratch $root $repository
  let catalog_link = $fixture | path join core src app quadratique.acidcat.json
  rm $catalog_link
  "../../../catalog/quadratique.acidcat.json" | save $catalog_link
  preflight-refuses $fixture "a link written as a plain file by a checkout without symbolic links" "no symbolic links"

  $fixture = fixture $scratch $root $repository
  rm ($fixture | path join cli src skill SKILL.md)
  preflight-refuses $fixture "a missing skill file" "SKILL.md is missing"

  $fixture = fixture $scratch $root $repository
  rm ($fixture | path join cli LICENSE)
  "another licence\n" | save ($fixture | path join cli LICENSE)
  preflight-refuses $fixture "a licence that is not the repository's" "cli/LICENSE is not the same"

  let other = $scratch | path join other-web-app
  ^cp -R ($root | path join web dist) $other
  "<!-- another build -->\n" | save --append ($other | path join index.html)

  let server_manifest = $root | path join server Cargo.toml
  expect-embedding $target "false" "a build in the repository without the feature embeds nothing and reads web/dist at each request" $server_manifest
  expect-embedding $target ($root | path join web dist | path expand) "a build in the repository with the feature embedded-web embeds web/dist" $server_manifest --embedded-web
  with-env { QUADRATIQUE_WEB_DIST: $other } {
    expect-embedding $target $other "a build in the repository with the feature embeds the folder that QUADRATIQUE_WEB_DIST names" $server_manifest --embedded-web
  }

  # A copy of the workspace, staged as a publication stages it, packaged without touching this checkout's server/web-dist.
  let workspace = $scratch | path join workspace apps quadratique
  mkdir $workspace
  cp ($repository | path join LICENSE) ($scratch | path join workspace LICENSE)
  # The targets of the crates' links first: Git's bash on Windows copies a link's target, which must exist by then.
  # The catalog's node_modules is not part of a crate, and its links are junctions that Git's bash cannot copy.
  mkdir ($workspace | path join catalog)
  for entry in (ls ($root | path join catalog) | get name | where { ($in | path basename) != "node_modules" }) {
    ^cp -a $entry ($workspace | path join catalog)
  }
  for path in [Cargo.toml Cargo.lock rust-toolchain.toml README.md skill core server cli worker-tx-shim] {
    ^cp -a ($root | path join $path) ($workspace | path join $path)
  }
  mkdir ($workspace | path join worker)
  for entry in (ls ($root | path join worker) | get name | where { ($in | path basename) not-in ["node_modules" "build" ".wrangler"] }) {
    ^cp -a $entry ($workspace | path join worker)
  }
  rm -rf ($workspace | path join server web-dist)
  ^cp -R ($root | path join web dist) ($workspace | path join server web-dist)
  let packaging = (
    do {
      cd $workspace
      with-env { CARGO_TARGET_DIR: $target } { ^cargo package --quiet --locked -p quadratique-core -p quadratique-server --no-verify | complete }
    }
  )
  if $packaging.exit_code != 0 { fail $"cargo package refuses the server crate: ($packaging.stderr)" }

  let registry = $scratch | path join registry
  mkdir $registry
  let version = open --raw ($root | path join Cargo.toml) | lines | parse --regex '^version = "(?<version>.*)"$' | get version | first
  ^tar -xzf ($target | path join package $"quadratique-core-($version).crate") -C $registry
  ^tar -xzf ($target | path join package $"quadratique-server-($version).crate") -C $registry
  let packaged_core = $registry | path join $"quadratique-core-($version)"
  let packaged = $registry | path join $"quadratique-server-($version)"
  # A .crate keeps fixed file times, and cargo's hash of a path crate leaves out its folder, so without this the shared
  # target folder would reuse a build script compiled from an earlier package.
  ^find $packaged_core $packaged -exec touch '{}' '+'
  for crate in [$packaged_core $packaged] {
    if ($crate | path join moon.yml | path exists) {
      fail $"($crate) carries moon.yml, the repository's marker"
    }
  }
  let staged = $packaged | path join web-dist
  let packaged_manifest = $packaged | path join Cargo.toml

  expect-embedding $target $staged "a packaged crate embeds the web app it carries, without the feature" $packaged_manifest --patch-core $packaged_core
  mkdir ($registry | path join web dist)
  "an unrelated folder\n" | save ($registry | path join web dist notes.txt)
  expect-embedding $target $staged "a packaged crate next to an unrelated folder named web still embeds the web app it carries" $packaged_manifest --patch-core $packaged_core
  expect-embedding $target $staged "a packaged crate with the feature embedded-web embeds the web app it carries" $packaged_manifest --embedded-web --patch-core $packaged_core
  with-env { QUADRATIQUE_WEB_DIST: $other } {
    expect-embedding $target $staged "a packaged crate ignores QUADRATIQUE_WEB_DIST and embeds the web app it carries" $packaged_manifest --embedded-web --patch-core $packaged_core
  }

  rm -rf $staged
  expect-refusal $target "a packaged crate with no web app fails to build and says to stage it" $packaged_manifest --patch-core $packaged_core
  with-env { QUADRATIQUE_WEB_DIST: $other } {
    expect-refusal $target "a packaged crate with no web app fails even when QUADRATIQUE_WEB_DIST names one" $packaged_manifest --embedded-web --patch-core $packaged_core
  }

  if (staged-here $root) != $staged_before {
    fail $"the test changed the web app staged in ($root)/server/web-dist"
  }
  pass "the test leaves the web app staged in this checkout as it was"
}

def main [] {
  let root = $env.FILE_PWD | path join .. | path expand --no-symlink
  let repository = $root | path join .. .. | path expand --no-symlink
  # The physical path: build.rs reports canonical folders, and the test compares them with folders in here.
  let scratch = mktemp --directory --tmpdir | path expand
  try { run-tests $scratch $root $repository } finally { rm -rf $scratch }
}
