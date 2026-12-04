#!/usr/bin/env nu
# Install on a temporary home: the binary serves the web app with no source tree, a release archive installs with no
# Rust toolchain over a running older build, and the readiness check of an earlier upgrader passes against the new
# binary. install.sh ships in the release archive and users run it with `sh`, so the test runs it with `sh` too.

def main [] {
  let here = $env.FILE_PWD
  let scratch = mktemp --directory
  if ($scratch =~ '\s') {
    print --stderr $"the temporary folder ($scratch) has a space"
    rm --recursive --force $scratch
    exit 1
  }
  let home = $scratch | path join home
  let bin_home = $home | path join "my bin"
  # The server's socket is in the data folder, and its path may be at most 103 bytes on macOS: the data folder is short.
  let data_parent = mktemp --directory --tmpdir-path /tmp qinstall.XXXXXX
  let t = {
    here: $here
    root: ($here | path dirname)
    scratch: $scratch
    home: $home
    bin_home: $bin_home
    quadratique: ($bin_home | path join quadratique)
    data_parent: $data_parent
    data: ($data_parent | path join home)
  }

  # Nushell has no trap: `fail` cleans up before it exits, and any other error cleans up here. A SIGTERM skips the
  # clean-up; Ctrl-C reaches the catch.
  try {
    run_tests $t
  } catch {|error|
    cleanup $t
    print --stderr $error.rendered
    exit ($error.exit_code? | default 1)
  }
  cleanup $t
}

def cleanup [t: record] {
  for binary in [$t.quadratique ($t.scratch | path join quadratique-new) ($t.scratch | path join quadratique-old)] {
    if (is_executable $binary) {
      try { on_machine $t $binary server stop o+e> /dev/null }
    }
  }
  # The servers that the test started in the foreground, as background jobs.
  for pid in (job list | get pids | flatten) {
    try { kill --force $pid o+e> /dev/null }
  }
  rm --recursive --force $t.scratch $t.data_parent
}

def show_file [file: string] {
  print --stderr $"--- ($file)"
  if ($file | path exists) { print --stderr --no-newline (read_text $file) } else { print --stderr "(none)" }
}

def fail [t: record, message: string] {
  print --stderr $"FAIL: ($message)"
  show_file ($t.data | path join server.log)
  show_file ($t.scratch | path join install.log)
  show_file ($t.scratch | path join serve.log)
  cleanup $t
  exit 1
}

def pass [message: string] {
  print $"ok: ($message)"
}

def is_executable [file: string]: nothing -> bool {
  ($file | path exists) and ((do --ignore-errors { ^test -x $file } | complete).exit_code == 0)
}

# Whether a closure runs to its end without an error, such as a command that exits with a status other than 0.
def succeeds [action: closure]: nothing -> bool {
  try { do $action; true } catch { false }
}

def same_file [a: string, b: string]: nothing -> bool {
  (open --raw $a | into binary) == (open --raw $b | into binary)
}

def read_text [file: string]: nothing -> string {
  open --raw $file | decode utf-8
}

def last_lines [file: string, count: int]: nothing -> string {
  if ($file | path exists) { read_text $file | lines | last $count | str join "\n" } else { "" }
}

# Runs a command as on a fresh machine of the test: an empty environment but PATH, and the temporary home.
def --wrapped on_machine [t: record, ...command: string] {
  (^env -i $"PATH=($env.PATH | str join (char esep))" $"HOME=($t.home)" USER=tester $"XDG_BIN_HOME=($t.bin_home)"
    $"QUADRATIQUE_HOME=($t.data)" $"XDG_RUNTIME_DIR=($t.home)/run" ...$command)
}

# Starts `<binary> server start --foreground <arguments>` as a background job, and returns the server's process ID.
# `env` replaces itself with the binary, so the job's process is the server itself.
def --wrapped start_foreground [t: record, binary: string, ...arguments: string] {
  let log = $t.scratch | path join serve.log
  let job = job spawn {
    try { "" | on_machine $t $binary server start --foreground ...$arguments o+e>> $log }
  }
  let deadline = (date now) + 120sec
  loop {
    let pids = job list | where id == $job | get pids | flatten
    if ($pids | is-not-empty) { return ($pids | first) }
    if (date now) > $deadline { fail $t "the foreground server did not start within the hang guard" }
    sleep 10ms
  }
}

# The fields that the readiness check of an earlier install and upgrade reads (record 0004, §6): the server answers
# for its home, of this build, and names its own process.
def owner [t: record, binary: string] {
  let status = try { on_machine $t $binary server status | from json } catch { return null }
  if ($status.running? == true) and ($status.sameInterface? == true) { $status.pid } else { null }
}

# A process that exited and waits to be reaped (Z) counts as gone.
def alive [pid: int]: nothing -> bool {
  let state = try { ^ps -o stat= -p $pid | str trim } catch { return false }
  not ($state starts-with "Z")
}

def await_owner [t: record, pid: int, binary: string] {
  let deadline = (date now) + 120sec
  while (owner $t $binary) != $pid {
    if not (alive $pid) {
      fail $t $"the process ($pid) exited before it answered: (last_lines ($t.scratch | path join serve.log) 3)"
    }
    if (date now) > $deadline { fail $t $"the process ($pid) did not answer for the home within the hang guard" }
    sleep 50ms
  }
}

def await_exit [t: record, pid: int] {
  let deadline = (date now) + 120sec
  while (alive $pid) {
    if (date now) > $deadline { fail $t $"the process ($pid) did not exit within the hang guard" }
    sleep 50ms
  }
}

# Saves the index page of the web app of the server that runs.
def save_page [t: record, file: string] {
  let url = on_machine $t $t.quadratique server status | from json | get web
  if not (succeeds { ^curl -fsS $url out> $file }) { fail $t $"the installed binary does not serve ($url)" }
}

def title_of [t: record, binary: string, issue: string] {
  on_machine $t $binary show --issue $issue --json | from json | get issue.title
}

def build [t: record, label: string] {
  let dist = $t.scratch | path join dist
  cp --recursive ($t.root | path join web dist) $dist
  $"<!-- build ($label) -->\n" | save --append ($dist | path join index.html)
  let binary = with-env {QUADRATIQUE_WEB_DIST: /nonexistent} {
    ^$nu.current-exe ($t.here | path join build.nu) $dist ($t.root | path join target install-test) | str trim
  }
  ^cp $binary ($t.scratch | path join $"quadratique-($label)")
  cp ($dist | path join index.html) ($t.scratch | path join $"index-($label).html")
  rm --recursive $dist
}

# Every file under the home, except the installed binary's folder.
def outside_the_install [t: record]: nothing -> string {
  do {
    cd $t.home
    with-env {LC_ALL: C} { ^find . -path "./my bin" -prune -o -print | ^sort }
  }
}

def checksum [file: string]: nothing -> string {
  try { ^cksum $file err> /dev/null } catch { "none" }
}

def run_tests [t: record] {
  let here = $t.here
  let root = $t.root
  let scratch = $t.scratch
  let home = $t.home
  let bin_home = $t.bin_home
  let quadratique = $t.quadratique
  let install_log = $scratch | path join install.log
  let serve_log = $scratch | path join serve.log
  mkdir $home

  mkdir ($scratch | path join fake-cargo)
  let fake_cargo = $scratch | path join fake-cargo cargo
  let cargo_called = $scratch | path join cargo-called
  $"#!/bin/sh\ntouch \"($cargo_called)\"\n" | save $fake_cargo
  ^chmod +x $fake_cargo
  let built_without_web_app = with-env {PATH: ($env.PATH | prepend ($scratch | path join fake-cargo))} {
    succeeds {
      (^$nu.current-exe ($here | path join build.nu) ($scratch | path join no-web-app) ($scratch | path join target)
        o+e> /dev/null)
    }
  }
  if $built_without_web_app { fail $t "build.nu succeeds without a web app folder" }
  if ($cargo_called | path exists) { fail $t "build.nu calls cargo without a web app folder" }
  pass "build.nu fails before cargo when the web app folder is missing"

  print "building two release binaries from marked copies of web/dist, which are deleted before the binaries run"
  let install_build = $root | path join target release quadratique
  let install_build_before = checksum $install_build
  build $t old
  build $t new
  if (checksum $install_build) != $install_build_before {
    fail $t $"the test's build changed ($install_build), which the install copies"
  }
  pass "the test builds into its own target folder, and an inherited QUADRATIQUE_WEB_DIST does not choose the web app"

  # The release archives are made on Linux with GNU tar and sha256sum (QUA-36 brings them elsewhere).
  let gnu_tar = try { ^tar --version err> /dev/null | str contains "GNU tar" } catch { false }
  let release = if $gnu_tar and (which sha256sum | is-not-empty) {
    let target = ^rustc -vV | lines | where $it starts-with "host: " | first | str replace "host: " ""
    let folder = $"quadratique-9.8.7-($target)"
    let release_folder = $scratch | path join release
    let archive = (^$nu.current-exe ($here | path join package.nu) ($scratch | path join quadratique-new) 9.8.7 $target
      $release_folder | str trim)
    if $archive != $"($release_folder)/($folder).tar.gz" { fail $t $"package.nu names its archive ($archive)" }
    let checked = succeeds { do { cd $release_folder; ^sha256sum -c --quiet $"($folder).tar.gz.sha256" } }
    if not $checked { fail $t "the archive does not match its SHA-256 file" }
    let listing = ^tar -tzf $archive | lines
    let expected = [$"($folder)/" $"($folder)/LICENSE" $"($folder)/README.md" $"($folder)/bin/" $"($folder)/bin/quadratique" $"($folder)/install.sh"]
    if ((with-env {LC_ALL: C} { $listing | str join "\n" | ^sort } | lines) != $expected) {
      fail $t $"the archive holds ($listing | str join ' ')"
    }
    mkdir ($scratch | path join download)
    ^tar -xzf $archive -C ($scratch | path join download)
    let release = $scratch | path join download $folder
    let packaged = $release | path join bin quadratique
    if not ((same_file $packaged ($scratch | path join quadratique-new)) and (is_executable $packaged)) {
      fail $t "the archive's quadratique is not the packaged binary, or is not executable"
    }
    pass "package.nu makes one archive named for the version and the target, with its SHA-256 file, the binary alone in bin/ and install.sh"
    $release
  } else {
    let release = $scratch | path join unpacked
    mkdir ($release | path join bin)
    ^cp ($scratch | path join quadratique-new) ($release | path join bin quadratique)
    cp ($here | path join install.sh) ($release | path join install.sh)
    print "skipped: package.nu needs GNU tar and sha256sum (QUA-36); the install below uses the binary as an archive holds it"
    $release
  }

  cd $scratch
  let before_install = outside_the_install $t
  mkdir $quadratique
  if (succeeds { on_machine $t sh ($here | path join install.sh) ($scratch | path join quadratique-old) out> /dev/null err> ($scratch | path join folder.log) }) {
    fail $t $"install.sh succeeds when ($quadratique) is a folder"
  }
  if (ls --all $quadratique | is-not-empty) { fail $t $"install.sh wrote into the folder ($quadratique)" }
  if (^find $bin_home -name '.quadratique*' | is-not-empty) { fail $t "install.sh left a staged file" }
  ^rmdir $quadratique
  pass "install.sh refuses a destination that is a folder, before it writes anything"

  let victim = $scratch | path join victim
  "an unrelated file\n" | save $victim
  ^ln -s $victim $"($quadratique).new"
  if not (succeeds { on_machine $t sh ($here | path join install.sh) ($scratch | path join quadratique-old) out> /dev/null err>> $install_log }) {
    fail $t $"install.sh fails: (last_lines $install_log 5)"
  }
  if not (((read_text $victim | str trim --right --char "\n") == "an unrelated file") and not (is_executable $victim)) {
    fail $t "install.sh wrote through a link at a staging name"
  }
  rm $"($quadratique).new"
  pass "install.sh never writes through a file that already has a staging name"

  let relative_home = $scratch | path join relative-home
  mkdir $relative_home
  let relative_installed = succeeds {
    do {
      cd $relative_home
      (^env -i $"PATH=($env.PATH | str join (char esep))" $"HOME=($relative_home)" XDG_BIN_HOME=bin
        sh ($here | path join install.sh) ($scratch | path join quadratique-old) o+e> /dev/null)
    }
  }
  if not $relative_installed { fail $t "install.sh fails with a relative XDG_BIN_HOME" }
  if not ((is_executable ($relative_home | path join .local bin quadratique)) and not ($relative_home | path join bin | path exists)) {
    fail $t "install.sh used a relative XDG_BIN_HOME, which the XDG specification says to ignore"
  }
  pass "install.sh ignores a relative XDG_BIN_HOME and installs in ~/.local/bin"

  let locked_home = $scratch | path join locked-home
  let locked_log = $scratch | path join locked.log
  mkdir ($locked_home | path join bin)
  ^chmod 555 ($locked_home | path join bin)
  let locked_installed = succeeds {
    (^env -i $"PATH=($env.PATH | str join (char esep))" $"HOME=($locked_home)" $"XDG_BIN_HOME=($locked_home)/bin"
      sh ($here | path join install.sh) ($scratch | path join quadratique-old) out> /dev/null err> $locked_log)
  }
  if $locked_installed { fail $t "install.sh succeeds in a folder it cannot write" }
  ^chmod 755 ($locked_home | path join bin)
  if not (says_one_line $locked_log $"install.sh: cannot write in ($locked_home)/bin") {
    fail $t $"install.sh does not say in its own words what it could not do: (read_text $locked_log)"
  }
  let missing_log = $scratch | path join missing.log
  let installed_without_binary = succeeds {
    (^env -i $"PATH=($env.PATH | str join (char esep))" $"HOME=($locked_home)"
      sh ($here | path join install.sh) ($scratch | path join no-such-binary) out> /dev/null err> $missing_log)
  }
  if $installed_without_binary { fail $t "install.sh succeeds without a binary" }
  if not (says_one_line $missing_log $"install.sh: ($scratch)/no-such-binary is not a file") {
    fail $t $"install.sh does not say in its own words that the binary is missing: (read_text $missing_log)"
  }
  pass "install.sh says in its own words what it could not do, and what to do"
  if not ((is_executable $quadratique) and (same_file $quadratique ($scratch | path join quadratique-old))) {
    fail $t $"install.sh did not copy the binary to ($quadratique)"
  }
  if (outside_the_install $t) != $before_install {
    fail $t $"install.sh wrote outside ($bin_home): (outside_the_install $t)"
  }
  if (owner $t $quadratique) != null { fail $t "install.sh started a server" }
  pass "install.sh copies the binary to a folder with a space in its path, writes nothing else and starts nothing"

  if not (succeeds { on_machine $t $quadratique server start --ui 0 out> /dev/null err>> $serve_log }) {
    fail $t $"server start --ui 0 fails: (last_lines $serve_log 3)"
  }
  save_page $t ($scratch | path join page.html)
  if not (same_file ($scratch | path join page.html) ($scratch | path join index-old.html)) {
    fail $t "the page is not the index.html built into the binary"
  }
  pass "the installed binary serves the web app's index page, with the folder it was built from deleted"

  on_machine $t $quadratique server stop out> /dev/null
  let supervised = start_foreground $t $quadratique
  await_owner $t $supervised $quadratique
  pass "server start --foreground with no server running serves the home as its own main process, and server status says running, sameInterface and its pid"

  on_machine $t $quadratique project create --key KEEP --name Kept out> /dev/null
  on_machine $t $quadratique create --project KEEP --title "Before the upgrade" --acceptance "It is kept." out> /dev/null
  rm --force $cargo_called
  let over_log = $scratch | path join over.log
  let installed_over = succeeds {
    (on_machine $t env $"PATH=($scratch)/fake-cargo:/usr/bin:/bin" sh ($release | path join install.sh)
      ($release | path join bin quadratique) out> $over_log err>> $install_log)
  }
  if not $installed_over { fail $t "the release's install.sh fails over a running server" }
  if not (read_text $over_log | str contains "keeps running the earlier build until `quadratique server stop`") {
    fail $t $"install.sh does not say that the running server keeps the earlier build: (read_text $over_log)"
  }
  if ($cargo_called | path exists) { fail $t "the install from the release called cargo" }
  if not (same_file $quadratique ($scratch | path join quadratique-new)) {
    fail $t $"the release's install.sh did not replace ($quadratique)"
  }
  if (owner $t $quadratique) != $supervised { fail $t "the install changed the server that runs" }
  pass "an install from a release, with no Rust toolchain on PATH, replaces the binary, leaves the running server alone and says that it keeps the earlier build until server stop"

  let refused_log = $scratch | path join refused.log
  if (succeeds { "" | on_machine $t $quadratique server start --foreground --ui 0 o+e> $refused_log }) {
    fail $t "server start --foreground of the new binary succeeds while the old build's server runs"
  }
  let refusal = try { last_lines $refused_log 1 | from json | get _tag } catch { null }
  if $refusal != "AlreadyRunning" {
    fail $t $"server start --foreground does not refuse with AlreadyRunning: (read_text $refused_log)"
  }
  if (owner $t $quadratique) != $supervised { fail $t "the refused foreground start changed the server that runs" }
  pass "server start --foreground of the new binary refuses with AlreadyRunning while the old build's server runs, and leaves that server running"

  # As the README's unit command does: stop the server that runs, then the supervisor starts its own.
  on_machine $t $quadratique server stop out> /dev/null
  await_exit $t $supervised
  let restarted = start_foreground $t $quadratique --ui 0
  await_owner $t $restarted $quadratique
  save_page $t ($scratch | path join page.html)
  if not (same_file ($scratch | path join page.html) ($scratch | path join index-new.html)) {
    fail $t "the new build's server does not serve the new build's page"
  }
  if (title_of $t $quadratique KEEP-1) != "Before the upgrade" { fail $t "KEEP-1 is not in the store after the restart" }
  pass "after server stop, server start --foreground of the new binary serves the same store as its own main process, with the new build's page"

  on_machine $t $quadratique server stop out> /dev/null
  await_exit $t $restarted
  let show_log = $scratch | path join show.log
  let code = try { on_machine $t $quadratique show --issue KEEP-1 out> /dev/null err> $show_log; 0 } catch {|error| $error.exit_code? | default 1 }
  if $code != 4 { fail $t $"show with no server exits with ($code), not 4: (read_text $show_log)" }
  if (owner $t $quadratique) != null { fail $t "a command started a server" }
  if not (succeeds { on_machine $t $quadratique server start out> /dev/null err>> $serve_log }) {
    fail $t $"server start fails: (last_lines $serve_log 3)"
  }
  if (title_of $t $quadratique KEEP-1) != "Before the upgrade" { fail $t "KEEP-1 is gone after the stop" }
  on_machine $t $quadratique server stop out> /dev/null
  pass "once the foreground server stops, a command starts none, and server start starts the new build on the same store"
}

# Whether a log holds one line, which starts with the message.
def says_one_line [log: string, message: string]: nothing -> bool {
  let lines = read_text $log | lines
  ($lines | length) == 1 and ($lines | first | str starts-with $message)
}
