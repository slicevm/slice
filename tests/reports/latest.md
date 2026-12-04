# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.15.5` (Commit `2417866`)
* **Generated Timestamp (UTC):** `2026-12-04T20:07:36Z`
* **Archive File:** [`tests/reports/bench_v0.15.5_20261204_200736Z_2417866.md`](./bench_v0.15.5_20261204_200736Z_2417866.md)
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
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.83 us` / `0.88 us` / `1.61 us`** | **`0.80 us` / `0.90 us` / `3.60 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.08 ms`** (`8.38 MB` RSS) | **`1.32 ms`** (`6.82 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`2.962 ms`** (`83.66 us` in-mem) | **`8.624 ms`** (`205.90 us` in-mem) | **23.8x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.30 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`144,535 req/s`** | **`6.92 us/req`** | **`110.7 ms`** | **`1.70x` faster than `Bun.serve` / `2.58x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`173,242 req/s`** | **`5.77 us/req`** | **`92.4 ms`** | **`2.04x` faster than `Bun.serve` / `3.09x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `88,425 req/s` | `11.31 us/req` | `180.9 ms` | `1.04x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `85,096 req/s` | `11.75 us/req` | `188.0 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v27.0.0-alpha.0.1.1`, V8)** | `56,019 req/s` | `17.85 us/req` | `285.6 ms` | `0.66x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v27.0.0-alpha.0.1.1` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.346 ms`** (`4.71 ms` Min) | **`5.836 ms`** | **`0.867 ms`** | `5.569 ms` (`-4.0%`) | `14.956 ms` | `35.523 ms` | `53.660 ms` | **`2.80x Bun` (`17.25x` Warm) / `10.04x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`11.682 ms`** (`11.03 ms` Min) | **`12.099 ms`** | **`3.296 ms`** | `13.946 ms` (`-16.2%`) | `22.847 ms` | `53.576 ms` | `66.108 ms` | **`1.96x Bun` (`6.93x` Warm) / `5.66x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.335 ms`** (`5.83 ms` Min) | **`6.719 ms`** | **`1.113 ms`** | `6.628 ms` (`-4.4%`) | `15.552 ms` | `45.270 ms` | `56.245 ms` | **`2.45x Bun` (`13.97x` Warm) / `8.88x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.435 ms`** (`5.89 ms` Min) | **`6.990 ms`** | **`1.401 ms`** | `7.738 ms` (`-16.8%`) | `16.264 ms` | `42.672 ms` | `57.397 ms` | **`2.53x Bun` (`11.61x` Warm) / `8.92x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.038 ms`** (`8.61 ms` Min) | **`9.568 ms`** | **`4.604 ms`** | `9.804 ms` (`-7.8%`) | `15.807 ms` | `45.080 ms` | `57.385 ms` | **`1.75x Bun` (`3.43x` Warm) / `6.35x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`11.307 ms`** (`10.68 ms` Min) | **`11.400 ms`** | **`5.398 ms`** | `11.261 ms` (`0.4%`) | `19.459 ms` | `48.708 ms` | `58.341 ms` | **`1.72x Bun` (`3.60x` Warm) / `5.16x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.050 ms`** (`7.46 ms` Min) | **`8.589 ms`** | **`3.816 ms`** | `7.995 ms` (`0.7%`) | `14.100 ms` | `40.883 ms` | `55.787 ms` | **`1.75x Bun` (`3.69x` Warm) / `6.93x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.370 ms`** (`5.80 ms` Min) | **`6.833 ms`** | **`1.184 ms`** | `6.540 ms` (`-2.6%`) | `17.147 ms` | `45.556 ms` | `58.027 ms` | **`2.69x Bun` (`14.48x` Warm) / `9.11x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.118 ms`** (`12.43 ms` Min) | **`13.863 ms`** | **`6.707 ms`** | `13.564 ms` (`-3.3%`) | `15.586 ms` | `49.710 ms` | `81.497 ms` | **`1.19x Bun` (`2.32x` Warm) / `6.21x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.485 ms`** (`9.71 ms` Min) | **`11.000 ms`** | **`3.815 ms`** | `10.336 ms` (`1.4%`) | `16.141 ms` | `48.479 ms` | `84.634 ms` | **`1.54x Bun` (`4.23x` Warm) / `8.07x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.111 ms`** (`8.52 ms` Min) | **`9.949 ms`** | **`3.311 ms`** | `9.266 ms` (`-1.7%`) | `14.471 ms` | `47.990 ms` | `85.833 ms` | **`1.59x Bun` (`4.37x` Warm) / `9.42x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`14.049 ms`** (`13.09 ms` Min) | **`14.589 ms`** | **`7.222 ms`** | `13.404 ms` (`4.8%`) | `16.310 ms` | `49.681 ms` | `85.937 ms` | **`1.16x Bun` (`2.26x` Warm) / `6.12x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.859 ms`** (`9.88 ms` Min) | **`11.815 ms`** | **`3.809 ms`** | `10.143 ms` (`7.1%`) | `20.813 ms` | `52.876 ms` | `107.290 ms` | **`1.92x Bun` (`5.46x` Warm) / `9.88x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.668 ms`** (`12.44 ms` Min) | **`14.244 ms`** | **`8.222 ms`** | `12.938 ms` (`5.6%`) | `22.486 ms` | `52.932 ms` | `104.999 ms` | **`1.65x Bun` (`2.73x` Warm) / `7.68x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`12.787 ms`** (`11.36 ms` Min) | **`13.726 ms`** | **`3.988 ms`** | `12.200 ms` (`4.8%`) | `26.250 ms` | `67.139 ms` | `80.151 ms` | **`2.05x Bun` (`6.58x` Warm) / `6.27x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.766 ms`** (`6.32 ms` Min) | **`7.218 ms`** | **`1.268 ms`** | `6.793 ms` (`-0.4%`) | `16.932 ms` | `46.444 ms` | `62.236 ms` | **`2.50x Bun` (`13.35x` Warm) / `9.20x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.542 ms`** (`12.82 ms` Min) | **`13.974 ms`** | **`5.806 ms`** | `13.888 ms` (`-2.5%`) | `23.786 ms` | `54.704 ms` | `107.509 ms` | **`1.76x Bun` (`4.10x` Warm) / `7.94x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.402 ms`** (`28.21 ms` Min) | **`31.195 ms`** | **`17.500 ms`** | `29.681 ms` (`-0.9%`) | `34.755 ms` | `71.836 ms` | `75.515 ms` | **`1.18x Bun` (`1.99x` Warm) / `2.57x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.629 ms`** (`8.08 ms` Min) | **`9.793 ms`** | **`1.497 ms`** | `8.877 ms` (`-2.8%`) | `14.741 ms` | `46.062 ms` | `84.243 ms` | **`1.71x Bun` (`9.85x` Warm) / `9.76x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.504 ms`** (`8.65 ms` Min) | **`9.600 ms`** | **`0.424 ms`** | `9.370 ms` (`1.4%`) | `23.214 ms` | `55.716 ms` | `70.119 ms` | **`2.44x Bun` (`54.75x` Warm) / `7.38x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`11.465 ms`** (`8.96 ms` Min) | **`10.080 ms`** | **`2.186 ms`** | `9.624 ms` (`19.1%`) | `21.712 ms` | `52.463 ms` | `121.135 ms` | **`2.15x Bun` (`9.93x` Warm) / `12.02x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`33.630 ms`** (`32.63 ms` Min) | **`34.855 ms`** | **`16.744 ms`** | `33.917 ms` (`-0.8%`) | `58.033 ms` | `117.052 ms` | `96.340 ms` | **`1.73x Bun` (`3.47x` Warm) / `2.86x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.352 ms`** (`13.43 ms` Min) | **`15.187 ms`** | **`1.451 ms`** | `14.394 ms` (`-0.3%`) | `22.738 ms` | `42.276 ms` | `60.425 ms` | **`1.58x Bun` (`15.67x` Warm) / `4.21x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.361 ms`** (`7.05 ms` Min) | **`7.718 ms`** | **`1.413 ms`** | `7.379 ms` (`-0.2%`) | `19.728 ms` | `43.740 ms` | `62.077 ms` | **`2.68x Bun` (`13.96x` Warm) / `8.43x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.620 ms`** (`16.82 ms` Min) | **`17.986 ms`** | **`5.122 ms`** | `17.968 ms` (`-1.9%`) | `21.019 ms` | `53.793 ms` | `90.008 ms` | **`1.19x Bun` (`4.10x` Warm) / `5.11x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`16.100 ms`** (`15.25 ms` Min) | **`16.278 ms`** | **`8.768 ms`** | `16.115 ms` (`-0.1%`) | `20.176 ms` | `46.748 ms` | `84.257 ms` | **`1.25x Bun` (`2.30x` Warm) / `5.23x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.015 ms`** (`13.47 ms` Min) | **`15.367 ms`** | **`0.974 ms`** | `14.094 ms` (`-0.6%`) | `36.103 ms` | `52.292 ms` | `80.139 ms` | **`2.58x Bun` (`37.07x` Warm) / `5.72x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`30.175 ms`** (`28.44 ms` Min) | **`30.779 ms`** | **`13.842 ms`** | `29.156 ms` (`3.5%`) | `49.406 ms` | `72.051 ms` | `109.528 ms` | **`1.64x Bun` (`3.57x` Warm) / `3.63x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`30.298 ms`** (`28.74 ms` Min) | **`30.158 ms`** | **`12.547 ms`** | `28.894 ms` (`4.9%`) | `31.655 ms` | `72.545 ms` | `81.645 ms` | **`1.05x Bun` (`2.52x` Warm) / `2.71x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.820 ms`** (`15.78 ms` Min) | **`18.211 ms`** | **`2.130 ms`** | `16.969 ms` (`-0.9%`) | `20.099 ms` | `44.965 ms` | `61.702 ms` | **`1.19x Bun` (`9.44x` Warm) / `3.67x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.784 ms`** (`11.93 ms` Min) | **`13.475 ms`** | **`4.285 ms`** | `12.643 ms` (`1.1%`) | `17.885 ms` | `51.391 ms` | `84.427 ms` | **`1.40x Bun` (`4.17x` Warm) / `6.60x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`15.664 ms`** (`14.99 ms` Min) | **`17.057 ms`** | **`1.850 ms`** | `15.041 ms` (`4.1%`) | `20.635 ms` | `45.402 ms` | `65.124 ms` | **`1.32x Bun` (`11.15x` Warm) / `4.16x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.016 ms`** (`8.47 ms` Min) | **`9.804 ms`** | **`2.396 ms`** | `9.180 ms` (`-1.8%`) | `25.283 ms` | `67.590 ms` | `79.781 ms` | **`2.80x Bun` (`10.55x` Warm) / `8.85x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v27.0.0-alpha.0.1.1`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,464 KB (14.13 MB)** | 38,480 KB (37.58 MB) | 47,608 KB (46.49 MB) | 70,116 KB (68.47 MB) | **4.85x less than Node / 2.66x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,592 KB (14.25 MB)** | 39,808 KB (38.88 MB) | 50,804 KB (49.61 MB) | 71,780 KB (70.10 MB) | **4.92x less than Node / 2.73x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,104 KB (14.75 MB)** | 39,872 KB (38.94 MB) | 50,664 KB (49.48 MB) | 91,880 KB (89.73 MB) | **6.08x less than Node / 2.64x less than Bun** |
| **App 22: Workers + Sockets** | **23,552 KB (23.00 MB)** | 47,308 KB (46.20 MB) | 63,404 KB (61.92 MB) | 90,736 KB (88.61 MB) | **3.85x less than Node / 2.01x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,200 KB (18.75 MB)** | 38,016 KB (37.13 MB) | 48,248 KB (47.12 MB) | 78,176 KB (76.34 MB) | **4.07x less than Node / 1.98x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,344 KB (39.40 MB) | 50,040 KB (48.87 MB) | 87,404 KB (85.36 MB) | **4.88x less than Node / 2.25x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,232 KB (14.88 MB)** | 40,960 KB (40.00 MB) | 48,756 KB (47.61 MB) | 86,384 KB (84.36 MB) | **5.67x less than Node / 2.69x less than Bun** |
| **App 24: WASM + SSR** | **14,848 KB (14.50 MB)** | 38,272 KB (37.38 MB) | 48,792 KB (47.65 MB) | 78,692 KB (76.85 MB) | **5.30x less than Node / 2.58x less than Bun** |
| **FW 3: Express node:http** | **15,488 KB (15.13 MB)** | 41,344 KB (40.38 MB) | 46,816 KB (45.72 MB) | 79,696 KB (77.83 MB) | **5.15x less than Node / 2.67x less than Bun** |
| **01-tot-autonomous-sre-agent** | **20,992 KB (20.50 MB)** | 41,856 KB (40.88 MB) | 53,364 KB (52.11 MB) | 81,164 KB (79.26 MB) | **3.87x less than Node / 1.99x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,176 KB (17.75 MB)** | 37,504 KB (36.63 MB) | 47,144 KB (46.04 MB) | 78,056 KB (76.23 MB) | **4.29x less than Node / 2.06x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,488 KB (15.13 MB)** | 37,632 KB (36.75 MB) | 49,928 KB (48.76 MB) | 87,272 KB (85.23 MB) | **5.63x less than Node / 2.43x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **20,096 KB (19.63 MB)** | 39,424 KB (38.50 MB) | 49,648 KB (48.48 MB) | 78,824 KB (76.98 MB) | **3.92x less than Node / 1.96x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,592 KB (14.25 MB)** | 39,040 KB (38.13 MB) | 49,012 KB (47.86 MB) | 78,564 KB (76.72 MB) | **5.38x less than Node / 2.68x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **23,040 KB (22.50 MB)** | 49,024 KB (47.88 MB) | 56,440 KB (55.12 MB) | 84,848 KB (82.86 MB) | **3.68x less than Node / 2.13x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`582.06 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`56.10 us`** total (`1.93 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
