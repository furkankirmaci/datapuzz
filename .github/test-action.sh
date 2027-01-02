#!/usr/bin/env bash
# Tests check-action.sh with a program that only prints what it is called with: test-action.sh [NAME ...]
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/check-action.sh
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/datapuzz"
printf '#!/bin/sh\necho "$@"\nexit "${CODE:-0}"\n' > "$dir/datapuzz/datapuzz"
chmod +x "$dir/datapuzz/datapuzz"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t.invalid
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
git init -qb main "$dir/p"
cd "$dir/p"
save() { git commit -q --allow-empty -m "$1"; }
save base
git switch -qc change && save one && git switch -q main
git merge -q --no-ff -m merge change
base=$(git rev-parse 'HEAD^1')

fail() { echo "FAILED: $1: $out"; exit 1; }
# Runs the check with these variables, and keeps what it prints and its exit code.
check() {
  code=0
  out=$(env RUNNER_TEMP="$dir" GITHUB_STEP_SUMMARY=s.md FOLDER=puzzle ROOT=. STRICT=true SINCE= TESTS=false PROVE=false \
    COMPLETE=false SIGNERS= PULL_REQUEST= QUEUE_BASE= "$@" bash "$script" 2>&1) || code=$?
}
passes() { [ "$code" = 0 ] && [ "${out##*$'\n'}" = "check --root=. --report=s.md$1 -- puzzle" ] || fail "$2"; }
stops() { [ "$code" = 1 ] && [[ $out == "::error::"*"$1"* ]] && [[ $out != *"check --root"* ]] || fail "$2"; }

words() {
  for name in STRICT TESTS PROVE COMPLETE; do
    for word in True TRUE yes 1 "" " true"; do
      check PULL_REQUEST=7 "$name=$word"
      stops "'${name,,}' must be true or false" "$name=$word"
    done
  done
}
pull() {
  check PULL_REQUEST=7
  passes " --strict --since=$base" "a pull request"
  check PULL_REQUEST=7 SINCE=v1
  passes " --strict --since=v1" "a pull request with since"
  git checkout -q change
  check PULL_REQUEST=7
  stops "fetch-depth: 2" "a pull request without its merge"
  git checkout -q main
}
queue() {
  check "QUEUE_BASE=$base"
  passes " --strict --since=$base" "a merge queue"
  check "QUEUE_BASE=$base" SINCE=v1
  passes " --strict --since=v1" "a merge queue with since"
  check QUEUE_BASE=1234567890123456789012345678901234567890
  stops "fetch-depth: 0" "a merge queue whose base is missing"
}
other() {
  check
  passes " --strict --since=HEAD" "another event"
  [[ $out == "::warning::"* ]] || fail "another event gives no warning"
  check SINCE=v1
  passes " --strict --since=v1" "another event with since"
  [[ $out != *warning* ]] || fail "a warning although since is set"
  check STRICT=false
  passes "" "not strict"
}
options() {
  check STRICT=false TESTS=true PROVE=true COMPLETE=true "SIGNERS=a b"
  passes " --tests --prove --complete --signers=a b" "all options"
  check CODE=1
  [ "$code" = 1 ] || fail "a failed check"
}
for name in ${*:-words pull queue other options}; do "$name"; done
echo "The action works"
