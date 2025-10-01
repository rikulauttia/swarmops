#!/bin/sh
# Generate unique UNIT_ID based on hostname if not set
if [ -z "$UNIT_ID" ]; then
    export UNIT_ID="UNIT-$(hostname | sed 's/.*-//')"
fi

exec /usr/local/bin/agent "$@"
