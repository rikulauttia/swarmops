FROM rust:1.90.0-slim AS builder
# Needed for tonic/prost (protoc) and openssl-sys
RUN apt-get update \
 && apt-get install -y protobuf-compiler pkg-config libssl-dev \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /build
COPY proto /build/proto
COPY services/gateway /build/services/gateway
WORKDIR /build/services/gateway

RUN cargo build --release

FROM debian:bookworm-slim
# Runtime certs + OpenSSL runtime
RUN apt-get update \
 && apt-get install -y ca-certificates libssl3 \
 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/services/gateway/target/release/aegismesh-gateway /usr/local/bin/gateway
EXPOSE 8080 9090
CMD ["gateway"]