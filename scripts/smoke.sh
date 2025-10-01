#!/usr/bin/env bash
set -euo pipefail

echo "🔍 AegisMesh Smoke Tests"

GATEWAY_URL="${GATEWAY_URL:-http://localhost:8080}"
GATEWAY_METRICS="${GATEWAY_METRICS:-http://localhost:9090/metrics}"
AGENT_METRICS="${AGENT_METRICS:-http://localhost:9091/metrics}"
UI_URL="${UI_URL:-http://localhost:5173}"
PROMETHEUS_URL="${PROMETHEUS_URL:-http://localhost:9095}"
GRAFANA_URL="${GRAFANA_URL:-http://localhost:3000}"

check_http() {
  local url="$1"
  local name="$2"
  if curl -sf -o /dev/null -m 5 "$url"; then
    echo "✅ $name reachable: $url"
  else
    echo "❌ $name NOT reachable: $url"
    return 1
  fi
}

echo ""
echo "Testing services..."
check_http "$GATEWAY_URL" "Gateway HTTP"
check_http "$GATEWAY_METRICS" "Gateway Metrics"
check_http "$UI_URL" "UI"
check_http "$PROMETHEUS_URL" "Prometheus"
check_http "$GRAFANA_URL" "Grafana"

echo ""
echo "Testing SSE endpoint (5 sec sample)..."
timeout 5s curl -sN "$GATEWAY_URL/sse/position" | head -n 5 || true

echo ""
echo "✅ Smoke tests complete. All services appear healthy."