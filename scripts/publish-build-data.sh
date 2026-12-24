#!/usr/bin/env bash
# Run only in the disposable Actions publication checkout. Downloaded build
# artifacts remain untracked while each retry reapplies them to the latest data.
set -euo pipefail
if [[ ${GITHUB_ACTIONS:-} != true ]]; then
  echo 'This publication helper is intended for GitHub Actions.' >&2
  exit 1
fi
kind=$1
shift
case "$kind" in
  lean) paths=(data/lean.json data/lean-history.json); message='Add Lean build results' ;;
  long) paths=(data/lean.json data/lean-history.json); message='Add long Lean build results' ;;
  source) paths=(data/source-builds.json); message='Add arXiv source build observations' ;;
  request) paths=(data/paper-requests.json); message='Start requested paper check' ;;
  request-results) paths=(data/paper-requests.json data/lean.json data/lean-history.json data/source-builds.json); message='Publish requested paper check' ;;
  licences) paths=(data/licenses.json); message='Update the code licences of Lean repositories' ;;
  *) echo "Unknown publication kind: $kind" >&2; exit 1 ;;
esac
git config user.name 'github-actions[bot]'
git config user.email '41898282+github-actions[bot]@users.noreply.github.com'
for attempt in {1..5}; do
  git fetch origin main
  git reset --hard origin/main
  "$@"
  git add "${paths[@]}"
  if git diff --cached --quiet; then
    exit 0
  fi
  git commit -m "$message"
  if git push origin HEAD:main; then
    exit 0
  fi
  echo 'Another publisher advanced main; replaying observations on its latest data.'
  sleep "$((attempt * 2))"
done
exit 1
