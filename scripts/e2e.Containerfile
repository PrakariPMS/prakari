# syntax=docker/dockerfile:1.7

FROM rust:1-slim-trixie AS rust-builder
RUN apt-get update && apt-get install -y --no-install-recommends build-essential pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY schema ./schema
COPY src ./src
COPY crates ./crates
COPY api ./api
COPY tools ./tools
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build -p api --bin prakari-server --bin prakari-admin --example synthetic_office && \
    mkdir -p /out/debug/examples && \
    cp /src/target/debug/prakari-server /out/debug/prakari-server && \
    cp /src/target/debug/prakari-admin /out/debug/prakari-admin && \
    cp /src/target/debug/examples/synthetic_office /out/debug/examples/synthetic_office

FROM node:26-trixie-slim AS ui-builder
WORKDIR /src/ui
COPY ui/package.json ui/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY ui/index.html ui/svelte.config.js ui/tsconfig.json ui/vite.config.ts ./
COPY ui/src ./src
RUN npm run build

FROM node:26-trixie-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates \
      chromium \
      fonts-dejavu-core \
      fonts-liberation \
      tzdata \
    && rm -rf /var/lib/apt/lists/*
RUN --mount=type=cache,target=/root/.npm npm install -g agent-browser@0.43.0
WORKDIR /app/ui
COPY --from=rust-builder /out/debug /app/target/debug
COPY --from=ui-builder /src/ui/package.json /app/ui/package.json
COPY --from=ui-builder /src/ui/node_modules /app/ui/node_modules
COPY --from=ui-builder /src/ui/dist /app/ui/dist
COPY ui/src /app/ui/src
COPY ui/browser-tests /app/ui/browser-tests
COPY tests/fixtures /app/tests/fixtures
ENV TZ=America/Chicago \
    PRAKARI_SKIP_BUILD=1 \
    PRAKARI_BROWSER_SLOTS=0 \
    PRAKARI_TEST_SHARDS=1 \
    PRAKARI_TEST_WAIT_MS=15000 \
    AGENT_BROWSER_EXECUTABLE_PATH=/usr/bin/chromium \
    AGENT_BROWSER_ARGS=--no-sandbox,--disable-dev-shm-usage
