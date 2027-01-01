#!/bin/sh
# Print the CHANGELOG.md section of a version; fail if there is none.
set -eu
notes=$(awk -v h="## [$1]" 'index($0, "## [") == 1 { on = index($0, h) == 1; next } on' CHANGELOG.md)
if [ -z "$(printf '%s' "$notes" | tr -d '[:space:]')" ]; then
  echo "CHANGELOG.md has no section '## [$1]'" >&2
  exit 1
fi
printf '%s\n' "$notes"
