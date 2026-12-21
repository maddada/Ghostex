#!/bin/bash
# Source from preview, install and rollback jobs on the Mac doing the work.
# Keep launchers and staged rollback apps together. Only rebuildable downloads
# may be evicted. Do not put the installed app's rollback copy in Caches.
gx_qa_support="$HOME/Library/Application Support/Ghostex/QA"
gx_qa_preview="$gx_qa_support/Preview"
gx_qa_rollback="$gx_qa_support/Rollback"
gx_qa_cache="$HOME/Library/Caches/Ghostex/QA"
if [[ "${GHOSTEX_HOME:-}" == /* ]]; then
  gx_qa_preview="$GHOSTEX_HOME/QA/Preview"
  gx_qa_rollback="$GHOSTEX_HOME/QA/Rollback"
  gx_qa_cache="$GHOSTEX_HOME/cache/QA"
fi
