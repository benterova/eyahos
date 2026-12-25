#!/usr/bin/env bash
# Make the build container, once.
. "$(dirname "$0")/common.sh"
docker image inspect "$IMAGE" >/dev/null 2>&1 && [ "${1:-}" != --again ] && exit 0
say "build container, log in $WORK/logs/container.log"
docker build --network host -t "$IMAGE" "$REPO/container" > "$WORK/logs/container.log" 2>&1 || { tail -20 "$WORK/logs/container.log"; die "the build container could not be made"; }
