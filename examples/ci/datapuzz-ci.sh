#!/bin/sh
# Checks what a branch changed: datapuzz-ci BRANCH [OPTIONS of datapuzz check]
# BRANCH is where the change goes, such as main. It is compared with the commit where both parted, so what others
# did in BRANCH since then does not count.
set -eu
if [ $# -eq 0 ] || [ -z "$1" ]; then
  echo "datapuzz-ci: name the branch that the change goes to, such as: datapuzz-ci main" >&2
  exit 2
fi
branch=$1
shift
git rev-parse --git-dir >/dev/null || exit 2
for name in "refs/remotes/origin/$branch" "refs/heads/$branch" "$branch"; do
  if tip=$(git rev-parse --verify --quiet --end-of-options "$name^{commit}"); then break; fi
  tip=
done
if [ -z "$tip" ]; then
  echo "datapuzz-ci: there is no branch $branch in this clone. Let the pipeline fetch it too" >&2
  exit 2
fi
if ! base=$(git merge-base "$tip" HEAD); then
  echo "datapuzz-ci: cannot find where this change and $branch parted. Let the pipeline fetch the whole history" >&2
  exit 2
fi
echo "Compared with $base in $branch"
exec datapuzz check --strict --since "$base" "$@"
