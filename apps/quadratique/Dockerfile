FROM node:26-bookworm-slim AS web-builder
WORKDIR /src

RUN npm install -g pnpm@12.8.1

COPY package.json pnpm-workspace.yaml pnpm-lock.yaml tsconfig.base.json ./
COPY apps/quadratique/catalog ./apps/quadratique/catalog
COPY apps/quadratique/web ./apps/quadratique/web

RUN pnpm install --frozen-lockfile --filter quadratique-web... \
    && pnpm --filter quadratique-web exec vite build

FROM rust:1.99.1-slim-bookworm AS rust-builder
WORKDIR /src

RUN apt-get update -qq \
    && apt-get install -y -qq --no-install-recommends build-essential \
    && rm -rf /var/lib/apt/lists/*

COPY .cargo ./.cargo
COPY LICENSE ./
COPY apps/quadratique/Cargo.toml apps/quadratique/Cargo.lock ./apps/quadratique/
COPY apps/quadratique/catalog/quadratique.acidcat.json ./apps/quadratique/catalog/quadratique.acidcat.json
COPY apps/quadratique/skill ./apps/quadratique/skill
COPY apps/quadratique/core ./apps/quadratique/core
COPY apps/quadratique/server ./apps/quadratique/server
COPY apps/quadratique/cli ./apps/quadratique/cli
COPY --from=web-builder /src/apps/quadratique/web/dist ./apps/quadratique/web/dist

RUN cargo build \
    --manifest-path apps/quadratique/Cargo.toml \
    --release \
    --locked \
    --bin quadratique-server \
    --features embedded-web \
    && install -m 0755 apps/quadratique/target/release/quadratique-server /usr/local/bin/quadratique-server

FROM debian:bookworm-slim AS runtime

RUN apt-get update -qq \
    && apt-get install -y -qq --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 quadratique \
    && useradd --uid 10001 --gid 10001 --home-dir /data --no-create-home --shell /usr/sbin/nologin quadratique \
    && install -d -o 10001 -g 10001 -m 0700 /data

COPY --from=rust-builder /usr/local/bin/quadratique-server /usr/local/bin/quadratique-server

USER 10001:10001
ENV QUADRATIQUE_HOME=/data
ENV TMPDIR=/tmp
VOLUME ["/data"]
EXPOSE 8443 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/quadratique-server", "healthcheck"]

ENTRYPOINT ["/usr/local/bin/quadratique-server"]
