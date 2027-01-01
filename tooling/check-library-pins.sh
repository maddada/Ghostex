#!/usr/bin/env bash
# Fails a pull request that moves a pinned library (.dependencies) or the phone app (apps/mobile/app)
# back to a version main has already left, unless its description has the line
# "Older on purpose: <path>". Runs on the pull request's merge commit, whose first parent is main.
#
# CDXC:Build 2026-12-26 SEE-ALSO: tooling/xtask/src/library_hook.sh keeps worktrees from committing one.
set -euo pipefail
base=${1:-HEAD^1}
body=''
if [ -n "${PR_NUMBER:-}" ]; then
  # Read now, not from the event: a rerun then sees an edited description.
  body=$(gh api "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER" --jq '.body // ""')
fi
failed=0
while read -r old new path; do
  name=$(git config -f .gitmodules --get-regexp '^submodule\..*\.path$' | awk -v path="$path" '$2 == path { print $1 }')
  repository=$(git config -f .gitmodules "${name%.path}.url" | sed -E 's#^https://github\.com/##; s#\.git$##')
  if ! status=$(gh api "repos/$repository/compare/$old...$new" --jq .status); then
    echo "::error::Could not compare $path ${old:0:10} with ${new:0:10}: push that commit to $repository, or run this check again if GitHub had a problem."
    failed=1
    continue
  fi
  echo "$path ${old:0:10} -> ${new:0:10}: $status"
  [ "$status" = behind ] || continue
  if tr -d '\r' <<<"$body" | grep -qiF "Older on purpose: $path"; then
    echo "The description says this is meant."
  else
    echo "::error::This pull request takes $path back from ${old:0:10} to the older ${new:0:10}: run \`git checkout origin/main -- $path\` and commit, or write \"Older on purpose: $path\" in the description and run this check again."
    failed=1
  fi
done < <(git diff --raw --no-abbrev --no-renames "$base" HEAD | awk '$1 == ":160000" && $2 == "160000" { print $3, $4, $6 }')
exit "$failed"
