# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.16.0` (Commit `66d0e9d`)
* **Generated Timestamp (UTC):** `2026-12-07T05:33:02Z`
* **Archive File:** [`tests/reports/bench_v0.16.0_20261207_053302Z_66d0e9d.md`](./bench_v0.16.0_20261207_053302Z_66d0e9d.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.16.0` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v22.22.3` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v22.22.3`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.83 us` / `0.87 us` / `1.68 us`** | **`0.80 us` / `0.90 us` / `2.00 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.09 ms`** (`8.75 MB` RSS) | **`1.15 ms`** (`6.84 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`2.964 ms`** (`66.28 us` in-mem) | **`7.824 ms`** (`307.30 us` in-mem) | **23.7x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.69 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`129,638 req/s`** | **`7.71 us/req`** | **`123.4 ms`** | **`1.15x` faster than `Bun.serve` / `3.13x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`126,039 req/s`** | **`7.93 us/req`** | **`126.9 ms`** | **`1.12x` faster than `Bun.serve` / `3.04x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `112,224 req/s` | `8.91 us/req` | `142.6 ms` | `1.00x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `112,438 req/s` | `8.89 us/req` | `142.3 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v22.22.3`, V8)** | `41,442 req/s` | `24.13 us/req` | `386.1 ms` | `0.37x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v22.22.3` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.320 ms`** (`4.75 ms` Min) | **`5.791 ms`** | **`0.848 ms`** | `5.346 ms` (`-0.5%`) | `15.080 ms` | `36.218 ms` | `56.956 ms` | **`2.83x Bun` (`17.78x` Warm) / `10.71x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`11.639 ms`** (`11.16 ms` Min) | **`12.267 ms`** | **`3.356 ms`** | `11.682 ms` (`-0.4%`) | `22.454 ms` | `54.271 ms` | `72.438 ms` | **`1.93x Bun` (`6.69x` Warm) / `6.22x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.281 ms`** (`5.96 ms` Min) | **`6.829 ms`** | **`1.181 ms`** | `6.335 ms` (`-0.9%`) | `15.861 ms` | `45.073 ms` | `59.162 ms` | **`2.53x Bun` (`13.43x` Warm) / `9.42x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.491 ms`** (`6.10 ms` Min) | **`6.964 ms`** | **`1.412 ms`** | `6.435 ms` (`0.9%`) | `18.026 ms` | `42.264 ms` | `63.755 ms` | **`2.78x Bun` (`12.77x` Warm) / `9.82x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.323 ms`** (`8.49 ms` Min) | **`9.931 ms`** | **`4.409 ms`** | `9.038 ms` (`3.2%`) | `15.896 ms` | `44.432 ms` | `69.123 ms` | **`1.71x Bun` (`3.61x` Warm) / `7.41x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`10.781 ms`** (`10.10 ms` Min) | **`11.331 ms`** | **`5.526 ms`** | `11.307 ms` (`-4.7%`) | `18.789 ms` | `47.059 ms` | `68.033 ms` | **`1.74x Bun` (`3.40x` Warm) / `6.31x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.384 ms`** (`7.86 ms` Min) | **`8.561 ms`** | **`3.529 ms`** | `8.050 ms` (`4.1%`) | `15.463 ms` | `40.544 ms` | `58.302 ms` | **`1.84x Bun` (`4.38x` Warm) / `6.95x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.225 ms`** (`5.80 ms` Min) | **`6.769 ms`** | **`1.127 ms`** | `6.370 ms` (`-2.3%`) | `16.897 ms` | `46.271 ms` | `61.418 ms` | **`2.71x Bun` (`14.99x` Warm) / `9.87x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`14.035 ms`** (`12.76 ms` Min) | **`14.915 ms`** | **`6.798 ms`** | `13.118 ms` (`7.0%`) | `15.695 ms` | `49.678 ms` | `81.130 ms` | **`1.12x Bun` (`2.31x` Warm) / `5.78x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.139 ms`** (`9.34 ms` Min) | **`10.782 ms`** | **`3.793 ms`** | `10.485 ms` (`-3.3%`) | `15.921 ms` | `48.511 ms` | `82.944 ms` | **`1.57x Bun` (`4.20x` Warm) / `8.18x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.152 ms`** (`8.68 ms` Min) | **`9.763 ms`** | **`3.025 ms`** | `9.111 ms` (`0.5%`) | `15.893 ms` | `50.469 ms` | `84.925 ms` | **`1.74x Bun` (`5.25x` Warm) / `9.28x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.666 ms`** (`12.85 ms` Min) | **`13.786 ms`** | **`6.805 ms`** | `14.049 ms` (`-2.7%`) | `16.256 ms` | `49.266 ms` | `88.900 ms` | **`1.19x Bun` (`2.39x` Warm) / `6.51x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.300 ms`** (`9.64 ms` Min) | **`11.001 ms`** | **`3.346 ms`** | `10.859 ms` (`-5.1%`) | `20.427 ms` | `53.905 ms` | `127.470 ms` | **`1.98x Bun` (`6.10x` Warm) / `12.38x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.120 ms`** (`12.43 ms` Min) | **`13.396 ms`** | **`7.039 ms`** | `13.668 ms` (`-4.0%`) | `23.584 ms` | `52.249 ms` | `121.348 ms` | **`1.80x Bun` (`3.35x` Warm) / `9.25x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.441 ms`** (`10.78 ms` Min) | **`12.078 ms`** | **`3.444 ms`** | `12.787 ms` (`-10.5%`) | `26.251 ms` | `67.753 ms` | `90.596 ms` | **`2.29x Bun` (`7.62x` Warm) / `7.92x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.609 ms`** (`6.20 ms` Min) | **`7.135 ms`** | **`1.223 ms`** | `6.766 ms` (`-2.3%`) | `16.040 ms` | `45.806 ms` | `72.934 ms` | **`2.43x Bun` (`13.12x` Warm) / `11.04x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.280 ms`** (`12.45 ms` Min) | **`13.954 ms`** | **`5.825 ms`** | `13.542 ms` (`-1.9%`) | `23.418 ms` | `57.899 ms` | `128.555 ms` | **`1.76x Bun` (`4.02x` Warm) / `9.68x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.186 ms`** (`28.23 ms` Min) | **`29.527 ms`** | **`17.530 ms`** | `29.402 ms` (`-0.7%`) | `35.562 ms` | `70.119 ms` | `85.069 ms` | **`1.22x Bun` (`2.03x` Warm) / `2.91x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.594 ms`** (`8.13 ms` Min) | **`8.935 ms`** | **`2.007 ms`** | `8.629 ms` (`-0.4%`) | `14.872 ms` | `46.817 ms` | `84.302 ms` | **`1.73x Bun` (`7.41x` Warm) / `9.81x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.239 ms`** (`8.70 ms` Min) | **`9.944 ms`** | **`0.412 ms`** | `9.504 ms` (`-2.8%`) | `23.243 ms` | `55.775 ms` | `76.283 ms` | **`2.52x Bun` (`56.42x` Warm) / `8.26x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.333 ms`** (`8.69 ms` Min) | **`9.870 ms`** | **`2.018 ms`** | `11.465 ms` (`-18.6%`) | `21.250 ms` | `51.435 ms` | `98.802 ms` | **`2.28x Bun` (`10.53x` Warm) / `10.59x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`34.570 ms`** (`32.81 ms` Min) | **`35.203 ms`** | **`15.929 ms`** | `33.630 ms` (`2.8%`) | `57.020 ms` | `114.864 ms` | `144.980 ms` | **`1.65x Bun` (`3.58x` Warm) / `4.19x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.507 ms`** (`13.66 ms` Min) | **`15.273 ms`** | **`1.418 ms`** | `14.352 ms` (`1.1%`) | `22.478 ms` | `41.210 ms` | `62.977 ms` | **`1.55x Bun` (`15.85x` Warm) / `4.34x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.170 ms`** (`6.80 ms` Min) | **`7.691 ms`** | **`1.448 ms`** | `7.361 ms` (`-2.6%`) | `19.781 ms` | `43.068 ms` | `80.213 ms` | **`2.76x Bun` (`13.66x` Warm) / `11.19x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`18.949 ms`** (`17.39 ms` Min) | **`19.775 ms`** | **`5.042 ms`** | `17.620 ms` (`7.5%`) | `21.298 ms` | `53.059 ms` | `94.738 ms` | **`1.12x Bun` (`4.22x` Warm) / `5.00x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`15.889 ms`** (`15.27 ms` Min) | **`16.348 ms`** | **`9.076 ms`** | `16.100 ms` (`-1.3%`) | `20.729 ms` | `51.633 ms` | `82.809 ms` | **`1.30x Bun` (`2.28x` Warm) / `5.21x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.107 ms`** (`13.45 ms` Min) | **`14.565 ms`** | **`0.912 ms`** | `14.015 ms` (`0.7%`) | `35.556 ms` | `50.908 ms` | `77.197 ms` | **`2.52x Bun` (`38.99x` Warm) / `5.47x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.972 ms`** (`28.89 ms` Min) | **`30.632 ms`** | **`13.193 ms`** | `30.175 ms` (`-0.7%`) | `45.088 ms` | `70.337 ms` | `115.912 ms` | **`1.50x Bun` (`3.42x` Warm) / `3.87x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`29.031 ms`** (`27.52 ms` Min) | **`29.273 ms`** | **`12.365 ms`** | `30.298 ms` (`-4.2%`) | `33.056 ms` | `71.888 ms` | `90.840 ms` | **`1.14x Bun` (`2.67x` Warm) / `3.13x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.687 ms`** (`15.64 ms` Min) | **`17.164 ms`** | **`2.060 ms`** | `16.820 ms` (`-0.8%`) | `17.564 ms` | `45.039 ms` | `66.652 ms` | **`1.05x Bun` (`8.53x` Warm) / `3.99x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.271 ms`** (`11.74 ms` Min) | **`12.779 ms`** | **`4.735 ms`** | `12.784 ms` (`-4.0%`) | `17.604 ms` | `47.469 ms` | `82.772 ms` | **`1.43x Bun` (`3.72x` Warm) / `6.75x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.922 ms`** (`14.11 ms` Min) | **`15.219 ms`** | **`1.840 ms`** | `15.664 ms` (`-4.7%`) | `20.134 ms` | `46.513 ms` | `67.051 ms` | **`1.35x Bun` (`10.94x` Warm) / `4.49x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.210 ms`** (`8.54 ms` Min) | **`9.222 ms`** | **`2.349 ms`** | `9.016 ms` (`2.2%`) | `20.891 ms` | `62.911 ms` | `82.809 ms` | **`2.27x Bun` (`8.89x` Warm) / `8.99x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v22.22.3`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,336 KB (14.00 MB)** | 39,292 KB (38.37 MB) | 47,200 KB (46.09 MB) | 77,280 KB (75.47 MB) | **5.39x less than Node / 2.74x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,720 KB (14.38 MB)** | 40,704 KB (39.75 MB) | 51,824 KB (50.61 MB) | 67,212 KB (65.64 MB) | **4.57x less than Node / 2.77x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,104 KB (14.75 MB)** | 38,592 KB (37.69 MB) | 51,468 KB (50.26 MB) | 94,324 KB (92.11 MB) | **6.24x less than Node / 2.56x less than Bun** |
| **App 22: Workers + Sockets** | **23,552 KB (23.00 MB)** | 48,828 KB (47.68 MB) | 64,212 KB (62.71 MB) | 98,272 KB (95.97 MB) | **4.17x less than Node / 2.07x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,712 KB (19.25 MB)** | 39,168 KB (38.25 MB) | 49,688 KB (48.52 MB) | 78,580 KB (76.74 MB) | **3.99x less than Node / 1.99x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 41,336 KB (40.37 MB) | 50,928 KB (49.73 MB) | 87,824 KB (85.77 MB) | **4.90x less than Node / 2.31x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,360 KB (15.00 MB)** | 41,728 KB (40.75 MB) | 48,624 KB (47.48 MB) | 74,128 KB (72.39 MB) | **4.83x less than Node / 2.72x less than Bun** |
| **App 24: WASM + SSR** | **14,592 KB (14.25 MB)** | 40,960 KB (40.00 MB) | 49,264 KB (48.11 MB) | 85,484 KB (83.48 MB) | **5.86x less than Node / 2.81x less than Bun** |
| **FW 3: Express node:http** | **15,872 KB (15.50 MB)** | 42,496 KB (41.50 MB) | 47,724 KB (46.61 MB) | 74,128 KB (72.39 MB) | **4.67x less than Node / 2.68x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,376 KB (20.88 MB)** | 42,368 KB (41.38 MB) | 54,364 KB (53.09 MB) | 84,612 KB (82.63 MB) | **3.96x less than Node / 1.98x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,432 KB (18.00 MB)** | 38,144 KB (37.25 MB) | 47,248 KB (46.14 MB) | 72,072 KB (70.38 MB) | **3.91x less than Node / 2.07x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,744 KB (15.38 MB)** | 38,244 KB (37.35 MB) | 50,508 KB (49.32 MB) | 89,612 KB (87.51 MB) | **5.69x less than Node / 2.43x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,840 KB (19.38 MB)** | 40,448 KB (39.50 MB) | 50,268 KB (49.09 MB) | 71,516 KB (69.84 MB) | **3.60x less than Node / 2.04x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,720 KB (14.38 MB)** | 39,680 KB (38.75 MB) | 50,292 KB (49.11 MB) | 76,552 KB (74.76 MB) | **5.20x less than Node / 2.70x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,912 KB (22.38 MB)** | 50,048 KB (48.88 MB) | 57,192 KB (55.85 MB) | 85,136 KB (83.14 MB) | **3.72x less than Node / 2.18x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`570.31 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`60.23 us`** total (`2.14 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
