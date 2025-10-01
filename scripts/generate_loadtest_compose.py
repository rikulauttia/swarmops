#!/usr/bin/env python3
"""Generate docker-compose file with N agent instances"""

import sys

NUM_AGENTS = int(sys.argv[1]) if len(sys.argv) > 1 else 1000

print(f"""version: '3.9'

services:
  nats:
    image: nats:2.10-alpine
    ports:
      - "4222:4222"
      - "8222:8222"
    command: ["-js", "-m", "8222"]
    networks:
      - aegismesh

  gateway:
    image: deploy-gateway
    ports:
      - "8080:8080"
      - "9090:9090"
    environment:
      - NATS_URL=nats://nats:4222
      - NATS_USER=aegismesh
      - NATS_PASS=aegismesh
      - RUST_LOG=info
    depends_on:
      - nats
    networks:
      - aegismesh

  gateway-cors:
    image: nginx:alpine
    ports:
      - "8081:80"
    volumes:
      - ./nginx.cors.conf:/etc/nginx/nginx.conf:ro
    depends_on:
      - gateway
    networks:
      - aegismesh

  ui:
    image: deploy-ui
    ports:
      - "5173:80"
    depends_on:
      - gateway-cors
    networks:
      - aegismesh
""")

# Generate agent services
for i in range(1, NUM_AGENTS + 1):
    unit_id = f"UNIT-{i:04d}"
    print(f"""  agent-{i}:
    image: deploy-agent-uav-01
    environment:
      - UNIT_ID={unit_id}
      - NATS_URL=nats://nats:4222
      - NATS_USER=aegismesh
      - NATS_PASS=aegismesh
      - RUST_LOG=warn
      - METRICS_PORT=9091
    depends_on:
      - nats
    networks:
      - aegismesh
""")

print("""networks:
  aegismesh:
    driver: bridge
""")
