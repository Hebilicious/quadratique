#!/usr/bin/env nu

const here = path self .
let root = ($here | path join ../.. | path expand)

def assert-eq [got: any, wanted: any, label: string] {
  if $got == $wanted {
    print $"ok: ($label)"
  } else {
    error make { msg: $"FAIL: ($label) \(got ($got | to nuon), wanted ($wanted | to nuon)\)" }
  }
}

cd $root
let current = (open package.json | get version)
let checked = (^kazix versions check | from json)
assert-eq $checked.versions.quadratique $current "kazix versions check matches package.json"

let tmp = ($root | path join .tmp)
mkdir $tmp
let work = (mktemp --directory --tmpdir-path $tmp kazix-test.XXXXXX)

try {
  ^git clone --quiet --shared --no-hardlinks $root $work
  cp ($root | path join kazix.pkl) ($work | path join kazix.pkl)
  cd $work
  ^git remote set-url origin https://github.com/Hebilicious/quadratique.git
  ^git config user.name "Kazix Test"
  ^git config user.email "kazix-test@example.com"
  ^git add kazix.pkl
  if (^git diff --cached --quiet | complete).exit_code != 0 {
    ^git commit --quiet -m "chore: test kazix.pkl"
  }

  mut plan = (^kazix release plan | from json)
  if not $plan.hasRelease {
    "test\n" | save --append apps/quadratique/README.md
    ^git add apps/quadratique/README.md
    ^git commit --quiet -m "fix: synthetic change for release test"
    $plan = (^kazix release plan | from json)
  }

  assert-eq $plan.hasRelease true "kazix release plan finds a release"
  assert-eq ($plan.packages | length) 1 "kazix plans a single package release"
  assert-eq ($plan.publications | length) 1 "kazix plans a single publication"
  let pkg = ($plan.packages | first)
  let next = $pkg.nextVersion
  assert-eq $pkg.tag $"v($next)" "kazix release tag is v<version>"
  assert-eq ($plan.publications | first | get policy) "draft" "kazix release publishes as a draft"

  let pr_dry = (^kazix ci release-pr --dry-run | from json)
  assert-eq $pr_dry.hasPending true "kazix ci release-pr dry-run detects pending release"
  assert-eq $pr_dry.branch "kazix-release/main" "kazix ci release-pr targets kazix-release/main"
  assert-eq $pr_dry.bumpedPackages ["quadratique"] "kazix ci release-pr bumps only quadratique"

  ^kazix release accept | ignore

  let after_check = (^kazix versions check | from json)
  assert-eq $after_check.versions.quadratique $next "kazix versions check passes after accept"

  for manifest in [
    "package.json"
    "apps/quadratique/web/package.json"
    "apps/quadratique/catalog/package.json"
    "apps/quadratique/npm/quadratique/package.json"
  ] {
    assert-eq (open $manifest | get version) $next $"($manifest) bumped to ($next)"
  }

  let npm_opt = (open apps/quadratique/npm/quadratique/package.json | get optionalDependencies)
  for dep in ["@quadratique/darwin-arm64" "@quadratique/linux-arm64" "@quadratique/linux-x64"] {
    assert-eq ($npm_opt | get $dep) $next $"npm optionalDependencies ($dep) bumped to ($next)"
  }

  let meta = (^cargo metadata --no-deps --locked --offline --format-version 1 --manifest-path apps/quadratique/Cargo.toml | from json)
  for crate in ["quadratique-core" "quadratique-server" "quadratique"] {
    let found = ($meta.packages | where name == $crate | first | get version)
    assert-eq $found $next $"crate ($crate) bumped to ($next) with valid Cargo.lock"
  }
  for pair in [["quadratique-server" "quadratique-core"] ["quadratique" "quadratique-server"]] {
    let req = ($meta.packages | where name == $pair.0 | first | get dependencies | where name == $pair.1 | first | get req)
    assert-eq $req $"^($next)" $"($pair.0) requires ($pair.1) ^($next)"
  }

  let changelog = (open --raw CHANGELOG.md)
  assert-eq ($changelog | str contains $"## [($next)]") true $"CHANGELOG.md contains ## [($next)]"
} finally {
  cd $root
  rm -rf $work
}
