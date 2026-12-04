#!/usr/bin/env nu
# Packs the npm packages with a stand-in binary for this machine's platform, installs them into a
# throwaway project from the tarballs only, and checks that the launcher runs the binary with its
# arguments, its exit status and its standard streams.

def fail [message: string] {
  print --stderr $"FAIL: ($message)"
  exit 1
}

# A tarball's entries, each as its mode and its path, sorted.
def listing [tarball: path]: nothing -> list<string> {
  ^tar -tzvf $tarball
  | lines
  | each {|line| $line | split row --regex '\s+' | $"($in | first) ($in | last)" }
  | sort
}

# What a run printed, without the trailing newlines that a shell's $(...) drops.
def output [text: string]: nothing -> string {
  $text | str replace --regex '\n+$' ''
}

def run-test [here: path, work: path] {
  let machine = uname
  let platform = $"($machine.kernel-name)-($machine.machine)"
  let target = match $platform {
    "Linux-x86_64" => "x86_64-unknown-linux-gnu"
    "Linux-aarch64" => "aarch64-unknown-linux-gnu"
    "Darwin-arm64" => "aarch64-apple-darwin"
    _ => {
      print $"npm ships no binary for ($platform): nothing to test."
      exit 0
    }
  }
  let version = output (^node -p 'require(process.argv[1]).version' ($here | path join quadratique package.json))

  # release-please sets the version of the crates and of the npm packages together.
  let crates = (
    open --raw ($here | path join .. Cargo.toml)
    | lines
    | parse --regex '^version = "(?<version>.*)"$'
    | get version
    | str join "\n"
  )
  if $version != $crates {
    fail $"quadratique/package.json is at ($version), the crates at ($crates)"
  }

  # The stand-in prints its arguments and a line on standard error, and exits with status 3.
  let stand_in = $work | path join quadratique
  [
    "#!/bin/sh"
    'echo "args: $*"'
    'echo "to stderr" >&2'
    "exit 3"
    ""
  ] | str join "\n" | save $stand_in
  ^chmod 755 $stand_in

  let packed = $work | path join packed
  let pack = ^node ($here | path join pack.mjs) --version $version --out $packed $"($target)=($stand_in)" | complete
  if $pack.exit_code != 0 { fail $"pack.mjs could not pack the packages: ($pack.stderr)" }

  if (open ($packed | path join packages.json) | length) != 2 {
    fail "packages.json does not list the platform package and quadratique"
  }

  # Each tarball holds exactly the files that it should, and the binary keeps its executable bit.
  let platform_tarballs = glob $"($packed)/quadratique-*-($version).tgz"
  if ($platform_tarballs | length) != 1 {
    fail $"($packed) holds ($platform_tarballs | length) platform tarballs of ($version), not 1"
  }
  let platform_tarball = $platform_tarballs | first
  let wanted_platform = [
    "-rw-r--r-- package/LICENSE" "-rw-r--r-- package/README.md" "-rw-r--r-- package/package.json"
    "-rwxr-xr-x package/bin/quadratique"
  ]
  if (listing $platform_tarball) != $wanted_platform {
    fail $"the platform tarball holds: (listing $platform_tarball | str join ' ')"
  }
  let quadratique_tarball = $packed | path join $"quadratique-($version).tgz"
  let wanted_quadratique = [
    "-rw-r--r-- package/LICENSE" "-rw-r--r-- package/README.md" "-rw-r--r-- package/package.json"
    "-rwxr-xr-x package/bin/quadratique.js"
  ]
  if (listing $quadratique_tarball) != $wanted_quadratique {
    fail $"the quadratique tarball holds: (listing $quadratique_tarball | str join ' ')"
  }

  # Installs from the tarballs only: the platform package by its file, then quadratique, whose
  # optional dependency is then already satisfied, with no registry.
  let project = $work | path join project
  mkdir $project
  cd $project
  '{"name":"npm-test","private":true}' + "\n" | save package.json
  let install = ^npm install --offline --no-audit --no-fund --ignore-scripts $platform_tarball $quadratique_tarball | complete
  if $install.exit_code != 0 { fail "npm could not install the tarballs" }

  let run = ^./node_modules/.bin/quadratique one "two words" | complete
  if $run.exit_code != 3 { fail $"the launcher exited with ($run.exit_code), not the binary's 3" }
  if (output $run.stdout) != "args: one two words" { fail $"standard output was: (output $run.stdout)" }
  if (output $run.stderr) != "to stderr" { fail $"standard error was: (output $run.stderr)" }

  # Without the platform package, the launcher says what to do.
  rm -rf node_modules/@quadratique
  let run = ^./node_modules/.bin/quadratique | complete
  if $run.exit_code != 1 { fail $"with no platform package the launcher exited with ($run.exit_code), not 1" }
  if not ($run.stderr | str contains "is not installed") {
    fail $"with no platform package the launcher said: (output $run.stderr)"
  }

  print $"ok: the npm packages install from their tarballs and run the binary of ($target)"
}

def main [] {
  let here = $env.FILE_PWD
  let repository = $here | path join .. .. .. | path expand --no-symlink
  mkdir ($repository | path join .tmp)
  let work = mktemp --directory --tmpdir-path ($repository | path join .tmp) npm-test.XXXXXX
  try { run-test $here $work } finally { rm -rf $work }
}
