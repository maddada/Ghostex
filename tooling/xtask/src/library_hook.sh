#!/usr/bin/env bash
# Keeps the libraries of a worktree (.dependencies and apps/mobile/app) on the versions its branch pins.
# `cargo xtask` copies this file into the worktree's own git folder as its post-merge, post-rewrite and
# pre-commit hook (library_hooks.rs). To commit an older version on purpose: git commit --no-verify.
#
# CDXC:Build 2026-12-26 WHY: `git merge origin/main` moves a library's pin but not its checked-out folder,
# so the next `git add -A` put main's older pin back (2026-12-24: #2183 took the phone app back 13
# commits). submodule.recurse does not cover merge, and these folders are not registered the way it needs.
# A library with work of its own (changed files, a branch, a commit main never pinned) is only named.
set -u
root=$(git rev-parse --show-toplevel) && cd "$root" || exit 0
main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
gitdir=$(git rev-parse --absolute-git-dir)
[ "$main" != "$root" ] || exit 0

say() { echo "libraries: $*" >&2; }
# git inside a library: a hook's GIT_DIR and GIT_INDEX_FILE name the outer repository.
lib() (
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR GIT_OBJECT_DIRECTORY
  git -C "$@"
)
pin_in() { git ls-tree "$1" -- "$2" 2>/dev/null | awk '$2 == "commit" { print $3 }'; }
# Every version main has pinned, newest first.
pins() {
  git log --first-parent --format= --raw --no-abbrev origin/main -- "$1" 2>/dev/null |
    awk '/^:/ { print $4; last = $3 } END { print last }' | grep -v '^0*$'
}
place() { printf '%s\n' "$2" | grep -nxF -- "$1" | head -n 1 | cut -d: -f1; }

# Before a commit: a pin older than the one the branch or the merged side has goes back to that one.
put_back() {
  local path=$1 staged=$2 ours theirs base want history old new
  ours=$(pin_in HEAD "$path")
  want=$ours
  theirs=$(pin_in MERGE_HEAD "$path")
  if [ -n "$theirs" ] && [ "$theirs" != "$ours" ]; then
    base=$(pin_in "$(git merge-base HEAD MERGE_HEAD)" "$path")
    if [ "$ours" = "$base" ]; then want=$theirs; elif [ "$theirs" != "$base" ]; then return; fi
  fi
  [ -n "$want" ] && [ "$staged" != "$want" ] || return
  history=$(pins "$path")
  old=$(place "$staged" "$history") new=$(place "$want" "$history")
  [ -n "$old" ] && [ -n "$new" ] && [ "$old" -gt "$new" ] || return
  git update-index --cacheinfo "160000,$want,$path" &&
    say "kept $path at ${want:0:10}; this commit would have put the older ${staged:0:10} back (git commit --no-verify if you mean it)."
}

# Moves a library's folder to its pin.
follow() {
  local path=$1 pin=$2 head
  [ -e "$path/.git" ] || return
  head=$(lib "$path" rev-parse --verify --quiet HEAD) || return
  [ "$head" != "$pin" ] || return
  if [ -n "$(lib "$path" status --porcelain 2>&1)" ] || lib "$path" symbolic-ref --quiet HEAD >/dev/null ||
    [ -z "$(place "$head" "$(pins "$path")")" ]; then
    say "$path has work of its own, so it stays at ${head:0:10}; this branch pins ${pin:0:10}. Bring that in before you commit $path."
    return
  fi
  if ! lib "$path" cat-file -e "$pin^{commit}" 2>/dev/null; then
    lib "$path" -c protocol.file.allow=always -c uploadpack.allowAnySHA1InWant=true \
      fetch --quiet --depth 1 "file://$main/$path" "$pin" 2>/dev/null ||
      lib "$path" fetch --quiet --depth 1 origin "$pin" 2>/dev/null
  fi
  if lib "$path" checkout --quiet --detach "$pin" 2>/dev/null; then
    say "$path moved to ${pin:0:10}, like this branch."
  else
    say "$path could not move to ${pin:0:10} and stays at ${head:0:10}; run cargo xtask setup-worktree."
  fi
}

each() { git ls-files --stage -- .dependencies apps/mobile/app | awk '$1 == "160000" && $3 == 0' | sed 's/^160000 \([0-9a-f]*\) 0	/\1 /'; }

if [ "$(basename "$0")" = pre-commit ]; then
  while read -r pin path; do
    [ "$pin" = "$(pin_in HEAD "$path")" ] && [ ! -e "$gitdir/MERGE_HEAD" ] || put_back "$path" "$pin"
  done < <(each)
  [ -e "$gitdir/MERGE_HEAD" ] || exit 0
fi
while read -r pin path; do follow "$path" "$pin"; done < <(each)
exit 0
