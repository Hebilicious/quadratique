#!/usr/bin/env nu
# Publishes version 0.0.0 of each npm package it is given, holding only a README, so that the
# package exists and can get a trusted publisher on npmjs.com. Run it once per new package, logged
# in to npm (`npm login`). The release workflow publishes every later version.
#
# usage: nu reserve.nu <package>...    for example: nu reserve.nu @quadratique/linux-x64

def reserve [work: path, packages: list<string>] {
  for name in $packages {
    let folder = $work | path join ($name | str replace --all --regex '[/@]' '_')
    mkdir $folder
    let manifest = {
      name: $name
      version: "0.0.0"
      description: "Reserves the name. Install the package quadratique."
      license: "MIT"
      repository: { type: "git", url: "git+https://github.com/Hebilicious/quadratique.git" }
    }
    ($manifest | to json --indent 2) + "\n" | save ($folder | path join package.json)
    $"# ($name)\n\nThis version only reserves the name. Install the package [`quadratique`]\(https://www.npmjs.com/package/quadratique\).\n"
    | save ($folder | path join README.md)
    do {
      cd $folder
      ^npm publish --access public --ignore-scripts
    }
    print $"Published ($name) 0.0.0. Now add its trusted publisher: https://www.npmjs.com/package/($name)/access"
  }
}

# packages: the npm packages to reserve, for example @quadratique/linux-x64.
def main [...packages: string] {
  if ($packages | is-empty) {
    print --stderr "usage: nu reserve.nu <package>..."
    exit 2
  }
  let repository = $env.FILE_PWD | path join .. .. .. | path expand --no-symlink
  mkdir ($repository | path join .tmp)
  let work = mktemp --directory --tmpdir-path ($repository | path join .tmp) npm-reserve.XXXXXX
  try { reserve $work $packages } finally { rm -rf $work }
}
