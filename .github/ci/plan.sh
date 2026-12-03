#!/usr/bin/env bash
# Decides what each job of ci.yml runs, and writes it to $GITHUB_OUTPUT, one line per job: the moon targets that the
# change can affect, among the job's own, separated and surrounded by spaces (a job with none is skipped).
#
# - A push to main whose tree is the tree of a pull request head that CI already passed runs nothing: `verified` names
#   that run. A squash merge of a branch that contained main gives that tree.
# - A change to how CI runs (this folder, the workflow, the setup action) runs every target with --force: the
#   workflow's environment is not an input that moon hashes.
# - A change to moon's configuration or to the pinned tools runs every target; moon's cache replays those whose hash
#   did not change.
# - Otherwise: the targets whose inputs the change touches (moon query affected), and every target that depends on one
#   of them (deps in moon.yml), so that a change to the web app's sources runs the journeys too.
#
# The change is: on a pull request, the merge commit that actions/checkout checked out against its first parent (the
# base as GitHub merged it); on a push, the pushed commit against the commit before the push.
set -euo pipefail

declare -A jobs=(
  [fast]="quadratique-cli:fmt-check quadratique-server:fmt-check quadratique-web:format-check quadratique-web:lint quadratique-web:typecheck quadratique-catalog:check"
  [rust]="quadratique-cli:lint quadratique-server:lint quadratique-cli:test quadratique-server:test"
  [builds]="quadratique-web:test quadratique-web:e2e quadratique-install:test quadratique-server:package-test quadratique-eval:test"
  [portability_rust]="quadratique-cli:lint quadratique-server:lint quadratique-cli:build quadratique-server:test quadratique-cli:test quadratique-server:package-test quadratique-web:e2e"
  [portability_builds]="quadratique-install:test"
)

out=${GITHUB_OUTPUT:-/dev/stdout}
write() { echo "$1=$2" >> "$out"; }
say() { echo "$*"; [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "$*" >> "$GITHUB_STEP_SUMMARY"; }
run_all() {
  write force "$1"
  for job in "${!jobs[@]}"; do write "$job" " ${jobs[$job]} "; done
  exit 0
}

repo=${GITHUB_REPOSITORY:?}
case ${GITHUB_EVENT_NAME:?} in
  pull_request)
    base=$(git rev-parse HEAD^1)
    head=$(git rev-parse HEAD)
    ;;
  push)
    head=$GITHUB_SHA
    base=${PUSH_BEFORE:-}
    pr=$(gh api "repos/$repo/commits/$head/pulls" \
      --jq '[.[] | select(.merged_at != null and .base.ref == "main")][0] // empty | "\(.number) \(.head.sha)"')
    if [ -n "$pr" ]; then
      read -r number pr_head <<< "$pr"
      tree=$(git rev-parse "$head^{tree}")
      pr_tree=$(gh api "repos/$repo/git/commits/$pr_head" --jq .tree.sha)
      run=$(gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$pr_head&event=pull_request&status=success" \
        --jq '.workflow_runs[0].html_url // empty')
      # A merge that changes what the caches are keyed on runs, so that main saves the caches every pull request
      # starts from.
      if [ "$tree" = "$pr_tree" ] && [ -n "$run" ] \
        && git diff --quiet "$head^" "$head" -- apps/quadratique/Cargo.lock apps/quadratique/rust-toolchain.toml \
          .prototools pnpm-lock.yaml .github/actions .github/workflows/ci.yml; then
        say "Verified: the tree $tree of $head is the tree of the head $pr_head of pull request #$number, which CI passed in $run. No check runs again."
        write verified "$run"
        for job in "${!jobs[@]}"; do write "$job" ""; done
        exit 0
      fi
      say "Pull request #$number: its head's tree is $pr_tree, this commit's is $tree; CI's run on its head: ${run:-none that passed}. The checks run."
    fi
    ;;
  *)
    say "Event $GITHUB_EVENT_NAME: every check runs."
    run_all true
    ;;
esac

if [ -z "$base" ] || ! git cat-file -e "$base^{commit}" 2> /dev/null; then
  say "No commit to compare with: every check runs."
  run_all true
fi

changed=$(git diff --name-only "$base" "$head")
if grep -qE '^\.github/(ci/|actions/|workflows/ci\.yml$)' <<< "$changed"; then
  say "The change touches how CI runs: every check runs, without moon's cache."
  run_all true
fi
if grep -qE '(^|/)moon\.yml$|^\.moon/|^\.prototools$' <<< "$changed"; then
  say "The change touches moon's configuration or the pinned tools: every check runs, from moon's cache where a hash is unchanged."
  run_all false
fi

affected=$(MOON_BASE=$base MOON_HEAD=$head moon query affected | jq -c '[.projects[]?.tasks[]?]')
# Add every task that depends on an affected one, until nothing changes.
affected=$(moon query tasks | jq -c --argjson affected "$affected" '
  [.. | objects | select(has("target") and has("deps")) | {target, deps: [.deps[]?.target]}] as $tasks
  | $affected
  | until(. as $set | [$tasks[] | select(any(.deps[]; . as $dep | $set | index($dep))) | .target] - $set | length == 0;
      . as $set | . + ([$tasks[] | select(any(.deps[]; . as $dep | $set | index($dep))) | .target] - $set))')

write force false
for job in "${!jobs[@]}"; do
  targets=" "
  for target in ${jobs[$job]}; do
    if jq -e --arg target "$target" 'index($target)' <<< "$affected" > /dev/null; then targets+="$target "; fi
  done
  [ "$targets" = " " ] && targets=""
  write "$job" "$targets"
  say "$job:${targets:- nothing}"
done
