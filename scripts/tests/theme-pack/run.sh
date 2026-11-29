#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname -- "$0")/../../.."
fixtures=scripts/tests/theme-pack/fixtures
./scripts/check-theme-pack.sh "$fixtures/valid"
while IFS='|' read -r fixture reason; do
  if output=$(./scripts/check-theme-pack.sh "$fixtures/$fixture" 2>&1); then
    echo "Expected $fixture to fail" >&2
    exit 1
  fi
  if [[ "$output" != *"$reason"* ]]; then
    printf '%s\nMissing expected failure for %s: %s\n' "$output" "$fixture" "$reason" >&2
    exit 1
  fi
done <<'FIXTURES'
bad-manifest|schema_version
literal-color|literal color
color-function|literal color
named-color|named color
font-family|font-family must use a token
box-shadow|box-shadow must use a token
border-radius|border-radius must use a token
unsafe-filter|unsafe template filter
foreign-request|request must target /store/
foreign-xhr|request must target /store/
external-link|external src or href
inner-html|innerHTML is prohibited
outside-tree|theme paths must stay inside the theme folder
core-override|core partials belong to the engine
low-contrast|ink/canvas contrast must be at least 4.5:1
FIXTURES
echo 'theme-pack fixtures: all passed'
