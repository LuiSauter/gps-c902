# syntax=docker/dockerfile:1.7
#
# fleet-server image: the Rust binary plus the built web app.
# Build from the repository root (compose does this with context `..`):
#   docker build -f deploy/Dockerfile --build-arg VITE_MAPTILER_KEY=... -t fleet-server .
# Runtime contract: docs/config.md.

ARG RUST_VERSION=1

# ---------------------------------------------------------------------------
# Stage 1: web app (web/ -> web/dist)
# ---------------------------------------------------------------------------
FROM node:24 AS web
WORKDIR /src/web

# Dependencies first, so they are cached while only the sources change.
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm \
    npm ci --no-audit --no-fund

COPY web/ ./

# Optional MapTiler key, read by Vite at build time only.
ARG VITE_MAPTILER_KEY=""
ENV VITE_MAPTILER_KEY=${VITE_MAPTILER_KEY}
RUN npm run build

# ---------------------------------------------------------------------------
# Stage 2: Rust workspace release binary `fleet-server`
# ---------------------------------------------------------------------------
FROM rust:${RUST_VERSION}-bookworm AS server
WORKDIR /src

# .dockerignore keeps target/, node_modules/, docs and secrets out of the context.
# rust-toolchain.toml is excluded on purpose: the image's toolchain is used, so the
# build does not download a second toolchain plus clippy/rustfmt.
COPY . .

# Cache mounts keep the cargo registry, git checkouts and target/ between builds,
# so only changed crates recompile. The binary is copied out of the cache mount.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    set -eux; \
    locked=""; \
    if [ -f Cargo.lock ]; then locked="--locked"; fi; \
    cargo build --release $locked -p server --bin fleet-server; \
    install -m 0755 target/release/fleet-server /usr/local/bin/fleet-server

# ---------------------------------------------------------------------------
# Final stage: small runtime image, non-root
# ---------------------------------------------------------------------------
FROM debian:bookworm-slim AS runtime

# ca-certificates: HTTPS to Nominatim and push services.
# curl: HEALTHCHECK. libssl3: TLS/crypto libraries some crates link dynamically.
# tzdata: America/La_Paz for any local-time formatting.
RUN set -eux; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates curl libssl3 tzdata; \
    rm -rf /var/lib/apt/lists/*; \
    groupadd --system --gid 10001 fleet; \
    useradd --system --uid 10001 --gid fleet --home-dir /app --no-create-home \
        --shell /usr/sbin/nologin fleet

WORKDIR /app
COPY --from=server /usr/local/bin/fleet-server /app/fleet-server
COPY --from=web /src/web/dist /app/web

ENV FLEET_WEB_DIR=/app/web \
    FLEET_HTTP_ADDR=0.0.0.0:8080 \
    FLEET_GT06_ADDR=0.0.0.0:5023 \
    RUST_LOG=info

USER fleet:fleet

# 8080: HTTP API, WebSocket and web app (behind Caddy). 5023: GT06 devices.
EXPOSE 8080 5023

HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1

CMD ["/app/fleet-server", "serve"]
