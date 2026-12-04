#!/usr/bin/env nu
# Makes the release archive quadratique-<version>-<target>.tar.gz with its .sha256 file, and prints the archive's path.

def main [
  binary: string   # the quadratique binary, which build.nu makes
  version: string
  target: string   # the target triple
  output: string   # the output folder
] {
  let here = $env.FILE_PWD
  let repository = $here | path join ../../.. | path expand
  let name = $"quadratique-($version)-($target)"
  let stage = mktemp --directory

  # Nushell has no trap: remove the staging folder on failure, then exit as the failed step did.
  try {
    stage_files $here $repository $binary ($stage | path join $name)
    mkdir $output
    # Sorted names and a numeric root owner, so that the archive does not depend on the machine that makes it.
    (^tar -C $stage --sort=name --owner=0 --group=0 --numeric-owner
      -czf $"($output)/($name).tar.gz" $name)
    do {
      cd $output
      ^sha256sum $"($name).tar.gz" out> $"($name).tar.gz.sha256"
    }
  } catch {|error|
    rm --recursive --force $stage
    print --stderr $error.rendered
    exit ($error.exit_code? | default 1)
  }
  rm --recursive --force $stage
  print $"($output)/($name).tar.gz"
}

# The archive holds one folder: the binary alone in bin/, install.sh, the README and the license.
def stage_files [here: string, repository: string, binary: string, folder: string] {
  mkdir ($folder | path join bin)
  cp $binary ($folder | path join bin quadratique)
  cp ($here | path join install.sh) $folder
  cp ($here | path join .. README.md) ($folder | path join README.md)
  cp ($repository | path join LICENSE) ($folder | path join LICENSE)
  ^chmod 755 ($folder | path join bin quadratique) ($folder | path join install.sh)
  ^chmod 644 ($folder | path join README.md) ($folder | path join LICENSE)
}
