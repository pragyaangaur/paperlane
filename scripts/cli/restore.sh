#!/usr/bin/env bash
# Trusted jobs only. Select an immutable archive produced by our own passing
# test workflow. Never restore from PRs, worker jobs or a mutable Cargo cache.
set -euo pipefail
repo=${GITHUB_REPOSITORY:?}
branch=${1:?}
name=${2:?}
dest=${3:?}
[[ $branch == main || $branch == rust-rewrite ]]
[[ $name =~ ^paperlane-linux-x64-[0-9a-f]{64}$ ]]
api="repos/$repo/actions"
archive=$(mktemp)
trap 'rm -f "$archive"' EXIT
candidates=$(gh api "$api/artifacts?name=$name&per_page=30" |
  jq -r --arg name "$name" --arg branch "$branch" '
    .artifacts[] | select(.name == $name and .expired == false and
      .workflow_run.head_branch == $branch and
      .workflow_run.head_repository_id == .workflow_run.repository_id)
    | [.id,.workflow_run.id,.digest,.workflow_run.head_sha] | @tsv')
while read -r id run digest head; do
  [[ $id =~ ^[0-9]+$ && $run =~ ^[0-9]+$ && $digest =~ ^sha256:[a-f0-9]{64}$ && $head =~ ^[0-9a-f]{40}$ ]] || continue
  if ! gh api "$api/runs/$run" | jq -e --arg repo "$repo" --arg branch "$branch" --arg head "$head" '
    (.event == "push" or (.event == "schedule" and $branch == "main")) and .path == ".github/workflows/tests.yml" and
    .head_branch == $branch and .head_sha == $head and
    .head_repository.full_name == $repo and .repository.full_name == $repo and
    .status == "completed" and .conclusion == "success"' >/dev/null; then
    continue
  fi
  gh api "$api/artifacts/$id/zip" > "$archive"
  printf '%s  %s\n' "${digest#sha256:}" "$archive" | sha256sum -c - >/dev/null
  [[ $(unzip -Z1 "$archive") == paperlane ]]
  unzip -p "$archive" paperlane > "$dest"
  echo "Verified Paperlane from $repo run $run ($head)"
  exit 0
done <<< "$candidates"
exit 1
