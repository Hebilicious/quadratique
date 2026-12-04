#!/usr/bin/env nu
# Builds the release binary of quadratique with the web app inside it, and prints the binary's path.

def main [
  dist: string    # the web app folder, which `moon run quadratique-web:build` makes
  target: string  # the cargo target folder
] {
  let root = $env.FILE_PWD | path dirname
  if ($dist | path join index.html | path expand | path type) != "file" {
    print --stderr $"build.nu: ($dist) has no index.html; run `moon run quadratique-web:build`"
    exit 1
  }
  let web_app = $dist | path expand --no-symlink

  with-env {QUADRATIQUE_WEB_DIST: $web_app} {
    (^cargo build --quiet --release -p quadratique --features embedded-web
      --manifest-path ($root | path join Cargo.toml) --target-dir $target)
  }
  # The path as the caller gave the target folder, which callers capture with `$(nu build.nu ...)`.
  print $"($target)/release/quadratique"
}
