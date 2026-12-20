# SliceVM - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.18.1` (Commit `5c7b890`)
* **Generated Timestamp (UTC):** `2026-12-20T20:01:59Z`
* **Archive File:** [`tests/reports/bench_v0.18.1_20261220_200159Z_5c7b890.md`](./bench_v0.18.1_20261220_200159Z_5c7b890.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.18.1` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.65 us` / `0.69 us` / `1.27 us`** | **`0.60 us` / `0.70 us` / `2.70 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`0.88 ms`** (`9.12 MB` RSS) | **`1.31 ms`** (`6.83 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`2.979 ms`** (`79.61 us` in-mem) | **`9.966 ms`** (`137.90 us` in-mem) | **23.6x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.44 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`182,776 req/s`** | **`5.47 us/req`** | **`87.5 ms`** | **`1.88x` faster than `Bun.serve` / `3.02x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`168,504 req/s`** | **`5.93 us/req`** | **`95.0 ms`** | **`1.74x` faster than `Bun.serve` / `2.78x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `96,853 req/s` | `10.32 us/req` | `165.2 ms` | `1.00x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `97,092 req/s` | `10.30 us/req` | `164.8 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `60,620 req/s` | `16.50 us/req` | `263.9 ms` | `0.62x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.547 ms`** (`5.08 ms` Min) | **`6.301 ms`** | **`0.828 ms`** | `5.423 ms` (`2.3%`) | `15.820 ms` | `38.826 ms` | `62.125 ms` | **`2.85x Bun` (`19.11x` Warm) / `11.20x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`12.074 ms`** (`10.93 ms` Min) | **`12.257 ms`** | **`3.541 ms`** | `12.428 ms` (`-2.8%`) | `24.674 ms` | `55.038 ms` | `73.367 ms` | **`2.04x Bun` (`6.97x` Warm) / `6.08x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.254 ms`** (`5.79 ms` Min) | **`6.928 ms`** | **`1.162 ms`** | `7.535 ms` (`-17.0%`) | `15.283 ms` | `44.945 ms` | `62.981 ms` | **`2.44x Bun` (`13.15x` Warm) / `10.07x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.488 ms`** (`6.17 ms` Min) | **`7.042 ms`** | **`1.571 ms`** | `6.562 ms` (`-1.1%`) | `16.984 ms` | `43.714 ms` | `63.576 ms` | **`2.62x Bun` (`10.81x` Warm) / `9.80x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.036 ms`** (`8.57 ms` Min) | **`9.448 ms`** | **`4.834 ms`** | `9.626 ms` (`-6.1%`) | `15.959 ms` | `44.891 ms` | `64.549 ms` | **`1.77x Bun` (`3.30x` Warm) / `7.14x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`10.808 ms`** (`10.19 ms` Min) | **`12.630 ms`** | **`5.183 ms`** | `11.847 ms` (`-8.8%`) | `21.364 ms` | `51.114 ms` | `66.623 ms` | **`1.98x Bun` (`4.12x` Warm) / `6.16x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.122 ms`** (`7.45 ms` Min) | **`8.653 ms`** | **`3.777 ms`** | `7.917 ms` (`2.6%`) | `14.767 ms` | `41.137 ms` | `61.761 ms` | **`1.82x Bun` (`3.91x` Warm) / `7.60x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.319 ms`** (`5.99 ms` Min) | **`6.848 ms`** | **`1.394 ms`** | `6.460 ms` (`-2.2%`) | `17.089 ms` | `47.146 ms` | `69.794 ms` | **`2.70x Bun` (`12.26x` Warm) / `11.05x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.349 ms`** (`12.51 ms` Min) | **`14.574 ms`** | **`7.033 ms`** | `13.449 ms` (`-0.7%`) | `15.360 ms` | `48.617 ms` | `87.891 ms` | **`1.15x Bun` (`2.18x` Warm) / `6.58x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.272 ms`** (`9.64 ms` Min) | **`10.762 ms`** | **`3.949 ms`** | `10.612 ms` (`-3.2%`) | `15.906 ms` | `52.236 ms` | `99.369 ms` | **`1.55x Bun` (`4.03x` Warm) / `9.67x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.527 ms`** (`8.79 ms` Min) | **`11.019 ms`** | **`2.983 ms`** | `11.782 ms` (`-19.1%`) | `15.320 ms` | `51.229 ms` | `91.800 ms` | **`1.61x Bun` (`5.14x` Warm) / `9.64x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.960 ms`** (`13.03 ms` Min) | **`14.581 ms`** | **`6.978 ms`** | `13.506 ms` (`3.4%`) | `17.254 ms` | `50.680 ms` | `97.988 ms` | **`1.24x Bun` (`2.47x` Warm) / `7.02x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.507 ms`** (`9.98 ms` Min) | **`11.050 ms`** | **`3.519 ms`** | `10.911 ms` (`-3.7%`) | `22.470 ms` | `53.706 ms` | `116.621 ms` | **`2.14x Bun` (`6.39x` Warm) / `11.10x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.603 ms`** (`12.94 ms` Min) | **`14.316 ms`** | **`7.513 ms`** | `13.135 ms` (`3.6%`) | `24.396 ms` | `59.302 ms` | `121.403 ms` | **`1.79x Bun` (`3.25x` Warm) / `8.92x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`13.638 ms`** (`11.79 ms` Min) | **`13.145 ms`** | **`3.895 ms`** | `11.970 ms` (`13.9%`) | `29.272 ms` | `71.331 ms` | `92.894 ms` | **`2.23x Bun` (`7.52x` Warm) / `7.07x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`7.101 ms`** (`6.48 ms` Min) | **`7.738 ms`** | **`1.255 ms`** | `6.747 ms` (`5.2%`) | `16.921 ms` | `50.765 ms` | `75.928 ms` | **`2.38x Bun` (`13.48x` Warm) / `10.69x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`15.350 ms`** (`14.27 ms` Min) | **`18.160 ms`** | **`6.390 ms`** | `13.464 ms` (`14.0%`) | `25.169 ms` | `57.089 ms` | `113.851 ms` | **`1.64x Bun` (`3.94x` Warm) / `7.42x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.252 ms`** (`9.11 ms` Min) | **`30.268 ms`** | **`17.548 ms`** | `32.103 ms` (`-8.9%`) | `36.469 ms` | `72.944 ms` | `84.408 ms` | **`1.25x Bun` (`2.08x` Warm) / `2.89x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.630 ms`** (`8.22 ms` Min) | **`9.085 ms`** | **`1.516 ms`** | `9.214 ms` (`-6.3%`) | `14.862 ms` | `45.970 ms` | `88.467 ms` | **`1.72x Bun` (`9.80x` Warm) / `10.25x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.365 ms`** (`8.80 ms` Min) | **`10.032 ms`** | **`0.403 ms`** | `11.183 ms` (`-16.3%`) | `27.869 ms` | `57.706 ms` | `75.593 ms` | **`2.98x Bun` (`69.15x` Warm) / `8.07x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`10.223 ms`** (`8.97 ms` Min) | **`9.753 ms`** | **`2.390 ms`** | `9.603 ms` (`6.5%`) | `22.325 ms` | `52.009 ms` | `119.945 ms` | **`2.29x Bun` (`9.34x` Warm) / `12.30x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`37.132 ms`** (`33.23 ms` Min) | **`34.810 ms`** | **`16.584 ms`** | `34.697 ms` (`7.0%`) | `60.048 ms` | `114.694 ms` | `105.058 ms` | **`1.73x Bun` (`3.62x` Warm) / `3.02x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.295 ms`** (`13.52 ms` Min) | **`14.620 ms`** | **`1.526 ms`** | `14.466 ms` (`-1.2%`) | `21.841 ms` | `43.516 ms` | `74.955 ms` | **`1.53x Bun` (`14.31x` Warm) / `5.24x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.336 ms`** (`6.76 ms` Min) | **`7.805 ms`** | **`1.519 ms`** | `7.626 ms` (`-3.8%`) | `21.579 ms` | `46.027 ms` | `68.749 ms` | **`2.94x Bun` (`14.21x` Warm) / `9.37x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.845 ms`** (`17.19 ms` Min) | **`18.909 ms`** | **`5.277 ms`** | `18.154 ms` (`-1.7%`) | `22.942 ms` | `54.305 ms` | `103.267 ms` | **`1.29x Bun` (`4.35x` Warm) / `5.79x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`16.831 ms`** (`15.57 ms` Min) | **`16.622 ms`** | **`8.997 ms`** | `15.742 ms` (`6.9%`) | `20.844 ms` | `50.365 ms` | `94.984 ms` | **`1.25x Bun` (`2.32x` Warm) / `5.71x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.495 ms`** (`13.81 ms` Min) | **`15.422 ms`** | **`0.884 ms`** | `13.910 ms` (`4.2%`) | `37.928 ms` | `54.009 ms` | `92.578 ms` | **`2.62x Bun` (`42.90x` Warm) / `6.39x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`33.795 ms`** (`29.47 ms` Min) | **`42.445 ms`** | **`13.420 ms`** | `29.600 ms` (`14.2%`) | `49.262 ms` | `72.346 ms` | `123.733 ms` | **`1.46x Bun` (`3.67x` Warm) / `3.66x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`30.292 ms`** (`27.94 ms` Min) | **`29.585 ms`** | **`11.862 ms`** | `29.945 ms` (`1.2%`) | `31.262 ms` | `72.739 ms` | `90.485 ms` | **`1.06x Bun` (`2.64x` Warm) / `3.06x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.578 ms`** (`15.98 ms` Min) | **`17.396 ms`** | **`2.041 ms`** | `16.467 ms` (`0.7%`) | `17.750 ms` | `44.953 ms` | `65.347 ms` | **`1.07x Bun` (`8.70x` Warm) / `3.94x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.470 ms`** (`11.93 ms` Min) | **`15.809 ms`** | **`4.631 ms`** | `12.349 ms` (`1.0%`) | `17.994 ms` | `48.386 ms` | `85.096 ms` | **`1.44x Bun` (`3.89x` Warm) / `6.82x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.988 ms`** (`13.98 ms` Min) | **`15.832 ms`** | **`1.773 ms`** | `14.701 ms` (`2.0%`) | `23.237 ms` | `45.548 ms` | `67.283 ms` | **`1.55x Bun` (`13.11x` Warm) / `4.49x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`8.830 ms`** (`8.24 ms` Min) | **`9.243 ms`** | **`2.336 ms`** | `9.143 ms` (`-3.4%`) | `21.256 ms` | `63.881 ms` | `82.928 ms` | **`2.41x Bun` (`9.10x` Warm) / `9.39x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,592 KB (14.25 MB)** | 39,808 KB (38.88 MB) | 47,848 KB (46.73 MB) | 72,332 KB (70.64 MB) | **4.96x less than Node / 2.73x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,848 KB (14.50 MB)** | 40,832 KB (39.88 MB) | 51,056 KB (49.86 MB) | 73,736 KB (72.01 MB) | **4.97x less than Node / 2.75x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,488 KB (15.13 MB)** | 38,596 KB (37.69 MB) | 52,040 KB (50.82 MB) | 95,496 KB (93.26 MB) | **6.17x less than Node / 2.49x less than Bun** |
| **App 22: Workers + Sockets** | **23,936 KB (23.38 MB)** | 48,608 KB (47.47 MB) | 64,324 KB (62.82 MB) | 94,620 KB (92.40 MB) | **3.95x less than Node / 2.03x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,456 KB (19.00 MB)** | 38,912 KB (38.00 MB) | 49,292 KB (48.14 MB) | 80,384 KB (78.50 MB) | **4.13x less than Node / 2.00x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 39,424 KB (38.50 MB) | 50,036 KB (48.86 MB) | 85,008 KB (83.02 MB) | **4.74x less than Node / 2.20x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,360 KB (15.00 MB)** | 41,856 KB (40.88 MB) | 48,920 KB (47.77 MB) | 82,832 KB (80.89 MB) | **5.39x less than Node / 2.73x less than Bun** |
| **App 24: WASM + SSR** | **14,848 KB (14.50 MB)** | 38,912 KB (38.00 MB) | 49,576 KB (48.41 MB) | 79,880 KB (78.01 MB) | **5.38x less than Node / 2.62x less than Bun** |
| **FW 3: Express node:http** | **16,512 KB (16.13 MB)** | 42,368 KB (41.38 MB) | 47,836 KB (46.71 MB) | 83,212 KB (81.26 MB) | **5.04x less than Node / 2.57x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,888 KB (21.38 MB)** | 43,008 KB (42.00 MB) | 53,452 KB (52.20 MB) | 83,836 KB (81.87 MB) | **3.83x less than Node / 1.96x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,688 KB (18.25 MB)** | 38,016 KB (37.13 MB) | 46,796 KB (45.70 MB) | 80,136 KB (78.26 MB) | **4.29x less than Node / 2.03x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,744 KB (15.38 MB)** | 38,784 KB (37.88 MB) | 50,220 KB (49.04 MB) | 88,524 KB (86.45 MB) | **5.62x less than Node / 2.46x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **20,224 KB (19.75 MB)** | 40,448 KB (39.50 MB) | 49,896 KB (48.73 MB) | 79,112 KB (77.26 MB) | **3.91x less than Node / 2.00x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,976 KB (14.63 MB)** | 39,524 KB (38.60 MB) | 49,908 KB (48.74 MB) | 80,780 KB (78.89 MB) | **5.39x less than Node / 2.64x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,784 KB (22.25 MB)** | 50,560 KB (49.38 MB) | 57,280 KB (55.94 MB) | 87,180 KB (85.14 MB) | **3.83x less than Node / 2.22x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`642.37 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`101.06 us`** total (`8.32 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
