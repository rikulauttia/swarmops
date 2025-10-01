#!/bin/bash
# Spawn N agent instances for load testing

set -e

NUM_AGENTS=${1:-1000}
NATS_URL=${NATS_URL:-nats://localhost:4222}
NATS_USER=${NATS_USER:-aegismesh}
NATS_PASS=${NATS_PASS:-aegismesh}

echo "Spawning ${NUM_AGENTS} agents..."

# Build the agent binary first
cd "$(dirname "$0")/../services/agent"
cargo build --release

AGENT_BIN="$(pwd)/target/release/aegismesh-agent"

if [ ! -f "$AGENT_BIN" ]; then
    echo "Error: Agent binary not found at $AGENT_BIN"
    exit 1
fi

# Create a directory for logs
LOG_DIR="/tmp/aegismesh_agents"
mkdir -p "$LOG_DIR"

echo "Starting agents (logs in $LOG_DIR)..."

# Spawn agents in background
for i in $(seq 1 $NUM_AGENTS); do
    UNIT_ID=$(printf "UNIT-%04d" $i)
    METRICS_PORT=$((9100 + i))

    UNIT_ID=$UNIT_ID \
    NATS_URL=$NATS_URL \
    NATS_USER=$NATS_USER \
    NATS_PASS=$NATS_PASS \
    METRICS_PORT=$METRICS_PORT \
    RUST_LOG=warn \
    "$AGENT_BIN" > "$LOG_DIR/${UNIT_ID}.log" 2>&1 &

    if [ $((i % 100)) -eq 0 ]; then
        echo "Started $i agents..."
    fi
done

echo "All $NUM_AGENTS agents started!"
echo "Logs: $LOG_DIR"
echo "To stop all agents: pkill -f aegismesh-agent"
