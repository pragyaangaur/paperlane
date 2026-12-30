#!/usr/bin/env bash
# Exercise the artifact trust checks without GitHub access or real credentials.
set -euo pipefail
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export GITHUB_REPOSITORY=example/paperlane
export PATH="$scratch:$PATH"
export archive_file="$scratch/build.zip"
export name
name="paperlane-linux-x64-$(bash scripts/cli/source.sh)"
export head_sha=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
printf 'sample executable' > "$scratch/paperlane"
(cd "$scratch" && zip -q build.zip paperlane)
zip_digest=$(sha256sum "$archive_file" | cut -d' ' -f1)
export zip_digest
cat > "$scratch/gh" <<'MOCK'
#!/usr/bin/env bash
set -eu
case "$2" in
  */artifacts\?name=*)
    jq -n '{artifacts:[{id:12, name:env.name, expired:false, digest:("sha256:"+env.zip_digest),
      workflow_run:{head_branch:"main", repository_id:1, head_repository_id:1, head_sha:env.head_sha, id:45}}]}' ;;
  */runs/45)
    jq -n '{event:"push",path:".github/workflows/tests.yml",head_branch:"main",status:"completed",
      head_sha:env.head_sha, conclusion:"success",head_repository:{full_name:env.GITHUB_REPOSITORY},
      repository:{full_name:env.GITHUB_REPOSITORY}}' | jq "$mutation" ;;
  */artifacts/12/zip) cat "$archive_file" ;;
  *) exit 1 ;;
esac
MOCK
chmod +x "$scratch/gh"
restore() {
  bash scripts/cli/restore.sh main "$name" "$scratch/result"
}
export mutation=.
restore
cmp "$scratch/paperlane" "$scratch/result"
for mutation in '.event="pull_request"' '.head_repository.full_name="other/repo"' \
    '.path=".github/workflows/check-project.yml"' '.conclusion="failure"' \
    '.head_branch="other"' '.head_sha="different"'; do
  if restore; then echo "Unexpectedly trusted $mutation"; exit 1; fi
done
mutation='.event="schedule"'
restore
printf 'changed' >> "$archive_file"
if restore; then echo "Accepted a corrupt archive"; exit 1; fi
