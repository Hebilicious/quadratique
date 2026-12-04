#!/usr/bin/env nu
# Seeds `pomo`, a shell work timer, and its Quadratique project POM with two issues, as the human
# would: run it outside any agent session.

alias q = ^quadratique

# The id of the issue that `quadratique create` printed as JSON.
def id []: string -> string {
    from json | get issue.id
}

# Writes a file. The text starts on the line after its opening quote, so that its first line lines
# up with the others; that first newline is not part of the file.
def write-file [path: string, text: string] {
    $text | str replace --regex '^\n' '' | save --force --raw $path
}

def main [repo: path] {
    mkdir $repo
    cd $repo
    git init -q -b main

    write-file AGENTS.md r#'
# pomo

A work timer in POSIX shell. Run the tests with `sh test.sh`.

Each agent works in the worktree and branch it was given and commits there. Do not merge into
`main`: the maintainer reviews and merges.

Tasks live in Quadratique. Run `quadratique instructions`.
'#
    write-file pomo.sh r#'
#!/bin/sh
# pomo MINUTES: prints the time left once per second, then "done".
minutes="$1"
seconds=$((minutes * 60))
while [ "$seconds" -gt 0 ]; do
  printf '%s\n' "$seconds"
  sleep 1
  seconds=$((seconds - 1))
done
echo done
'#
    write-file test.sh r#'
#!/bin/sh
set -e
out=$(sh pomo.sh 0)
[ "$out" = "done" ] || { echo "pomo 0 should print done, got: $out"; exit 1; }
echo ok
'#
    git add -A
    git -c user.name=maintainer -c user.email=maintainer@example.invalid commit -q -m "Start pomo"

    q project create --key POM --name "pomo" o> /dev/null
    let p1 = (q create --title "Refuse a duration that is not a whole number" --priority 2
        --description "pomo.sh abc, pomo.sh -1 and pomo.sh with no argument print a usage line to standard error and exit 2."
        --acceptance "test.sh covers the three cases and passes." | id)
    let p2 = (q create --title "Print the time left as MM:SS" --priority 3
        --description "Print 01:30 where pomo prints 90. Add a variable POMO_TICK (seconds per tick, default 1) so that a test can run without waiting."
        --acceptance "test.sh checks the first lines of a one-minute timer with POMO_TICK=0 and passes." | id)
    print $"pomo seeded in ($repo): ($p1) ($p2)"
}
