#!/usr/bin/env nu
# Runs the release workflow's own step scripts against a fake `gh` (./gh), a fake crates.io index (./curl), a fake
# `cargo` (./cargo) and a folder of artifacts, case by case.
# Needs nu, bash, python3, git and uv. Run: nu .github/release-tests/steps.nu
# WORKFLOW names another workflow file to test (default: .github/workflows/release.yml).

const here = path self .
const CHECK = "Check that the four files are there and that each archive matches its SHA-256 file"
const ATTACH = "Attach the files, check the release, and publish it"
const NAME = "Name the release to finish"
const CRATES = "Name the crates that crates.io lacks"
const VERSIONS = "Check that all three crates have the release's version"
const PACKAGES = "Package the crates that crates.io lacks and check them against the built ones"
const PUBLISH = "Publish the checked packages"
const TAGCHECK = "Check that the tag points at this commit"
const RECORD = "Record the SHA-256 of each package"
const MERGE = "1111111111111111111111111111111111111111"
const LATER = "2222222222222222222222222222222222222222"
const OTHER = "3333333333333333333333333333333333333333"
const FOUR = [
  quadratique-0.1.0-aarch64-unknown-linux-gnu.tar.gz
  quadratique-0.1.0-aarch64-unknown-linux-gnu.tar.gz.sha256
  quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz
  quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz.sha256
]

# Counts a case and prints `ok: <message>`, or `FAIL: <message>` with what came and what was wanted.
def --env check [got: any, wanted: any, message: string] {
  if $got == $wanted {
    print $"ok: ($message)"
  } else {
    print $"FAIL: ($message) \(got ($got | to nuon), wanted ($wanted | to nuon)\)"
    $env.FAILURES += 1
  }
}

# Runs one step of the workflow as GitHub would: its `run` script with `bash -e`, in its working directory, with its
# `env` taken from the variables of the same name prefixed with STEP_. Returns the script's exit code. Its output is
# dropped; its errors go to the file --errors names (added to it with --append), are dropped with --quiet, or else
# are shown.
def step [job: string, name: string, --errors: path, --append, --quiet]: nothing -> int {
  let found = open $env.WORKFLOW | get jobs | get $job | get steps | where name? == $name | first
  let step_env = $found.env? | default {} | columns | each {|key| {$key: ($env | get -o $"STEP_($key)" | default "")} }
  let result = with-env ($step_env | into record) {
    cd ($found.working-directory? | default ".")
    ^bash -e -c $found.run | complete
  }
  if $errors != null {
    $result.stderr | save --force=(not $append) --append=$append $errors
  } else if not $quiet {
    print --stderr --no-newline $result.stderr
  }
  $result.exit_code
}

def --env fresh [] {
  let case = $env.WORK | path join case
  cd $env.WORK
  rm -rf $case
  mkdir ($case | path join assets) ($case | path join gh assets) ($case | path join apps quadratique)
  cd $case
  for target in [aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu] {
    let archive = $"quadratique-0.1.0-($target).tar.gz"
    $"archive for ($target)\n" | save $"assets/($archive)"
    # The format of `sha256sum`, which the workflow's check reads with `sha256sum -c`.
    $"(open --raw $"assets/($archive)" | hash sha256)  ($archive)\n" | save $"assets/($archive).sha256"
  }
  {
    repo: "Hebilicious/quadratique"
    releases: [{id: 7, tag_name: "v0.1.0", draft: true, target_commitish: $MERGE, assets: []}]
    tags: {v0.1.0: $MERGE}
    manifests: {$MERGE: "0.1.0", $LATER: "0.1.0", $OTHER: "0.0.9"}
    compare: {$"($MERGE)...($LATER)": "ahead", $"($MERGE)...($MERGE)": "identical"}
    workspace: {quadratique-core: "0.1.0", quadratique-server: "0.1.0", quadratique: "0.1.0", requires_core: "^0.1.0", requires: "^0.1.0"}
    crates: {quadratique-core: ["0.0.9"], quadratique-server: ["0.0.9"], quadratique: ["0.0.9"]}
  } | to json | save gh/state.json
  $env.FAKE_GH = $case | path join gh
  $env.STEP_VERSION = "0.1.0"
  $env.STEP_TAG = "v0.1.0"
  $env.STEP_RELEASE = "7"
  $env.STEP_SHA = $MERGE
  $env.STEP_CARGO_REGISTRY_TOKEN = "fake"
  $env.STEP_CHECKSUMS = $"quadratique-core=(built quadratique-core) quadratique-server=(built quadratique-server) quadratique=(built quadratique)"
}

# Changes the fake repository: the closure gets its state and returns the new one.
def edit [change: closure] {
  let state = $env.FAKE_GH | path join state.json
  open $state | do $change | to json | save --force $state
}

def state [] { open ($env.FAKE_GH | path join state.json) }
def draft [] { state | get releases.0.draft }
def attached [] { state | get releases.0.assets.name | sort }

# The lines that the fakes logged, one per call.
def calls [] {
  let file = $env.FAKE_GH | path join calls
  if ($file | path exists) { open --raw $file | lines } else { [] }
}
def changes [] { calls | where $it =~ '-X (DELETE|POST|PATCH)' | length }
def forget_calls [] { "" | save --force ($env.FAKE_GH | path join calls) }

# Uploads the four built files to release 7, as an earlier run would have.
def attach_all [] {
  do {
    cd assets
    for file in (ls | get name | sort) {
      ^gh api -X POST $"https://uploads.github.com/repos/Hebilicious/quadratique/releases/7/assets?name=($file)" -H "Content-Type: application/octet-stream" --input $file | ignore
    }
  }
  forget_calls
}

# What a step wrote to $GITHUB_OUTPUT, as `$(cat output)` reads it: without its last line breaks.
def output [] { open --raw output | str trim --right --char "\n" }
def output_bytes [] { open --raw output | into binary | bytes length }
def errors [] { open --raw err }

# Runs a step with an empty $GITHUB_OUTPUT in ./output and its errors in ./err.
def step_with_output [job: string, name: string]: nothing -> int {
  "" | save --force output
  with-env {GITHUB_OUTPUT: ("output" | path expand)} { step $job $name --errors err }
}
def name_release [] { step_with_output pending $NAME }
def name_crates [] { step_with_output crates $CRATES }

# The SHA-256 of the package that the fake cargo makes of a crate at 0.1.0.
def built [crate: string] { $"($crate) 0.1.0" | hash sha256 }

# crates.io lists the crate at 0.1.0, with the SHA-256 of the built package unless another is given.
def on_crates_io [crate: string, checksum?: string] {
  let checksum = $checksum | default (built $crate)
  edit {
    update crates { update $crate { append "0.1.0" } }
    | upsert cksums {|state| $state.cksums? | default {} | upsert $"($crate)@0.1.0" $checksum }
  }
}

# The publish job's two steps, as GitHub runs them: the second runs only when the first names crates.
def publish_crates []: nothing -> int {
  if (step_with_output crates-publish $PACKAGES) != 0 { return 1 }
  let crates = open --raw output | lines | where $it starts-with "crates=" | each { str substring 7.. } | str join "\n"
  if $crates == "" { return 0 }
  with-env {STEP_CRATES: $crates} { step crates-publish $PUBLISH --errors err --append }
}

def listed [] {
  let crates = state | get crates
  let names = [quadratique-core quadratique-server quadratique] | where {|name| "0.1.0" in ($crates | get -o $name | default []) }
  if ($names | is-empty) { "none" } else { $names | str join " " }
}

# The options of each logged `cargo <command>` call, after the ones every call of the workflow gives, joined by ";".
def cargo_calls [command: string] {
  calls | where $it starts-with $command | each { str replace $"($command) " "" } | str join ";"
}
def publications [] { cargo_calls "cargo publish --locked --no-verify --allow-dirty" }
def packagings [] { cargo_calls "cargo package --no-verify --locked --allow-dirty" }

# The jobs of the workflow, as GitHub reads them.
def jobs [] { open $env.WORKFLOW | get jobs }

# Every job that the job waits for, directly or through another.
def needs [jobs: record, name: string]: nothing -> list<string> {
  let direct = $jobs | get $name | get -o needs | default [] | if ($in | describe) == string { [$in] } else { $in }
  $direct | append ($direct | each {|job| needs $jobs $job } | flatten) | uniq
}

# The text of a job's steps, to look for a word in.
def steps_text [job: record] { $job.steps | to json --raw }

$env.PATH = $env.PATH | prepend $here
# A startup file that bash reads for each step (BASH_ENV) could put other commands before the fakes on PATH.
hide-env --ignore-errors BASH_ENV
$env.GITHUB_REPOSITORY = "Hebilicious/quadratique"
$env.STEP_GH_TOKEN = "fake"
$env.WORKFLOW = $env.WORKFLOW? | default ($here | path join ../workflows/release.yml) | path expand
$env.FAILURES = 0
# Inside the repository, so that the tools pinned in .prototools resolve in every case's folder.
let tmp = $here | path join ../../.tmp | path expand
mkdir $tmp
$env.WORK = mktemp --directory --tmpdir-path $tmp release-tests.XXXXXX

try {
  print "# the publish job's check of the artifacts"
  fresh; check (step publish $CHECK) 0 "the check accepts the four files"
  fresh; rm assets/quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz.sha256; check (step publish $CHECK --quiet) 1 "the check refuses a missing SHA-256 file"
  fresh; "extra\n" | save assets/notes.txt; check (step publish $CHECK --quiet) 1 "the check refuses an unexpected file"
  fresh; "tampered\n" | save --append assets/quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz; check (step publish $CHECK --quiet) 1 "the check refuses an archive that does not match its SHA-256 file"
  fresh; cp assets/quadratique-0.1.0-aarch64-unknown-linux-gnu.tar.gz.sha256 assets/quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz.sha256; check (step publish $CHECK --quiet) 1 "the check refuses a SHA-256 file that names the other archive"
  fresh; check (with-env {STEP_VERSION: "0.2.0"} { step publish $CHECK --quiet }) 1 "the check refuses archives of another version"

  print "# the publish job's attach and publication"
  fresh; check (step publish $ATTACH) 0 "a draft with no files gets the four and is published"
  check [(draft) (attached)] [false $FOUR] "the published release holds the four files"
  fresh; attach_all; edit { update releases.0.draft false }; check (step publish $ATTACH) 0 "a public release with the four matching digests is complete"
  check (changes) 0 "and nothing is changed on it"
  fresh; attach_all; edit { update releases.0.draft false }; "wrong\n" | save --force gh/assets/101; check (step publish $ATTACH --quiet) 1 "a public release with a wrong file fails"
  check (changes) 0 "and nothing is changed on it"
  fresh; attach_all; edit { update releases.0.draft false | update releases.0.assets { drop } }; check (step publish $ATTACH --quiet) 1 "a public release with a missing file fails"
  check (changes) 0 "and nothing is changed on it"
  fresh; edit { insert fail_upload_of "quadratique-0.1.0-x86_64-unknown-linux-gnu.tar.gz" }; check (step publish $ATTACH --quiet) 1 "an attach whose upload fails fails"
  check (draft) true "the release is still a draft after a failed upload"
  forget_calls; check (step publish $ATTACH) 0 "running the attach again succeeds"
  check [(draft) (attached)] [false $FOUR] "the second run leaves the four files and publishes"
  check (calls | where $it =~ '-X POST' | length) 2 "the second run uploads only the file that was missing and its checksum"
  fresh; attach_all; "stale copy\n" | save --force gh/assets/104; edit { update releases.0.assets { append {id: 99, name: "quadratique-0.0.9-x86_64-unknown-linux-gnu.tar.gz"} } }; "old\n" | save gh/assets/99
  check (step publish $ATTACH) 0 "an attach over a stale copy and a foreign file succeeds"
  check [(draft) (attached)] [false $FOUR] "the stale copy is replaced and the foreign file removed"
  fresh; edit { insert corrupt_upload_of "quadratique-0.1.0-aarch64-unknown-linux-gnu.tar.gz" }; check (step publish $ATTACH --quiet) 1 "an attach whose uploaded file differs from the checked one fails"
  check (draft) true "and leaves the release a draft"
  fresh; edit { update tags."v0.1.0" $OTHER }; check (step publish $ATTACH --quiet) 1 "an attach fails when the tag no longer points at the built commit"
  check (changes) 0 "and changes nothing"
  fresh; check (with-env {STEP_RELEASE: "8"} { step publish $ATTACH --quiet }) 1 "an attach to a release that does not exist fails"
  check (changes) 0 "and changes nothing"

  print "# naming the release to finish"
  let pub_merge = ([{tag: "v0.1.0", sha: $MERGE, result: "created"}] | to json --raw)
  let pub_wrong_tag = ([{tag: "v0.2.0", sha: $MERGE, result: "created"}] | to json --raw)
  fresh; check (with-env {STEP_RELEASED: "true", STEP_RELEASED_PUBLICATIONS: $pub_merge, GITHUB_SHA: $MERGE} { name_release }) 0 "a draft that kazix just created is named"
  check (open --raw output | str replace --all "\n" " ") $"tag=v0.1.0 sha=($MERGE) version=0.1.0 release=7 crates-sha=($MERGE) " "with its tag, commit, version and release ID, and the commit of its crates"
  fresh; check (with-env {STEP_RELEASED: "true", STEP_RELEASED_PUBLICATIONS: $pub_merge, GITHUB_SHA: $LATER} { name_release }) 0 "a later push where kazix recovered a missing tag on an earlier release commit is named"
  check (open --raw output | str replace --all "\n" " ") $"tag=v0.1.0 sha=($MERGE) version=0.1.0 release=7 crates-sha=($MERGE) " "with the earlier release commit's sha"
  fresh; check (with-env {STEP_RELEASED: "", GITHUB_SHA: $MERGE} { name_release }) 0 "after kazix failed once it had made the draft, the draft is named"
  check (open --raw output | str replace --all "\n" " ") $"tag=v0.1.0 sha=($MERGE) version=0.1.0 release=7 crates-sha=($MERGE) " "and resumed at its tag's commit"
  fresh; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 0 "a later push names the unfinished draft"
  check (output | lines | where $it =~ "release=7" | length) 1 "the later push resumes release 7"
  fresh; edit { update releases { prepend [
    {id: 6, tag_name: "v0.2.0", draft: true, target_commitish: $MERGE, assets: []}
    {id: 5, tag_name: "v0.1.0-rc.1", draft: true, target_commitish: $MERGE, assets: []}
  ] } }
  with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release } | ignore; check (output | lines | where $it =~ "release=" | str join "\n") "release=7" "among drafts v0.2.0, v0.1.0-rc.1 and v0.1.0, listed first to last, package.json's v0.1.0 is named"
  fresh; edit { update tags."v0.1.0" $OTHER | update releases.0.target_commitish $OTHER }; check (with-env {STEP_RELEASED: "true", STEP_RELEASED_PUBLICATIONS: $pub_merge, GITHUB_SHA: $MERGE} { name_release }) 1 "a tag that points at another commit than kazix released fails"
  check (output_bytes) 0 "and names nothing"
  fresh; check (with-env {STEP_RELEASED: "true", STEP_RELEASED_PUBLICATIONS: $pub_wrong_tag, GITHUB_SHA: $MERGE} { name_release }) 1 "a kazix release tag that disagrees with package.json fails"
  check (output_bytes) 0 "and names nothing"
  fresh; edit { update tags."v0.1.0" $OTHER | update releases.0.target_commitish $OTHER }; check (with-env {STEP_RELEASED: "", GITHUB_SHA: $LATER} { name_release }) 1 "on a later push, a tag on a commit whose package.json says another version fails"
  fresh; edit { update compare {} }; check (with-env {STEP_RELEASED: "", GITHUB_SHA: $LATER} { name_release }) 1 "on a later push, a tag on a commit outside the pushed history fails"
  fresh; edit { update releases.0.target_commitish $OTHER }; check (with-env {STEP_RELEASED: "", GITHUB_SHA: $LATER} { name_release }) 1 "a draft that targets another commit than its tag fails"
  fresh; edit { update releases [] }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 0 "with no release for package.json's version, naming succeeds"
  check (output_bytes) 0 "and nothing is built"
  fresh; attach_all; edit { update releases.0.draft false }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 0 "a published release with its four files needs no build"
  check (open --raw output | str replace --all "\n" " ") $"version=0.1.0 crates-sha=($MERGE) " "and only its version and the commit of its crates are named"
  fresh; attach_all; edit { update releases.0.draft false | update compare {} }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 1 "a published release whose tag is outside the pushed history fails"
  check (output_bytes) 0 "and names nothing"
  fresh; attach_all; edit { update releases.0.draft false | update tags."v0.1.0" $OTHER }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 1 "a published release whose tag is on a commit of another version fails"
  fresh; attach_all; edit { update releases.0.draft false | update tags."v0.1.0" $LATER | update compare { insert $"($LATER)...($LATER)" "identical" } }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 1 "a published release whose tag moved to a later commit of the same version fails (F2)"
  check (output_bytes) 0 "and names no commit for its crates"
  check (errors | str contains $"was built from ($MERGE)") true "and says which commit the release was built from"
  fresh; attach_all; edit { update releases.0.draft false }; "wrong\n" | save --force gh/assets/101; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 1 "a published release whose archive does not match its SHA-256 file fails"
  check (changes) 0 "and nothing is changed on it"
  fresh; edit { update releases { append ($in.0 | update id 8) } }; check (with-env {STEP_RELEASED: "false", GITHUB_SHA: $LATER} { name_release }) 1 "two releases with the same tag fail"

  print "# the release's publication does not wait for crates.io"
  let jobs = jobs
  check (needs $jobs publish | append publish | where {|job| $jobs | get $job | to json --raw | str contains "crates.io" } | sort) [] "no job that the release's publication waits for reads crates.io (F1)"
  check ($jobs.crates.needs | sort) [pending publish] "crates.io's index is read once the release is published"

  print "# naming the crates that crates.io lacks"
  fresh; check (name_crates) 0 "with none of the crates at 0.1.0 on crates.io, naming succeeds"
  check (output) "crates=quadratique-core quadratique-server quadratique" "and names all three in dependency order"
  fresh; on_crates_io quadratique-core; name_crates | ignore; check (output) "crates=quadratique-server quadratique" "with core published, server and cli are named"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; name_crates | ignore; check (output) "crates=quadratique" "with core and server already published, only the command line is named"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; on_crates_io quadratique; check (name_crates) 0 "with all three crates published, naming succeeds"
  check (output_bytes) 0 "and names nothing, so no crates job runs"
  fresh; edit { update crates {} }; name_crates | ignore; check (output) "crates=quadratique-core quadratique-server quadratique" "a crate that the index does not know (404) is named"
  fresh; edit { insert index_status 500 }; check (name_crates) 1 "an index that answers 500 fails"
  check (output_bytes) 0 "and names nothing"
  fresh; edit { insert index_body "<html>not json</html>" }; check (name_crates) 1 "an index answer that is not JSON fails (F4)"
  check (output_bytes) 0 "and names nothing"
  fresh; edit { insert index_body '{"name": "quadratique"}' }; check (name_crates) 1 "an index line without a version and a checksum fails (F4)"
  fresh; edit { insert index_body "{\"vers\": \"0.0.9\", \"cksum\": \"00\"}\n[\"not an object\"]" }; check (name_crates) 1 "an index line that is not an object fails (F4)"

  print "# the build job"
  fresh; check (step crates-build $VERSIONS) 0 "the check accepts all three crates at the release's version"
  fresh; edit { update workspace.quadratique-core "0.2.0" }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a core crate at another version than the tag"
  fresh; edit { update workspace.quadratique-server "0.2.0" }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a server crate at another version than the tag"
  fresh; edit { update workspace.quadratique "0.0.9" }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a command line crate at another version than the tag"
  fresh; edit { update workspace.requires_core "^0.0.9" }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a server crate that requires another core version"
  fresh; edit { update workspace { insert requires_core_dev "^0.1.0" } }; check (step crates-build $VERSIONS) 0 "the check accepts a server crate that depends on core in both normal and dev dependencies"
  fresh; edit { update workspace { insert requires_core_dev "^0.0.9" } }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a server crate whose dev dependency on core is another version"
  fresh; edit { update workspace.requires "^0.0.9" }; check (step crates-build $VERSIONS --quiet) 1 "the check refuses a command line that requires another server version"
  fresh; check (with-env {STEP_VERSION: "0.2.0"} { step crates-build $VERSIONS --quiet }) 1 "the check refuses crates whose version is not the tag's"
  fresh; do { cd apps/quadratique; ^cargo package --workspace --allow-dirty --locked }; step_with_output crates-build $RECORD | ignore
  check (output) $"checksums=($env.STEP_CHECKSUMS)" "the build records the SHA-256 of all three packages"
  for job in [crates-build crates-publish] {
    fresh; ^git init -q .; ^git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m tagged; ^git tag v0.1.0
    check (step $job $TAGCHECK --quiet) 0 $"($job): the tag check accepts the tag's commit"
    ^git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m later; check (step $job $TAGCHECK --quiet) 1 $"($job): the tag check refuses another commit"
  }

  print "# the publish job"
  fresh; check (publish_crates) 0 "with all three crates new, the publication succeeds"
  check (listed) "quadratique-core quadratique-server quadratique" "and crates.io lists all three"
  check (packagings) "--package=quadratique-core --package=quadratique-server --package=quadratique" "after it packaged all three without building them"
  check (publications) "--package=quadratique-core --package=quadratique-server --package=quadratique" "in one cargo publish, which uploads core, then server, then cli"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; check (publish_crates) 0 "with core and server already published, the publication succeeds"
  check (publications) "--package=quadratique" "and publishes only the command line"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; on_crates_io quadratique; check (publish_crates) 0 "with all three already published, the publication succeeds"
  check [(packagings) (publications)] ["" ""] "and packages and publishes nothing"
  fresh; on_crates_io quadratique-core; edit { insert fail_publish_of quadratique }; check (publish_crates) 1 "when the command line's upload fails, the publication fails"
  check (listed) "quadratique-core quadratique-server" "with core and server published"
  forget_calls; check (publish_crates) 0 "running the failed job again succeeds"
  check (publications) "--package=quadratique" "and publishes only the command line"
  check (listed) "quadratique-core quadratique-server quadratique" "after which crates.io lists all three"
  fresh; on_crates_io quadratique-core; edit { insert unlisted quadratique-server }; check (publish_crates) 1 "when the index does not list the server within cargo's wait, the publication fails"
  check (listed) "quadratique-core" "before the command line is uploaded"
  on_crates_io quadratique-server; edit { reject unlisted }; forget_calls; check (publish_crates) 0 "once the index lists the server, running the job again succeeds"
  check (publications) "--package=quadratique" "and publishes only the command line"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; edit { insert unlisted quadratique }; check (publish_crates) 1 "an upload that the index does not list when cargo returns fails the job"
  check (errors | str contains "does not list quadratique 0.1.0 yet") true "and says to check crates.io and run the failed jobs again"
  fresh; edit { insert index_status 500 }; check (publish_crates) 1 "an index that answers 500 fails the publication"
  check [(packagings) (publications)] ["" ""] "before anything is packaged or published"
  fresh; edit { insert index_body "<html>not json</html>" }; check (publish_crates) 1 "an index answer that is not JSON fails the publication (F4)"
  check (publications) "" "and runs no cargo publish"
  fresh; edit { insert package_differs {quadratique: " with another lock file"} }; check (publish_crates) 1 "a package that differs from the built one stops the job (F3)"
  check (publications) "" "before the token and the upload"
  check (errors | str contains $"not the (built quadratique) that the job 'build the crates' built") true "and names both SHA-256"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server 1111111111111111111111111111111111111111111111111111111111111111; check (publish_crates) 1 "a server on crates.io with another SHA-256 than the built one stops the job"
  check (publications) "" "and nothing is published"
  fresh; on_crates_io quadratique-core; on_crates_io quadratique-server; edit { insert publish_differs {quadratique: " changed"} }; check (publish_crates) 1 "an upload whose SHA-256 on crates.io is not the built one fails the job"
  fresh; check (with-env {STEP_CHECKSUMS: $"quadratique=(built quadratique)"} { publish_crates }) 1 "a build that recorded no SHA-256 for a crate stops the job"
  check [(packagings) (publications)] ["" ""] "before anything is packaged or published"

  print "# what each crates job holds"
  let jobs = jobs
  let crates_publish = $jobs.crates-publish
  let npm_publish = $jobs.npm-publish
  let crates_build = $jobs.crates-build
  let may_ask_for_a_token = {|job|
    let permissions = $job.permissions? | default {}
    ($permissions | describe | str starts-with record) and "id-token" in ($permissions | columns)
  }
  check ($jobs | transpose name job | where {|it| "environment" in ($it.job | columns) } | get name | sort) [crates-publish npm-publish] "only the two registry publish jobs run in an environment"
  check ($jobs | transpose name job | where {|it| do $may_ask_for_a_token $it.job } | get name | sort) [crates-publish kazix npm-publish pending publish] "only release automation and publish jobs may ask for an OpenID Connect token, never build jobs"
  check ($jobs | transpose name job | where {|it| ($it.job | to json --raw | str contains "secrets.") or (steps_text $it.job | str contains "create-github-app-token") } | get name) [] "no job reads a repository secret or mints a legacy GitHub App token"
  check $crates_publish.permissions {contents: read, id-token: write} "the publish job may only read the repository and ask for an OpenID Connect token"
  check [$npm_publish.permissions $npm_publish.environment] [{contents: read, id-token: write} npm] "the npm publish job may only read the repository and ask for an OpenID Connect token, in the environment npm"
  check ([moon pnpm] | any {|word| steps_text $npm_publish | str contains $word }) false "the npm publish job runs no project task"
  check [$npm_publish.steps.0.with.persist-credentials $npm_publish.steps.0.with.sparse-checkout] [false .prototools] "the npm publish job checks out only .prototools and keeps no credentials"
  check ((steps_text $npm_publish | str contains "--ignore-scripts") and ($npm_publish.if | str contains "needs.publish.result")) true "the npm publish job runs no package script, and only once the GitHub release is public"
  check ([kazix pending publish crates crates-build crates-publish] | where {|name| "timeout-minutes" not-in ($jobs | get $name | columns) }) [] "each release and crates job has a time limit, so a run that hangs does not hold the next push to main"
  let workflow_lines = open --raw $env.WORKFLOW | lines
  let curl_total = ($workflow_lines | where $it =~ 'curl ' | length)
  let curl_bounded = ($workflow_lines | where $it =~ 'curl .*--connect-timeout 10 --max-time 60 ' | length)
  check [$curl_total $curl_bounded] [7 7] "every curl call in the release workflow gives up after a minute"
  check (^uv run --quiet --with pyyaml==6.0.3 python -I ($here | path join moon_targets.py) ($here | path join ../..) | str trim --right --char "\n") "" "every moon task that a workflow runs is one that moon runs in CI"
  check $crates_publish.environment? "crates-io" "it runs in the environment crates-io, which crates.io's configurations name"
  let installs = [pnpm moon setup-toolchain "cargo build" "cargo test" "cargo package --workspace" make] | where {|word| steps_text $crates_publish | str contains $word }
  let builds = $crates_publish.steps | each { $in.run? | default "" | lines } | flatten | str trim | where {|line| ($line starts-with "cargo package" or $line starts-with "cargo publish") and not ($line | str contains "--no-verify") }
  check ($installs | append $builds) [] "it installs nothing from the project and builds nothing (F3)"
  check ($crates_publish.steps | each {|step| $step.id? | default $step.name? } | last 3) [packages crates-io "Publish the checked packages"] "it gets the crates.io token after the packages are checked, right before publishing"
  check ($crates_publish.needs | sort) [crates-build pending] "it waits for the build job"
  check [$crates_build.permissions? $crates_build.environment? ($crates_build.needs | sort)] [null null [crates pending]] "the build job holds only the workflow's read access and runs in no environment"
  for name in [crates crates-build crates-publish] {
    let job = $jobs | get $name
    let checkouts = $job.steps | where {|step| $step.uses? | default "" | str starts-with "actions/checkout" } | each { $in.with.persist-credentials? }
    check ($checkouts in [[] [false]]) true $"($name)'s checkout keeps no credentials"
  }

  print "# the build's artifact"
  check ($jobs.linux-binaries.steps | where {|step| $step.uses? | default "" | str starts-with "actions/upload-artifact" } | first | get with.overwrite?) true "a re-run of a build replaces its artifact (overwrite: true)"
  check ($jobs.linux-binaries.strategy.matrix.include | get target | sort) [aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu] "the Linux binaries job builds only the two Linux targets"
  let macos_binary = $jobs.macos-binary
  check $macos_binary.runs-on "macos-latest" "the macOS binary builds in its own job on macos-latest"
  check ($macos_binary.steps | where {|step| $step.uses? | default "" | str starts-with "actions/upload-artifact" } | first | get with.overwrite?) true "a re-run of the macOS build replaces its artifact (overwrite: true)"
  check ($macos_binary.steps | where {|step| $step.uses? | default "" | str starts-with "actions/checkout" } | each { $in.with.persist-credentials? }) [false] "the macOS build checkout keeps no credentials"
  check ($jobs.publish.needs | sort) [linux-binaries pending] "the GitHub release waits only on Linux binaries, not macOS"
  check ($jobs.npm-pack.needs | sort) [linux-binaries macos-binary pending] "npm packing waits on both Linux and macOS binaries"
} finally {
  # Out of the case's folder, which is inside the one to remove.
  cd $tmp
  rm -rf $env.WORK
}

if $env.FAILURES != 0 {
  print $"($env.FAILURES) case\(s\) failed"
  exit 1
}
