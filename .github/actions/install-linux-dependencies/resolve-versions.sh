#!/usr/bin/env bash
set -euo pipefail

while IFS= read -r package; do
  # Drain policy output: exiting awk early makes recent APT
  # report a broken pipe as exit 100 under pipefail.
  candidate=$(LC_ALL=C apt-cache policy "$package" </dev/null | awk '/Candidate:/ {print $2}')
  if [[ -z "$candidate" || "$candidate" == '(none)' ]]; then
    echo "No install candidate for $package" >&2
    exit 1
  fi
  printf '%s=%s\n' "$package" "$candidate"
done
