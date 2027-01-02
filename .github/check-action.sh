#!/usr/bin/env bash
# The check of the GitHub action. action.yml gives the inputs and the event as variables.
# What it cannot understand or compare is an error, so that no check passes because it did not look.
set -euo pipefail
stop() { echo "::error::$1"; exit 1; }

for name in STRICT TESTS PROVE COMPLETE; do
  case ${!name} in
    true | false) ;;
    *) stop "The input '$(tr '[:upper:]' '[:lower:]' <<< "$name")' must be true or false" ;;
  esac
done

args=("--root=$ROOT" "--report=$GITHUB_STEP_SUMMARY")
if [ "$STRICT" = true ]; then
  if [ -z "$SINCE" ] && [ -n "$PULL_REQUEST" ]; then
    # The checked commit is a merge, and its first parent is the target branch.
    git rev-parse --verify --quiet 'HEAD^2' >/dev/null ||
      stop "Give actions/checkout 'fetch-depth: 2' and no 'ref', or set 'since'"
    SINCE=$(git rev-parse 'HEAD^1')
  elif [ -z "$SINCE" ] && [ -n "$QUEUE_BASE" ]; then
    # A merge queue can hold several pull requests at once, so its base can be many commits away.
    git rev-parse --verify --quiet "$QUEUE_BASE^{commit}" >/dev/null ||
      stop "Give actions/checkout 'fetch-depth: 0' for the merge queue, or set 'since'"
    SINCE=$QUEUE_BASE
  elif [ -z "$SINCE" ]; then
    echo "::warning::Changed files are not checked for this event, because there is nothing to compare with. Set 'since'"
  fi
  args+=(--strict "--since=${SINCE:-HEAD}")
fi
if [ "$TESTS" = true ]; then args+=(--tests); fi
if [ "$PROVE" = true ]; then args+=(--prove); fi
if [ "$COMPLETE" = true ]; then args+=(--complete); fi
if [ -n "$SIGNERS" ]; then args+=("--signers=$SIGNERS"); fi
"$RUNNER_TEMP/datapuzz/datapuzz" check "${args[@]}" -- "$FOLDER"
