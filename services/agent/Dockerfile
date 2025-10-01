FROM rust:1.90.0-slim AS builder
# Needed for prost (protoc) and openssl-sys
RUN apt-get update \
 && apt-get install -y protobuf-compiler pkg-config libssl-dev \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /build
COPY proto /build/proto
COPY services/agent /build/services/agent
WORKDIR /build/services/agent

RUN cargo build --release

FROM debian:bookworm-slim
# Runtime certs + OpenSSL runtime
RUN apt-get update \
 && apt-get install -y ca-certificates libssl3 \
 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/services/agent/target/release/aegismesh-agent /usr/local/bin/agent
EXPOSE 9091
CMD ["agent"]