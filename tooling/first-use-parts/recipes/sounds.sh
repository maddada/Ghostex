#!/usr/bin/env bash
# The notification sounds a package leaves out (sounds.mjs says which stay): the same files for
# every platform.
# Usage: sounds.sh any <folder to fill> <part version>
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
node "$here/sounds.mjs" part "$2"
