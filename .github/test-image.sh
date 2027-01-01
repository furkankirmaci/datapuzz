#!/bin/sh
# Runs the image as OpenShift does: any user, no rights, no network, and a system that cannot be written to.
set -eu
image=$1
docker run --rm -i --user 1000680000:0 --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges \
  --network none "$image" sh -eu <<'SCRIPT'
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t.invalid
fail() { echo "FAILED: $1"; exit 1; }
result() { set +e; datapuzz-ci "$@" > /tmp/out 2>&1; code=$?; set -e; }
git init -qb main /tmp/p
cd /tmp/p
mkdir puzzle
echo "replicas: 1" > web.yaml
printf -- '---\nby: lead\nintent: task\n---\nScale web.\n' > puzzle/goal.puzz.md
git add . && git commit -qm base
git switch -qc change
echo "replicas: 3" > web.yaml
git add . && git commit -qm change
# What others do in the target branch meanwhile does not count.
git switch -q main
echo 1 > other.txt
git add . && git commit -qm other
git switch -q change
result main
[ $code = 1 ] && grep -q "web.yaml: no new piece" /tmp/out || fail "an unexplained change"
grep -q other.txt /tmp/out && fail "a change of others"
printf -- '---\nby: ops\nintent: finding\nconfidence: high\n---\nI changed web.yaml.\n## Basis\n- source web.yaml: "replicas: 3"\n' > puzzle/scale.puzz.md
git add . && git commit -qm piece
result main -- puzzle
[ $code = 0 ] || fail "an explained change"
result main --complete -- puzzle
[ $code = 1 ] && grep -q "lead must write a result for goal" /tmp/out || fail "work without a result"
result no-such-branch
[ $code = 2 ] || fail "a branch that is missing"
git clone -q --depth 1 file:///tmp/p /tmp/shallow
cd /tmp/shallow
git fetch -q --depth 1 origin main:refs/remotes/origin/main
result main
[ $code = 2 ] && grep -q "whole history" /tmp/out || fail "a shallow clone"
echo "The image works"
SCRIPT
