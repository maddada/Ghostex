#!/usr/bin/env bash
# Picks which test jobs in .github/workflows/tests.yml need to run for the current commit.
#
# CDXC:Build 2026-12-27 WHY: pushes to main queue behind the running job and cancel older waiting
# runs. Comparing a push only with github.event.before skipped everything that landed in those
# cancelled runs, and also skipped failures from a red run once a newer commit arrived. Comparing
# with the commit of the last green run of tests.yml on main covers every push since main was last
# proven green, and falls back to all jobs whenever that base is missing, unreachable or not an
# ancestor of HEAD. Pull requests keep comparing HEAD^1..HEAD so forks need no API access.
#
# CDXC:Build 2026-12-28 DECISION: "why are we waiting on github?" The user wants an ordinary change
# tested on a cloud box and merged without waiting for GitHub, which tests main afterwards. So a pull
# request of ours runs these jobs only when it touches a path in `careful` below. Pull requests from
# forks run the jobs their files need, as before. One of ours that goes into another branch than main runs
# every job, because that branch may be untested and moving it to main later starts nothing. A draft of
# ours runs none until it is ready; if it touches `careful`, a red job says so until then.
set -euo pipefail

event="${EVENT:?EVENT is required}"
branch="${BRANCH:-main}"
head_ref="${HEAD_REF:-HEAD}"

# Data, chats, sync, pairing, sign-in, security, installers, releases and workflows: a mistake there is
# hard to take back, so these wait for GitHub (AGENTS.md). A change here changes what is merged untested.
careful='^(\.github/|deny\.toml$|appcast\.xml$|\.dependencies/(zmx|wmx)$'
careful+='|tooling/(release|install|packaging|pick-test-jobs|check-|package-age|client-storage|storage)'
careful+='|server/src/(storage|settings_sync|team_sync|security|remote_access|connected_computers|accounts|sharing|secret_|updates/|app_update|project_folder_move)'
careful+='|server/src/(auth|identity|vault|sealed_copy|session_approval|agent_sign_in|agent_message_deliveries|delayed_sends|coordinators/delivery|platform/owner_only)'
careful+='|server/src/session_chat_(queue|send|draft|delivered|decode|history|rewind|fork)|server/src/server/(security_|session_state_sync)'
careful+='|server/(answer-box|collab|push-relay|share-relay)/|packages/(agent-sync|client-storage|client-storage-native|owner-keys|pair-route|team-sync)/'
careful+='|packages/(gx-core/src/(settings_sync|doc_sync)|gx-chat-core/src/(composer|session)/|gx-protocol/src/pairing|shared/ghostex-remote-pairing)'
careful+='|apps/desktop/src/app/(terminal_sync|owner_security|updates|gx_chat/outbox|gx_store/settings_sync)'
careful+='|apps/desktop/(scripts/|src/(linux|windows)_updater|src/(bin/ghostex_)?windows_installer))'

emit() {
  echo "$1"
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    echo "$1" >> "$GITHUB_OUTPUT"
  fi
}

run_all() {
  emit "full=true"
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

if ! git diff --name-only --no-renames "$base" "$head_sha" > "$changed"; then
  echo "Could not diff $base..$head_sha; running all test jobs."
  run_all
fi

cat "$changed"

if [[ "$event" == pull_request && "${FORK:-true}" == false ]]; then
  # CDXC:Build 2026-12-28 WHY: a push and "ready for review" in the same second start two runs. The one
  # whose event still said draft cancelled the other and went green without a test (#3049). So ask what
  # the pull request is now. A later change starts a run of its own, which cancels this one.
  pull="repos/${GITHUB_REPOSITORY:?}/pulls/${PR_NUMBER:?}"
  if ! now=$(gh api "$pull" --jq '"\(.draft) \(.changed_files) \(.base.ref)"') ||
    ! files=$(gh api --paginate "$pull/files?per_page=100" --jq '.[] | .filename, (.previous_filename // empty)'); then
    echo "Could not ask GitHub about this pull request; running all test jobs."
    run_all
  fi
  read -r draft count base_now <<<"$now"
  # GitHub lists 3000 files at most.
  if [[ ! "$draft" =~ ^(true|false)$ || ! "$count" =~ ^[0-9]+$ ]] || ((count >= 3000)); then
    echo "Could not read every file of this pull request ($now); running all test jobs."
    run_all
  fi
  printf '%s\n' "$files" >> "$changed"
  if [[ "$draft" == false && "$base_now" != main ]]; then
    echo "Goes into $base_now, whose own changes may be untested; running all test jobs."
    run_all
  fi
  if ! grep -qE "$careful" "$changed"; then
    echo "An ordinary change: tested on a cloud box, and by this workflow once it is on main."
    echo "To run every job here anyway: gh workflow run tests.yml --ref <branch>"
    emit "full=false"
    exit 0
  fi
  if [[ "$draft" == true ]]; then
    echo "A draft that touches paths which wait for these tests: they run once it is ready for review."
    emit "full=false"
    emit "untested=true"
    exit 0
  fi
fi
emit "full=true"

needs() {
  if grep -qE "$2" "$changed"; then emit "$1=true"; else emit "$1=false"; fi
}
shared='^(\.cargo/|\.dependencies/markdown-rs/|\.github/workflows/tests\.yml$|tooling/pick-test-jobs\.sh$|packages/|package\.json$|apps/mobile/app$)'
needs server "$shared|^(server/|skills/|agent-model-catalog\.json$)"
needs crates "$shared|^(server/(answer-box|collab|push-relay|share-relay|storage-scan)/|apps/(history-cli|screen-helper)/|tooling/xtask/|\.dependencies/disktree$)"
needs desktop "$shared|^(apps/(desktop|gpui-web)/|\.dependencies/)"
