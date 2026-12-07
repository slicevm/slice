FROM rust:bookworm AS builder

WORKDIR /workspace
COPY Cargo.toml Cargo.lock ./
COPY vendor ./vendor
COPY crates ./crates

RUN cargo build --release

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    curl \
    ca-certificates \
    unzip \
    xz-utils \
    jq \
    libatomic1 \
    time \
    procps \
    gawk \
    && rm -rf /var/lib/apt/lists/*

# Comparison runtime versions pinned by default for reproducible benchmarks.
# Override any build arg with `latest` (e.g. `--build-arg NODE_VERSION=latest`) to float.
ARG NODE_VERSION=v26.14.0
ARG BUN_VERSION=1.4.5
ARG DENO_VERSION=2.9.8

# 1. Install pinned Node.js LTS (or latest LTS when NODE_VERSION=latest)
RUN if [ "${NODE_VERSION}" = "latest" ]; then \
        NODE_VER=$(curl -fsSL https://nodejs.org/dist/index.json | jq -r '[.[] | select(.lts != false)][0].version'); \
    else \
        NODE_VER="${NODE_VERSION}"; \
    fi \
    && echo "Installing Node.js: ${NODE_VER}" \
    && curl -fsSL "https://nodejs.org/dist/${NODE_VER}/node-${NODE_VER}-linux-x64.tar.xz" \
       | tar -xJ --strip-components=1 -C /usr/local

# 2. Install pinned Bun (or latest when BUN_VERSION=latest)
RUN if [ "${BUN_VERSION}" = "latest" ]; then \
        curl -fsSL https://bun.sh/install | bash; \
    else \
        curl -fsSL https://bun.sh/install | bash -s "bun-v${BUN_VERSION}"; \
    fi
ENV PATH="/root/.bun/bin:${PATH}"

# 3. Install pinned Deno (or latest when DENO_VERSION=latest)
RUN if [ "${DENO_VERSION}" = "latest" ]; then \
        curl -fsSL https://deno.land/install.sh | sh; \
    else \
        curl -fsSL https://deno.land/install.sh | sh -s "v${DENO_VERSION}"; \
    fi
ENV PATH="/root/.deno/bin:${PATH}"

WORKDIR /app
COPY --from=builder /workspace/target/release/slice /app/target/release/slice
COPY scripts /app/scripts
COPY tests /app/tests

# Install real external npm packages in the folder-based test applications
RUN bun install --cwd /app/tests/apps/02-npm-ecosystem-suite \
    && bun install --cwd /app/tests/apps/04-edge-api-gateway \
    && bun install --cwd /app/tests/apps/05-jwt-oauth-session-guard \
    && bun install --cwd /app/tests/apps/06-telemetry-metrics-pipeline \
    && bun install --cwd /app/tests/apps/07-graphql-ast-validator \
    && bun install --cwd /app/tests/apps/08-event-driven-state-journal \
    && bun install --cwd /app/tests/apps/10-fullstack-bff-microservice \
    && bun install --cwd /app/tests/apps/11-static-asset-cdn-edge \
    && bun install --cwd /app/tests/apps/12-ai-sse-token-streamer \
    && bun install --cwd /app/tests/apps/13-webhook-orchestrator-ssrf \
    && bun install --cwd /app/tests/apps/14-federated-api-mesh-dlp \
    && bun install --cwd /app/tests/apps/15-time-travel-test-suite \
    && bun install --cwd /app/tests/apps/16-dotenv-dlp-config-vault \
    && bun install --cwd /app/tests/apps/17-zero-trust-redirect-keepalive-mesh \
    && bun install --cwd /app/tests/apps/18-async-event-loop-fanout-scheduler \
    && bun install --cwd /app/tests/apps/19-wintertc-webcrypto-streams-edge \
    && bun install --cwd /app/tests/apps/20-node-compat-and-edge-router \
    && bun install --cwd /app/tests/apps/21-websocket-realtime-and-security-guard \
    && bun install --cwd /app/tests/apps/22-worker-threads-and-raw-sockets \
    && bun install --cwd /app/tests/apps/23-wasm-crypto-and-simd-kernel \
    && bun install --cwd /app/tests/apps/24-tsx-ssr-and-wasm-edge-pipeline \
    && bun install --cwd /app/tests/frameworks/01-hono-edge-microservice \
    && bun install --cwd /app/tests/frameworks/02-itty-router-unjs-nitro-stack \
    && bun install --cwd /app/tests/frameworks/04-sveltekit-edge-ssr \
    && bun run --cwd /app/tests/frameworks/04-sveltekit-edge-ssr build \
    && bun install --cwd /app/tests/case_studies/01-tot-autonomous-sre-agent \
    && bun install --cwd /app/tests/case_studies/02-mcp-code-mode-orchestrator \
    && bun install --cwd /app/tests/case_studies/03-multi-tenant-saas-plugin-mesh \
    && bun install --cwd /app/tests/case_studies/04-wasm-zero-trust-cdr-pipeline \
    && bun install --cwd /app/tests/case_studies/05-time-travel-chaos-fuzzer-payments \
    && bun install --cwd /app/tests/case_studies/workbench \
    && sed -i 's/\r$//' /app/tests/run_real_stack_benchmarks.sh \
    && chmod +x /app/tests/run_real_stack_benchmarks.sh

CMD ["/app/tests/run_real_stack_benchmarks.sh"]
