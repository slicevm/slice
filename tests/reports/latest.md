# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.16.1` (Commit `c2d644d`)
* **Generated Timestamp (UTC):** `2026-12-07T21:35:54Z`
* **Archive File:** [`tests/reports/bench_v0.16.1_20261207_213554Z_c2d644d.md`](./bench_v0.16.1_20261207_213554Z_c2d644d.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.16.1` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.82 us` / `1.05 us` / `1.91 us`** | **`0.80 us` / `0.90 us` / `3.50 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.23 ms`** (`8.62 MB` RSS) | **`1.29 ms`** (`6.89 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`2.993 ms`** (`110.44 us` in-mem) | **`8.003 ms`** (`137.30 us` in-mem) | **23.5x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.33 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`157,857 req/s`** | **`6.33 us/req`** | **`101.4 ms`** | **`1.50x` faster than `Bun.serve` / `2.90x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`160,642 req/s`** | **`6.23 us/req`** | **`99.6 ms`** | **`1.53x` faster than `Bun.serve` / `2.95x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `91,976 req/s` | `10.87 us/req` | `174.0 ms` | `0.87x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `105,158 req/s` | `9.51 us/req` | `152.2 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `54,453 req/s` | `18.36 us/req` | `293.8 ms` | `0.52x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.184 ms`** (`4.63 ms` Min) | **`5.826 ms`** | **`0.764 ms`** | `5.572 ms` (`-7.0%`) | `14.336 ms` | `37.771 ms` | `55.733 ms` | **`2.77x Bun` (`18.76x` Warm) / `10.75x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`12.222 ms`** (`10.97 ms` Min) | **`11.843 ms`** | **`3.387 ms`** | `12.232 ms` (`-0.1%`) | `21.945 ms` | `51.078 ms` | `69.170 ms` | **`1.85x Bun` (`6.48x` Warm) / `5.84x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.110 ms`** (`5.76 ms` Min) | **`6.678 ms`** | **`1.089 ms`** | `6.109 ms` (`0.0%`) | `14.685 ms` | `42.637 ms` | `59.377 ms` | **`2.40x Bun` (`13.48x` Warm) / `9.72x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.364 ms`** (`6.04 ms` Min) | **`6.768 ms`** | **`1.482 ms`** | `6.038 ms` (`5.4%`) | `15.744 ms` | `41.078 ms` | `59.849 ms` | **`2.47x Bun` (`10.62x` Warm) / `9.40x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`8.984 ms`** (`8.20 ms` Min) | **`9.308 ms`** | **`4.352 ms`** | `8.716 ms` (`3.1%`) | `15.713 ms` | `44.926 ms` | `60.329 ms` | **`1.75x Bun` (`3.61x` Warm) / `6.72x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`10.800 ms`** (`9.94 ms` Min) | **`11.240 ms`** | **`4.865 ms`** | `10.449 ms` (`3.4%`) | `17.956 ms` | `46.086 ms` | `66.116 ms` | **`1.66x Bun` (`3.69x` Warm) / `6.12x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`7.804 ms`** (`7.29 ms` Min) | **`8.676 ms`** | **`3.518 ms`** | `7.371 ms` (`5.9%`) | `14.096 ms` | `39.898 ms` | `59.189 ms` | **`1.81x Bun` (`4.01x` Warm) / `7.58x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.327 ms`** (`5.96 ms` Min) | **`6.787 ms`** | **`1.200 ms`** | `6.182 ms` (`2.3%`) | `16.739 ms` | `45.542 ms` | `62.108 ms` | **`2.65x Bun` (`13.95x` Warm) / `9.82x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`12.722 ms`** (`12.19 ms` Min) | **`13.285 ms`** | **`6.736 ms`** | `12.596 ms` (`1.0%`) | `14.567 ms` | `46.231 ms` | `87.640 ms` | **`1.15x Bun` (`2.16x` Warm) / `6.89x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.041 ms`** (`9.29 ms` Min) | **`10.400 ms`** | **`4.009 ms`** | `10.033 ms` (`0.1%`) | `15.663 ms` | `47.545 ms` | `83.147 ms` | **`1.56x Bun` (`3.91x` Warm) / `8.28x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`8.795 ms`** (`8.24 ms` Min) | **`9.394 ms`** | **`2.986 ms`** | `8.356 ms` (`5.3%`) | `14.335 ms` | `48.222 ms` | `85.219 ms` | **`1.63x Bun` (`4.80x` Warm) / `9.69x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.369 ms`** (`12.80 ms` Min) | **`15.583 ms`** | **`6.716 ms`** | `12.764 ms` (`4.7%`) | `16.703 ms` | `49.167 ms` | `87.655 ms` | **`1.25x Bun` (`2.49x` Warm) / `6.56x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.918 ms`** (`9.79 ms` Min) | **`10.634 ms`** | **`3.751 ms`** | `9.702 ms` (`12.5%`) | `20.670 ms` | `50.344 ms` | `107.852 ms` | **`1.94x Bun` (`5.51x` Warm) / `10.14x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.289 ms`** (`12.33 ms` Min) | **`14.764 ms`** | **`6.782 ms`** | `12.327 ms` (`7.8%`) | `22.145 ms` | `52.706 ms` | `101.806 ms` | **`1.67x Bun` (`3.27x` Warm) / `7.66x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.560 ms`** (`10.59 ms` Min) | **`11.868 ms`** | **`3.589 ms`** | `11.602 ms` (`-0.4%`) | `25.330 ms` | `65.282 ms` | `85.108 ms` | **`2.19x Bun` (`7.06x` Warm) / `7.36x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.753 ms`** (`6.10 ms` Min) | **`7.166 ms`** | **`1.254 ms`** | `6.435 ms` (`4.9%`) | `15.625 ms` | `45.169 ms` | `62.821 ms` | **`2.31x Bun` (`12.46x` Warm) / `9.30x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.357 ms`** (`12.84 ms` Min) | **`14.130 ms`** | **`5.737 ms`** | `12.986 ms` (`2.9%`) | `23.329 ms` | `54.370 ms` | `109.825 ms` | **`1.75x Bun` (`4.07x` Warm) / `8.22x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`30.232 ms`** (`27.49 ms` Min) | **`29.442 ms`** | **`16.830 ms`** | `27.981 ms` (`8.0%`) | `33.834 ms` | `70.627 ms` | `78.862 ms` | **`1.15x Bun` (`2.01x` Warm) / `2.68x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.531 ms`** (`7.98 ms` Min) | **`8.809 ms`** | **`1.435 ms`** | `8.225 ms` (`3.7%`) | `14.573 ms` | `45.192 ms` | `86.605 ms` | **`1.71x Bun` (`10.16x` Warm) / `10.15x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.075 ms`** (`8.67 ms` Min) | **`12.772 ms`** | **`0.415 ms`** | `8.635 ms` (`5.1%`) | `23.022 ms` | `52.731 ms` | `73.142 ms` | **`2.54x Bun` (`55.47x` Warm) / `8.06x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.088 ms`** (`8.43 ms` Min) | **`9.401 ms`** | **`2.059 ms`** | `8.985 ms` (`1.1%`) | `20.071 ms` | `49.570 ms` | `114.203 ms` | **`2.21x Bun` (`9.75x` Warm) / `12.57x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`33.726 ms`** (`32.23 ms` Min) | **`36.131 ms`** | **`15.647 ms`** | `32.736 ms` (`3.0%`) | `56.546 ms` | `113.299 ms` | `101.793 ms` | **`1.68x Bun` (`3.61x` Warm) / `3.02x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`13.932 ms`** (`13.31 ms` Min) | **`14.336 ms`** | **`1.407 ms`** | `13.843 ms` (`0.6%`) | `22.655 ms` | `43.638 ms` | `60.928 ms` | **`1.63x Bun` (`16.10x` Warm) / `4.37x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.147 ms`** (`6.68 ms` Min) | **`7.875 ms`** | **`1.444 ms`** | `6.856 ms` (`4.2%`) | `19.916 ms` | `43.245 ms` | `64.310 ms` | **`2.79x Bun` (`13.79x` Warm) / `9.00x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.782 ms`** (`16.79 ms` Min) | **`17.809 ms`** | **`4.882 ms`** | `19.585 ms` (`-9.2%`) | `20.981 ms` | `51.738 ms` | `93.892 ms` | **`1.18x Bun` (`4.30x` Warm) / `5.28x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`15.440 ms`** (`14.84 ms` Min) | **`17.462 ms`** | **`8.970 ms`** | `14.914 ms` (`3.5%`) | `19.639 ms` | `45.268 ms` | `84.546 ms` | **`1.27x Bun` (`2.19x` Warm) / `5.48x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`13.993 ms`** (`13.29 ms` Min) | **`14.416 ms`** | **`0.842 ms`** | `13.589 ms` (`3.0%`) | `34.191 ms` | `49.426 ms` | `81.932 ms` | **`2.44x Bun` (`40.61x` Warm) / `5.86x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`28.510 ms`** (`27.70 ms` Min) | **`29.583 ms`** | **`13.597 ms`** | `27.417 ms` (`4.0%`) | `44.050 ms` | `67.270 ms` | `107.830 ms` | **`1.55x Bun` (`3.24x` Warm) / `3.78x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`28.559 ms`** (`27.21 ms` Min) | **`28.484 ms`** | **`11.588 ms`** | `32.264 ms` (`-11.5%`) | `30.219 ms` | `70.955 ms` | `85.264 ms` | **`1.06x Bun` (`2.61x` Warm) / `2.99x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.235 ms`** (`15.57 ms` Min) | **`17.024 ms`** | **`2.115 ms`** | `15.816 ms` (`2.6%`) | `16.966 ms` | `44.858 ms` | `64.401 ms` | **`1.05x Bun` (`8.02x` Warm) / `3.97x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.786 ms`** (`11.90 ms` Min) | **`13.313 ms`** | **`4.628 ms`** | `11.834 ms` (`8.0%`) | `17.282 ms` | `46.408 ms` | `87.013 ms` | **`1.35x Bun` (`3.73x` Warm) / `6.81x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.768 ms`** (`14.04 ms` Min) | **`15.277 ms`** | **`1.822 ms`** | `14.295 ms` (`3.3%`) | `19.699 ms` | `42.799 ms` | `65.704 ms` | **`1.33x Bun` (`10.81x` Warm) / `4.45x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.376 ms`** (`8.75 ms` Min) | **`9.723 ms`** | **`2.494 ms`** | `8.172 ms` (`14.7%`) | `21.105 ms` | `62.124 ms` | `80.329 ms` | **`2.25x Bun` (`8.46x` Warm) / `8.57x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,208 KB (13.88 MB)** | 38,912 KB (38.00 MB) | 47,432 KB (46.32 MB) | 71,436 KB (69.76 MB) | **5.03x less than Node / 2.74x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,592 KB (14.25 MB)** | 40,064 KB (39.13 MB) | 50,844 KB (49.65 MB) | 72,964 KB (71.25 MB) | **5.00x less than Node / 2.75x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,360 KB (15.00 MB)** | 37,756 KB (36.87 MB) | 51,420 KB (50.21 MB) | 93,064 KB (90.88 MB) | **6.06x less than Node / 2.46x less than Bun** |
| **App 22: Workers + Sockets** | **23,680 KB (23.13 MB)** | 47,312 KB (46.20 MB) | 63,828 KB (62.33 MB) | 92,924 KB (90.75 MB) | **3.92x less than Node / 2.00x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,456 KB (19.00 MB)** | 37,888 KB (37.00 MB) | 48,480 KB (47.34 MB) | 79,200 KB (77.34 MB) | **4.07x less than Node / 1.95x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,792 KB (17.38 MB)** | 40,704 KB (39.75 MB) | 50,548 KB (49.36 MB) | 83,212 KB (81.26 MB) | **4.68x less than Node / 2.29x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,232 KB (14.88 MB)** | 40,960 KB (40.00 MB) | 48,880 KB (47.73 MB) | 81,932 KB (80.01 MB) | **5.38x less than Node / 2.69x less than Bun** |
| **App 24: WASM + SSR** | **14,976 KB (14.63 MB)** | 38,144 KB (37.25 MB) | 48,800 KB (47.66 MB) | 80,264 KB (78.38 MB) | **5.36x less than Node / 2.55x less than Bun** |
| **FW 3: Express node:http** | **15,616 KB (15.25 MB)** | 41,344 KB (40.38 MB) | 47,212 KB (46.11 MB) | 81,036 KB (79.14 MB) | **5.19x less than Node / 2.65x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,248 KB (20.75 MB)** | 41,600 KB (40.63 MB) | 52,816 KB (51.58 MB) | 83,208 KB (81.26 MB) | **3.92x less than Node / 1.96x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,432 KB (18.00 MB)** | 37,376 KB (36.50 MB) | 47,140 KB (46.04 MB) | 78,732 KB (76.89 MB) | **4.27x less than Node / 2.03x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,432 KB (15.07 MB)** | 37,632 KB (36.75 MB) | 49,828 KB (48.66 MB) | 88,076 KB (86.01 MB) | **5.71x less than Node / 2.44x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,840 KB (19.38 MB)** | 39,296 KB (38.38 MB) | 49,808 KB (48.64 MB) | 77,960 KB (76.13 MB) | **3.93x less than Node / 1.98x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,720 KB (14.38 MB)** | 38,912 KB (38.00 MB) | 49,396 KB (48.24 MB) | 80,268 KB (78.39 MB) | **5.45x less than Node / 2.64x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,912 KB (22.38 MB)** | 49,664 KB (48.50 MB) | 56,148 KB (54.83 MB) | 85,520 KB (83.52 MB) | **3.73x less than Node / 2.17x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`551.74 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`54.04 us`** total (`1.84 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
