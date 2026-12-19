#!/bin/sh
set -eu
app=$(dirname "$(readlink -f "$0")")
exec "$app/node/bin/node" "$app/scripts/launch-local.mjs" "$@"
