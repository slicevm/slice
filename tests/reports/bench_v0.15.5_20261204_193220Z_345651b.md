# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.15.5` (Commit `345651b`)
* **Generated Timestamp (UTC):** `2026-12-04T19:32:20Z`
* **Archive File:** [`tests/reports/bench_v0.15.5_20261204_193220Z_345651b.md`](./bench_v0.15.5_20261204_193220Z_345651b.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.15.5` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v27.0.0-alpha.0.1.1` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v27.0.0-alpha.0.1.1`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.82 us` / `0.88 us` / `1.66 us`** | **`0.90 us` / `1.00 us` / `4.50 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.13 ms`** (`8.62 MB` RSS) | **`1.45 ms`** (`6.82 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.192 ms`** (`76.07 us` in-mem) | **`8.723 ms`** (`209.10 us` in-mem) | **22.0x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.02 ms`** | **`4.10 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`158,411 req/s`** | **`6.31 us/req`** | **`101.0 ms`** | **`1.68x` faster than `Bun.serve` / `2.87x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`141,377 req/s`** | **`7.07 us/req`** | **`113.2 ms`** | **`1.50x` faster than `Bun.serve` / `2.56x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `91,846 req/s` | `10.89 us/req` | `174.2 ms` | `0.97x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `94,469 req/s` | `10.59 us/req` | `169.4 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v27.0.0-alpha.0.1.1`, V8)** | `55,130 req/s` | `18.14 us/req` | `290.2 ms` | `0.58x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v27.0.0-alpha.0.1.1` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.393 ms`** (`5.03 ms` Min) | **`5.874 ms`** | **`0.839 ms`** | `5.569 ms` (`-3.2%`) | `15.411 ms` | `36.747 ms` | `57.598 ms` | **`2.86x Bun` (`18.37x` Warm) / `10.68x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`12.723 ms`** (`11.32 ms` Min) | **`12.588 ms`** | **`3.432 ms`** | `13.946 ms` (`-8.8%`) | `24.076 ms` | `55.435 ms` | `71.201 ms` | **`1.91x Bun` (`7.02x` Warm) / `5.66x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.814 ms`** (`6.03 ms` Min) | **`7.204 ms`** | **`1.100 ms`** | `6.628 ms` (`2.8%`) | `19.035 ms` | `48.980 ms` | `64.775 ms` | **`2.79x Bun` (`17.30x` Warm) / `9.51x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`7.046 ms`** (`6.33 ms` Min) | **`7.260 ms`** | **`1.447 ms`** | `7.738 ms` (`-8.9%`) | `18.931 ms` | `54.673 ms` | `61.827 ms` | **`2.69x Bun` (`13.08x` Warm) / `8.77x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`10.439 ms`** (`8.83 ms` Min) | **`10.620 ms`** | **`5.002 ms`** | `9.804 ms` (`6.5%`) | `17.482 ms` | `68.564 ms` | `65.953 ms` | **`1.67x Bun` (`3.50x` Warm) / `6.32x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`13.980 ms`** (`11.36 ms` Min) | **`14.206 ms`** | **`4.865 ms`** | `11.261 ms` (`24.1%`) | `25.618 ms` | `53.395 ms` | `71.105 ms` | **`1.83x Bun` (`5.27x` Warm) / `5.09x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.787 ms`** (`7.80 ms` Min) | **`9.607 ms`** | **`3.594 ms`** | `7.995 ms` (`9.9%`) | `16.048 ms` | `47.884 ms` | `77.418 ms` | **`1.83x Bun` (`4.47x` Warm) / `8.81x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`11.030 ms`** (`8.61 ms` Min) | **`12.686 ms`** | **`1.112 ms`** | `6.540 ms` (`68.7%`) | `31.746 ms` | `70.452 ms` | `96.494 ms` | **`2.88x Bun` (`28.55x` Warm) / `8.75x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`15.796 ms`** (`13.81 ms` Min) | **`19.459 ms`** | **`6.978 ms`** | `13.564 ms` (`16.5%`) | `17.569 ms` | `56.987 ms` | `92.694 ms` | **`1.11x Bun` (`2.52x` Warm) / `5.87x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`12.210 ms`** (`10.64 ms` Min) | **`12.179 ms`** | **`4.448 ms`** | `10.336 ms` (`18.1%`) | `18.646 ms` | `59.622 ms` | `99.499 ms` | **`1.53x Bun` (`4.19x` Warm) / `8.17x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`15.522 ms`** (`11.92 ms` Min) | **`16.941 ms`** | **`2.981 ms`** | `9.266 ms` (`67.5%`) | `16.809 ms` | `56.205 ms` | `94.958 ms` | **`1.08x Bun` (`5.64x` Warm) / `6.12x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.791 ms`** (`13.07 ms` Min) | **`14.591 ms`** | **`7.141 ms`** | `13.404 ms` (`2.9%`) | `17.072 ms` | `52.274 ms` | `92.665 ms` | **`1.24x Bun` (`2.39x` Warm) / `6.72x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.730 ms`** (`9.83 ms` Min) | **`11.009 ms`** | **`3.714 ms`** | `10.143 ms` (`5.8%`) | `21.486 ms` | `54.541 ms` | `108.399 ms` | **`2.00x Bun` (`5.79x` Warm) / `10.10x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.215 ms`** (`12.49 ms` Min) | **`13.744 ms`** | **`7.086 ms`** | `12.938 ms` (`2.1%`) | `24.104 ms` | `58.521 ms` | `109.698 ms` | **`1.82x Bun` (`3.40x` Warm) / `8.30x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`12.098 ms`** (`11.48 ms` Min) | **`12.770 ms`** | **`4.289 ms`** | `12.200 ms` (`-0.8%`) | `26.867 ms` | `72.152 ms` | `83.156 ms` | **`2.22x Bun` (`6.26x` Warm) / `6.87x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`7.039 ms`** (`6.51 ms` Min) | **`7.509 ms`** | **`1.464 ms`** | `6.793 ms` (`3.6%`) | `16.674 ms` | `50.985 ms` | `65.619 ms` | **`2.37x Bun` (`11.39x` Warm) / `9.32x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.801 ms`** (`12.89 ms` Min) | **`14.152 ms`** | **`6.666 ms`** | `13.888 ms` (`-0.6%`) | `24.347 ms` | `58.351 ms` | `111.224 ms` | **`1.76x Bun` (`3.65x` Warm) / `8.06x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.886 ms`** (`28.58 ms` Min) | **`30.428 ms`** | **`17.483 ms`** | `29.681 ms` (`0.7%`) | `35.591 ms` | `73.561 ms` | `76.468 ms` | **`1.19x Bun` (`2.04x` Warm) / `2.56x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`9.532 ms`** (`8.56 ms` Min) | **`9.182 ms`** | **`1.427 ms`** | `8.877 ms` (`7.4%`) | `15.836 ms` | `49.004 ms` | `86.782 ms` | **`1.72x Bun` (`11.10x` Warm) / `9.45x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.267 ms`** (`8.84 ms` Min) | **`9.972 ms`** | **`0.407 ms`** | `9.370 ms` (`-1.1%`) | `24.748 ms` | `60.221 ms` | `70.327 ms` | **`2.67x Bun` (`60.81x` Warm) / `7.59x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.655 ms`** (`9.04 ms` Min) | **`10.192 ms`** | **`1.934 ms`** | `9.624 ms` (`0.3%`) | `22.055 ms` | `54.581 ms` | `116.988 ms` | **`2.28x Bun` (`11.40x` Warm) / `12.12x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`35.683 ms`** (`32.81 ms` Min) | **`35.257 ms`** | **`16.837 ms`** | `33.917 ms` (`5.2%`) | `62.010 ms` | `118.502 ms` | `98.482 ms` | **`1.76x Bun` (`3.68x` Warm) / `2.79x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`15.303 ms`** (`14.10 ms` Min) | **`15.167 ms`** | **`1.476 ms`** | `14.394 ms` (`6.3%`) | `22.751 ms` | `46.063 ms` | `62.907 ms` | **`1.50x Bun` (`15.41x` Warm) / `4.15x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.754 ms`** (`7.01 ms` Min) | **`8.021 ms`** | **`1.428 ms`** | `7.379 ms` (`5.1%`) | `20.787 ms` | `45.807 ms` | `65.051 ms` | **`2.68x Bun` (`14.56x` Warm) / `8.39x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`18.000 ms`** (`17.17 ms` Min) | **`18.970 ms`** | **`5.233 ms`** | `17.968 ms` (`0.2%`) | `23.499 ms` | `56.522 ms` | `94.359 ms` | **`1.31x Bun` (`4.49x` Warm) / `5.24x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`17.689 ms`** (`16.36 ms` Min) | **`17.063 ms`** | **`8.941 ms`** | `16.115 ms` (`9.8%`) | `20.823 ms` | `48.059 ms` | `85.797 ms` | **`1.22x Bun` (`2.33x` Warm) / `5.03x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.309 ms`** (`13.93 ms` Min) | **`15.124 ms`** | **`0.898 ms`** | `14.094 ms` (`1.5%`) | `37.881 ms` | `52.874 ms` | `81.403 ms` | **`2.65x Bun` (`42.18x` Warm) / `5.69x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`31.570 ms`** (`29.41 ms` Min) | **`31.769 ms`** | **`13.902 ms`** | `29.156 ms` (`8.3%`) | `47.026 ms` | `74.024 ms` | `109.660 ms` | **`1.49x Bun` (`3.38x` Warm) / `3.47x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`30.621 ms`** (`29.12 ms` Min) | **`32.684 ms`** | **`13.200 ms`** | `28.894 ms` (`6.0%`) | `34.083 ms` | `81.691 ms` | `88.111 ms` | **`1.11x Bun` (`2.58x` Warm) / `2.88x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`18.570 ms`** (`16.71 ms` Min) | **`18.027 ms`** | **`3.598 ms`** | `16.969 ms` (`9.4%`) | `19.018 ms` | `49.304 ms` | `66.421 ms` | **`1.05x Bun` (`5.29x` Warm) / `3.68x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`13.595 ms`** (`12.55 ms` Min) | **`16.633 ms`** | **`5.143 ms`** | `12.643 ms` (`7.5%`) | `18.962 ms` | `52.958 ms` | `91.282 ms` | **`1.39x Bun` (`3.69x` Warm) / `6.71x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`17.639 ms`** (`15.48 ms` Min) | **`17.414 ms`** | **`1.932 ms`** | `15.041 ms` (`17.3%`) | `22.639 ms` | `49.926 ms` | `67.201 ms` | **`1.30x Bun` (`11.72x` Warm) / `3.86x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.677 ms`** (`8.76 ms` Min) | **`9.835 ms`** | **`2.596 ms`** | `9.180 ms` (`5.4%`) | `69.152 ms` | `69.942 ms` | `91.146 ms` | **`7.15x Bun` (`26.64x` Warm) / `9.42x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v27.0.0-alpha.0.1.1`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,208 KB (13.88 MB)** | 38,128 KB (37.23 MB) | 47,200 KB (46.09 MB) | 70,008 KB (68.37 MB) | **4.93x less than Node / 2.68x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,720 KB (14.38 MB)** | 39,808 KB (38.88 MB) | 50,932 KB (49.74 MB) | 71,524 KB (69.85 MB) | **4.86x less than Node / 2.70x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,104 KB (14.75 MB)** | 37,756 KB (36.87 MB) | 50,604 KB (49.42 MB) | 92,260 KB (90.10 MB) | **6.11x less than Node / 2.50x less than Bun** |
| **App 22: Workers + Sockets** | **23,552 KB (23.00 MB)** | 47,580 KB (46.46 MB) | 63,660 KB (62.17 MB) | 91,484 KB (89.34 MB) | **3.88x less than Node / 2.02x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,072 KB (18.63 MB)** | 38,528 KB (37.63 MB) | 48,672 KB (47.53 MB) | 77,924 KB (76.10 MB) | **4.09x less than Node / 2.02x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,448 KB (39.50 MB) | 50,172 KB (49.00 MB) | 86,632 KB (84.60 MB) | **4.83x less than Node / 2.26x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,104 KB (14.75 MB)** | 40,576 KB (39.63 MB) | 48,644 KB (47.50 MB) | 85,616 KB (83.61 MB) | **5.67x less than Node / 2.69x less than Bun** |
| **App 24: WASM + SSR** | **14,976 KB (14.63 MB)** | 37,888 KB (37.00 MB) | 48,300 KB (47.17 MB) | 78,560 KB (76.72 MB) | **5.25x less than Node / 2.53x less than Bun** |
| **FW 3: Express node:http** | **15,488 KB (15.13 MB)** | 41,600 KB (40.63 MB) | 46,828 KB (45.73 MB) | 80,496 KB (78.61 MB) | **5.20x less than Node / 2.69x less than Bun** |
| **01-tot-autonomous-sre-agent** | **20,864 KB (20.38 MB)** | 40,960 KB (40.00 MB) | 53,104 KB (51.86 MB) | 81,228 KB (79.32 MB) | **3.89x less than Node / 1.96x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,304 KB (17.88 MB)** | 37,376 KB (36.50 MB) | 46,856 KB (45.76 MB) | 78,184 KB (76.35 MB) | **4.27x less than Node / 2.04x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,360 KB (15.00 MB)** | 38,144 KB (37.25 MB) | 49,612 KB (48.45 MB) | 87,144 KB (85.10 MB) | **5.67x less than Node / 2.48x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,712 KB (19.25 MB)** | 39,296 KB (38.38 MB) | 49,872 KB (48.70 MB) | 78,568 KB (76.73 MB) | **3.99x less than Node / 1.99x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,720 KB (14.38 MB)** | 38,656 KB (37.75 MB) | 49,140 KB (47.99 MB) | 77,792 KB (75.97 MB) | **5.28x less than Node / 2.63x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,528 KB (22.00 MB)** | 49,792 KB (48.63 MB) | 56,628 KB (55.30 MB) | 83,568 KB (81.61 MB) | **3.71x less than Node / 2.21x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`538.96 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`108.44 us`** total (`5.46 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
