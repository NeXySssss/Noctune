# syntax=docker/dockerfile:1

# Stage 1: Build static musl binary of noctune-relay
FROM rust:1-alpine AS builder

RUN apk add --no-cache musl-dev pkgconfig

WORKDIR /build

# Copy workspace manifests, crate sources, and patched vendor dependencies
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY vendor ./vendor

# Build only the noctune-relay server binary in release mode
RUN RUSTFLAGS="-C target-feature=+crt-static" \
    cargo build --release --locked -p noctune-relay --bin noctune-relay && \
    (strip /build/target/release/noctune-relay || true)

# Stage 2: Minimal non-root runtime
FROM alpine:3.21 AS runtime

RUN apk add --no-cache ca-certificates wget && \
    addgroup -S -g 10001 noctune && \
    adduser -S -u 10001 -G noctune -H -D noctune && \
    mkdir -p /etc/noctune-relay

COPY --from=builder /build/target/release/noctune-relay /usr/local/bin/noctune-relay
COPY crates/noctune-relay/deploy/noctune-relay.example.toml /etc/noctune-relay/noctune-relay.toml

# Docker container defaults: bind 0.0.0.0 inside the container and clear host-only
# loopback trusted_proxies so direct clients cannot spoof X-Real-IP. Operators
# behind a Docker bridge/reverse proxy should set NOCTUNE_RELAY_TRUSTED_PROXIES
# to the proxy IP (or mount a custom config file).
RUN sed -i \
        -e 's/^listen_addr = "127\.0\.0\.1:8787"/listen_addr = "0.0.0.0:8787"/' \
        -e 's/^trusted_proxies = \["127\.0\.0\.1", "::1"\]/trusted_proxies = []/' \
        /etc/noctune-relay/noctune-relay.toml && \
    grep -q '^listen_addr = "0\.0\.0\.0:8787"$' /etc/noctune-relay/noctune-relay.toml && \
    grep -q '^trusted_proxies = \[\]$' /etc/noctune-relay/noctune-relay.toml && \
    chown -R 10001:10001 /etc/noctune-relay && \
    chmod 0755 /usr/local/bin/noctune-relay && \
    chmod 0644 /etc/noctune-relay/noctune-relay.toml

USER 10001:10001

EXPOSE 8787

ENV RUST_LOG=noctune_relay=info

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD wget -qO- http://127.0.0.1:8787/healthz >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/noctune-relay"]
CMD ["--config", "/etc/noctune-relay/noctune-relay.toml"]
