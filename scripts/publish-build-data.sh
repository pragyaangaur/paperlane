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
  lab-releases) paths=(data/lab-releases.json); message="Update lab release inventory" ;;
  labs) paths=(data/lab-checks.json); message="Record independent lab release check" ;;
  scoped) paths=(data/scoped); message='Record a pinned paper project' ;;
  lean) paths=(data/lean.json data/lean-history.json); message='Add Lean build results' ;;
  long) paths=(data/lean.json data/lean-history.json); message='Add long Lean build results' ;;
  source) paths=(data/source-builds.json); message='Add arXiv source build observations' ;;
  request) paths=(data/paper-requests.json); message='Start requested paper check' ;;
  request-results) paths=(data/paper-requests.json data/lean.json data/lean-history.json data/source-builds.json); message='Publish requested paper check' ;;
  licences) paths=(data/licenses.json); message='Update the code licences of Lean repositories' ;;
  *) echo "Unknown publication kind: $kind" >&2; exit 1 ;;
esac
case "$kind" in
  lean|long|request-results) export PAPERLANE_WRITE_REPORTS=1 ;;
esac
git config user.name 'github-actions[bot]'
git config user.email '41898282+github-actions[bot]@users.noreply.github.com'
max_attempts=12
for ((attempt=1; attempt<=max_attempts; attempt++)); do
  git fetch origin main
  git reset --hard origin/main
  "$@"
  git add "${paths[@]}"
  if [[ ${PAPERLANE_WRITE_REPORTS:-} == 1 && -d data/theorem-reports ]]; then
    git add data/theorem-reports
  fi
  if git diff --cached --quiet; then
    exit 0
  fi
  git commit -m "$message"
  if git push origin HEAD:main; then
    exit 0
  fi
  if ((attempt == max_attempts)); then
    echo "Could not publish $kind after $attempt attempts." >&2
    exit 1
  fi
  # Concurrent jobs can finish together. Stagger retries so they don't
  # repeatedly fetch the same revision and race the same push.
  delay=$((2 + RANDOM % (attempt * 3)))
  echo "Push failed. Replaying $kind on the latest main in ${delay}s."
  sleep "$delay"
done
exit 1
