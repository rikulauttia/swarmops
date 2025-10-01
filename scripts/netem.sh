#!/usr/bin/env bash
set -euo pipefail

PROFILE="${1:-}"
ACTION="${2:-on}"

if [[ "$(uname)" != "Linux" ]]; then
  echo "⚠️  netem.sh: Only supported on Linux. Skipping (no-op on macOS)."
  exit 0
fi

if [[ "$EUID" -ne 0 ]]; then
  echo "❌ netem.sh: Must run as root (sudo)."
  exit 1
fi

IFACE="${NETEM_IFACE:-eth0}"

case "$PROFILE" in
  rain)
    if [[ "$ACTION" == "on" ]]; then
      tc qdisc add dev "$IFACE" root netem delay 20ms 5ms loss 1%
      echo "✅ netem profile 'rain' applied: +20ms jitter, 1% loss"
    else
      tc qdisc del dev "$IFACE" root 2>/dev/null || true
      echo "✅ netem cleared"
    fi
    ;;
  dirtyrf)
    if [[ "$ACTION" == "on" ]]; then
      tc qdisc add dev "$IFACE" root netem delay 50ms 25ms loss 3% duplicate 1%
      echo "✅ netem profile 'dirtyrf' applied: +50ms jitter, 3% loss, 1% dup"
    else
      tc qdisc del dev "$IFACE" root 2>/dev/null || true
      echo "✅ netem cleared"
    fi
    ;;
  blackout)
    if [[ "$ACTION" == "on" ]]; then
      tc qdisc add dev "$IFACE" root netem loss 100%
      echo "✅ netem profile 'blackout' applied: 100% loss"
    else
      tc qdisc del dev "$IFACE" root 2>/dev/null || true
      echo "✅ netem cleared"
    fi
    ;;
  *)
    echo "Usage: $0 {rain|dirtyrf|blackout} {on|off}"
    echo ""
    echo "Profiles:"
    echo "  rain     - Light rain: +20ms jitter, 1% loss"
    echo "  dirtyrf  - Dirty RF: +50ms jitter, 3% loss, 1% dup"
    echo "  blackout - Complete blackout: 100% loss"
    echo ""
    echo "Set NETEM_IFACE env var to override interface (default: eth0)"
    exit 1
    ;;
esac