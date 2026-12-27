#!/usr/bin/env bash
# download.sh NAME DIRECTORY: downloads the newest artifact of that name, whichever run it is from.
# Fails if there is none.
set -euo pipefail
name=$1 directory=$2

# None from a fork, whose code could put anything into it.
newest='[.artifacts[]
  | select((.expired | not) and .workflow_run.head_repository_id == .workflow_run.repository_id)]
  | max_by(.created_at) | .id // empty'
artifacts="repos/$GITHUB_REPOSITORY/actions/artifacts"
id=$(gh api "$artifacts?name=$name&per_page=100" --jq "$newest")
if [ -z "$id" ]; then
  echo "There is no $name"
  exit 1
fi
gh api "$artifacts/$id/zip" > "$RUNNER_TEMP/$name.zip"
unzip -q "$RUNNER_TEMP/$name.zip" -d "$directory"
rm "$RUNNER_TEMP/$name.zip"
echo "Downloaded $name"
