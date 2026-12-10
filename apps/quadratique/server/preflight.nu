#!/usr/bin/env nu
# Checks, before `cargo publish`, that all crates carry what they read at build time: the staged web app, the
# catalog JSON, the skill files and the licence. Run from anywhere; it reads the folder above this script.

# The bytes of a file, or null when it cannot be read (missing, a dangling link, a folder).
def read-bytes [file: path]: nothing -> any {
  try { open --raw $file | into binary } catch { null }
}

# A crate's copy of a repository file is a link to it; cargo package copies the content it points to. A checkout
# without symlink support writes the link as a plain file that holds the path instead.
# Returns the problem with the copy, or null when it has the same content as the original.
def same-content [copy: path, original: path]: nothing -> any {
  let is_link = ($copy | path type) == "symlink"
  if not ($copy | path exists) and not $is_link {
    return $"($copy) is missing; it must be a link to ($original)"
  }

  let content = read-bytes $copy
  if $content != null and $content == (read-bytes $original) {
    return null
  }

  let text = if $is_link or $content == null { "" } else { try { $content | decode utf-8 } catch { "" } }
  let newlines = ($text | split row "\n" | length) - 1
  let holds_a_path = $newlines <= 1 and ($text | lines | any { str starts-with "../" })
  if $holds_a_path {
    $"($copy) is a plain file that holds a path, not a link: this checkout has no symbolic links \(git config core.symlinks is false\). Check the repository out again with symbolic links."
  } else {
    $"($copy) is not the same as ($original)"
  }
}

# Returns the problem with the staged web app, or null when it is the current build.
def staged-web-app [root: path]: nothing -> any {
  let staged = $root | path join server web-dist
  let built = $root | path join web dist
  if not ($built | path join index.html | path exists) {
    $"($built) has no index.html: run moon run quadratique-web:build"
  } else if not ($staged | path join index.html | path exists) {
    $"($staged) has no index.html: run moon run quadratique-server:stage-web"
  } else if (^diff -r $staged $built | complete).exit_code != 0 {
    $"($staged) is not the web app in ($built): run moon run quadratique-server:stage-web again"
  } else {
    null
  }
}

# root: the folder apps/quadratique; by default the folder above this script.
def main [root?: path] {
  let root = $root | default ($env.FILE_PWD | path join ..) | path expand --no-symlink
  let repository = $root | path join .. .. | path expand --no-symlink

  let problems = [
    (same-content ($root | path join core src app quadratique.acidcat.json) ($root | path join catalog quadratique.acidcat.json))
    (same-content ($root | path join cli src skill SKILL.md) ($root | path join skill quadratique SKILL.md))
    (same-content ($root | path join core LICENSE) ($repository | path join LICENSE))
    (same-content ($root | path join server LICENSE) ($repository | path join LICENSE))
    (same-content ($root | path join cli LICENSE) ($repository | path join LICENSE))
    (staged-web-app $root)
  ] | compact

  if ($problems | is-not-empty) {
    for problem in $problems { print --stderr $"preflight: ($problem)" }
    print --stderr $"preflight: ($problems | length) problem\(s\); nothing is ready to publish."
    exit 1
  }
  print "preflight: all crates carry the web app, the catalog JSON, the skill files and the licence."
}
