# syntax=docker/dockerfile:1

# Stage 1: Build noctune-speaker binary
FROM rust:1-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    libasound2-dev \
    libpipewire-0.3-dev \
    libdbus-1-dev \
    libssl-dev \
    libclang-dev \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release --locked -p noctune-speaker --bin noctune-speaker && \
    strip /build/target/release/noctune-speaker || true

# Stage 2: Minimal non-root runtime
FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    libasound2 \
    libpipewire-0.3-0 \
    libdbus-1-3 \
    libssl3 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --gid audio --no-create-home --shell /usr/sbin/nologin noctune \
    && mkdir -p /var/lib/noctune-speaker /etc/noctune-speaker \
    && chown -R noctune:audio /var/lib/noctune-speaker /etc/noctune-speaker

COPY --from=builder /build/target/release/noctune-speaker /usr/local/bin/noctune-speaker
COPY crates/noctune-speaker/deploy/noctune-speaker.example.toml /etc/noctune-speaker/noctune-speaker.toml

RUN chmod 0755 /usr/local/bin/noctune-speaker && \
    chmod 0644 /etc/noctune-speaker/noctune-speaker.toml && \
    chown noctune:audio /etc/noctune-speaker/noctune-speaker.toml

USER noctune:audio

ENV NOCTUNE_PORTABLE_DIR=/var/lib/noctune-speaker
ENV RUST_LOG=noctune_speaker=info,noctune_core=warn

VOLUME /var/lib/noctune-speaker

ENTRYPOINT ["/usr/local/bin/noctune-speaker"]
CMD ["run", "--config", "/etc/noctune-speaker/noctune-speaker.toml"]
