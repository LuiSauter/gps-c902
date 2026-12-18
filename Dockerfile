FROM node:24-bookworm-slim AS web-build
WORKDIR /build/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
ARG VITE_MAPTILER_KEY=""
RUN npm run build

FROM rust:bookworm AS server-build
RUN apt-get update \
    && apt-get install -y --no-install-recommends libssl-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates/ ./crates/
RUN cargo build --locked --release -p server --bin fleet-server

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libssl3 \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server-build /build/target/release/fleet-server /usr/local/bin/fleet-server
COPY --from=web-build /build/web/dist ./web/dist
USER 10001:10001
EXPOSE 8080/tcp 5023/tcp
ENTRYPOINT ["fleet-server"]
CMD ["serve"]
