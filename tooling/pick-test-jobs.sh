#!/usr/bin/env bash
# Picks which test jobs in .github/workflows/tests.yml need to run for the current commit.
#
# CDXC:Build 2026-12-27 WHY: pushes to main queue behind the running job and cancel older waiting
# runs. Comparing a push only with github.event.before skipped everything that landed in those
# cancelled runs, and also skipped failures from a red run once a newer commit arrived. Comparing
# with the commit of the last green run of tests.yml on main covers every push since main was last
# proven green, and falls back to all jobs whenever that base is missing, unreachable or not an
# ancestor of HEAD. Pull requests keep comparing HEAD^1..HEAD so forks need no API access.
set -euo pipefail

event="${EVENT:?EVENT is required}"
branch="${BRANCH:-main}"
head_ref="${HEAD_REF:-HEAD}"

emit() {
  echo "$1"
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    echo "$1" >> "$GITHUB_OUTPUT"
  fi
}

run_all() {
  emit "server=true"
  emit "crates=true"
  emit "desktop=true"
  exit 0
}

if [[ "$event" == workflow_dispatch ]]; then
  echo "Manual workflow_dispatch run; running all test jobs."
  run_all
fi

head_sha=$(git rev-parse "$head_ref")
base="${head_ref}^1"

if [[ "$event" == push ]]; then
  repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required for push events}"
  if ! runs_json=$(gh api -X GET \
    -f branch="$branch" \
    -f status=success \
    -f exclude_pull_requests=true \
    -f per_page=30 \
    "repos/$repo/actions/workflows/tests.yml/runs" 2>&1); then
    echo "Could not list previous green runs on $branch; running all test jobs."
    echo "$runs_json"
    run_all
  fi

  match=$(
    jq -r \
      --arg branch "$branch" \
      --arg repo "$repo" \
      --arg run_id "${GITHUB_RUN_ID:-}" \
      --arg run_number "${GITHUB_RUN_NUMBER:-}" '
      [ .workflow_runs[]
        | select(
            .status == "completed"
            and .conclusion == "success"
            and .head_branch == $branch
            and (.event == "push" or .event == "workflow_dispatch")
            and ((.head_repository.full_name // "") | ascii_downcase) == ($repo | ascii_downcase)
            and (.id | tostring) != $run_id
            and ($run_number == "" or .run_number < ($run_number | tonumber))
          )
      ][0]
      | if . then "\(.id) \(.head_sha)" else "" end
    ' <<<"$runs_json" 2>/dev/null || true
  )

  base_run_id=''
  base=''
  if [[ -n "$match" ]]; then
    read -r base_run_id base <<<"$match"
  fi

  if [[ ! "$base" =~ ^[0-9a-f]{40}$ ]]; then
    echo "No previous green run found on $branch; running all test jobs."
    run_all
  fi

  # Shallow checkouts only hold two commits, so ask GitHub whether the last green commit is an
  # ancestor of HEAD instead of unshallowing the repository.
  if ! status=$(gh api "repos/$repo/compare/$base...$head_sha" --jq .status 2>/dev/null); then
    echo "Could not compare last green run $base_run_id ($base) with $head_sha; running all test jobs."
    run_all
  fi
  if [[ "$status" != ahead && "$status" != identical ]]; then
    echo "Last green run $base_run_id ($base) is not an ancestor of $head_sha (status: $status); running all test jobs."
    run_all
  fi

  echo "Comparing against last green run $base_run_id ($base) -> $head_sha ($status)"
  if ! git cat-file -e "${base}^{commit}" 2>/dev/null; then
    if ! git fetch --quiet --depth=1 origin "$base"; then
      echo "Could not fetch base commit $base; running all test jobs."
      run_all
    fi
  fi
else
  echo "Comparing $base -> $head_sha ($event)"
fi

changed=$(mktemp "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/tests-changed-XXXXXX")
trap 'rm -f "$changed"' EXIT

if ! git diff --name-only "$base" "$head_sha" > "$changed"; then
  echo "Could not diff $base..$head_sha; running all test jobs."
  run_all
fi

cat "$changed"
needs() {
  if grep -qE "$2" "$changed"; then emit "$1=true"; else emit "$1=false"; fi
}
shared='^(\.cargo/|\.dependencies/markdown-rs/|\.github/workflows/tests\.yml$|tooling/pick-test-jobs\.sh$|packages/|package\.json$|apps/mobile/app$)'
needs server "$shared|^(server/|skills/|agent-model-catalog\.json$)"
needs crates "$shared|^(server/(collab|push-relay|share-relay|storage-scan)/|apps/(history-cli|screen-helper)/|tooling/xtask/|\.dependencies/disktree$)"
needs desktop "$shared|^(apps/(desktop|gpui-web)/|\.dependencies/)"
