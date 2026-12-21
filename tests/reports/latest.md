# SliceVM - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.18.2` (Commit `85fcbbd`)
* **Generated Timestamp (UTC):** `2026-12-21T17:57:10Z`
* **Archive File:** [`tests/reports/bench_v0.18.2_20261221_175710Z_85fcbbd.md`](./bench_v0.18.2_20261221_175710Z_85fcbbd.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.18.2` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.63 us` / `0.66 us` / `1.21 us`** | **`0.60 us` / `1.00 us` / `5.10 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`0.86 ms`** (`8.88 MB` RSS) | **`1.58 ms`** (`6.86 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.046 ms`** (`71.14 us` in-mem) | **`10.778 ms`** (`382.50 us` in-mem) | **23.1x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.02 ms`** | **`4.70 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`182,082 req/s`** | **`5.49 us/req`** | **`87.9 ms`** | **`1.72x` faster than `Bun.serve` / `2.99x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`180,403 req/s`** | **`5.54 us/req`** | **`88.7 ms`** | **`1.70x` faster than `Bun.serve` / `2.96x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `112,221 req/s` | `8.91 us/req` | `142.6 ms` | `1.06x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `106,127 req/s` | `9.42 us/req` | `150.8 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `60,967 req/s` | `16.40 us/req` | `262.4 ms` | `0.57x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.353 ms`** (`4.82 ms` Min) | **`6.566 ms`** | **`0.875 ms`** | `5.547 ms` (`-3.5%`) | `15.013 ms` | `38.317 ms` | `60.937 ms` | **`2.80x Bun` (`17.16x` Warm) / `11.38x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`11.831 ms`** (`11.10 ms` Min) | **`12.185 ms`** | **`3.159 ms`** | `12.074 ms` (`-2.0%`) | `23.696 ms` | `57.289 ms` | `73.794 ms` | **`2.00x Bun` (`7.50x` Warm) / `6.24x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.551 ms`** (`5.94 ms` Min) | **`6.920 ms`** | **`1.178 ms`** | `6.254 ms` (`4.7%`) | `16.264 ms` | `47.512 ms` | `100.608 ms` | **`2.48x Bun` (`13.81x` Warm) / `15.36x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`11.710 ms`** (`8.31 ms` Min) | **`11.322 ms`** | **`1.470 ms`** | `6.488 ms` (`80.5%`) | `44.176 ms` | `98.120 ms` | `147.411 ms` | **`3.90x Bun` (`30.05x` Warm) / `13.02x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`15.628 ms`** (`13.23 ms` Min) | **`20.262 ms`** | **`4.597 ms`** | `9.036 ms` (`73.0%`) | `26.410 ms` | `70.698 ms` | `92.081 ms` | **`1.69x Bun` (`5.75x` Warm) / `5.89x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`10.800 ms`** (`9.99 ms` Min) | **`11.338 ms`** | **`4.957 ms`** | `10.808 ms` (`-0.1%`) | `18.773 ms` | `46.157 ms` | `65.066 ms` | **`1.74x Bun` (`3.79x` Warm) / `6.02x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`7.953 ms`** (`7.45 ms` Min) | **`8.352 ms`** | **`3.410 ms`** | `8.122 ms` (`-2.1%`) | `14.177 ms` | `40.241 ms` | `59.034 ms` | **`1.78x Bun` (`4.16x` Warm) / `7.42x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.323 ms`** (`5.98 ms` Min) | **`6.973 ms`** | **`1.093 ms`** | `6.319 ms` (`0.1%`) | `16.838 ms` | `46.081 ms` | `64.824 ms` | **`2.66x Bun` (`15.41x` Warm) / `10.25x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.009 ms`** (`12.55 ms` Min) | **`13.831 ms`** | **`6.681 ms`** | `13.349 ms` (`-2.5%`) | `15.115 ms` | `47.822 ms` | `85.184 ms` | **`1.16x Bun` (`2.26x` Warm) / `6.55x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.200 ms`** (`9.39 ms` Min) | **`10.391 ms`** | **`3.798 ms`** | `10.272 ms` (`-0.7%`) | `15.937 ms` | `48.166 ms` | `85.457 ms` | **`1.56x Bun` (`4.20x` Warm) / `8.38x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`8.895 ms`** (`8.17 ms` Min) | **`9.421 ms`** | **`2.835 ms`** | `9.527 ms` (`-6.6%`) | `15.012 ms` | `48.285 ms` | `88.348 ms` | **`1.69x Bun` (`5.30x` Warm) / `9.93x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.196 ms`** (`12.53 ms` Min) | **`14.479 ms`** | **`6.775 ms`** | `13.960 ms` (`-5.5%`) | `16.101 ms` | `49.227 ms` | `89.433 ms` | **`1.22x Bun` (`2.38x` Warm) / `6.78x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`9.978 ms`** (`9.32 ms` Min) | **`10.657 ms`** | **`3.602 ms`** | `10.507 ms` (`-5.0%`) | `20.184 ms` | `51.109 ms` | `109.730 ms` | **`2.02x Bun` (`5.60x` Warm) / `11.00x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.031 ms`** (`11.98 ms` Min) | **`13.452 ms`** | **`7.110 ms`** | `13.603 ms` (`-4.2%`) | `22.113 ms` | `51.574 ms` | `109.087 ms` | **`1.70x Bun` (`3.11x` Warm) / `8.37x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.563 ms`** (`10.81 ms` Min) | **`12.006 ms`** | **`3.579 ms`** | `13.638 ms` (`-15.2%`) | `27.112 ms` | `66.034 ms` | `85.651 ms` | **`2.34x Bun` (`7.58x` Warm) / `7.41x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.715 ms`** (`6.35 ms` Min) | **`7.099 ms`** | **`1.363 ms`** | `7.101 ms` (`-5.4%`) | `15.930 ms` | `44.946 ms` | `63.553 ms` | **`2.37x Bun` (`11.69x` Warm) / `9.46x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`14.002 ms`** (`12.78 ms` Min) | **`14.154 ms`** | **`6.415 ms`** | `15.350 ms` (`-8.8%`) | `22.976 ms` | `53.434 ms` | `109.828 ms` | **`1.64x Bun` (`3.58x` Warm) / `7.84x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`28.847 ms`** (`27.47 ms` Min) | **`29.891 ms`** | **`17.105 ms`** | `29.252 ms` (`-1.4%`) | `33.499 ms` | `70.500 ms` | `78.935 ms` | **`1.16x Bun` (`1.96x` Warm) / `2.74x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.537 ms`** (`8.03 ms` Min) | **`8.970 ms`** | **`1.568 ms`** | `8.630 ms` (`-1.1%`) | `14.708 ms` | `47.739 ms` | `87.388 ms` | **`1.72x Bun` (`9.38x` Warm) / `10.24x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.190 ms`** (`8.73 ms` Min) | **`9.591 ms`** | **`0.389 ms`** | `9.365 ms` (`-1.9%`) | `24.508 ms` | `52.502 ms` | `73.624 ms` | **`2.67x Bun` (`63.00x` Warm) / `8.01x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.330 ms`** (`8.72 ms` Min) | **`9.784 ms`** | **`2.113 ms`** | `10.223 ms` (`-8.7%`) | `20.638 ms` | `50.486 ms` | `117.771 ms` | **`2.21x Bun` (`9.77x` Warm) / `12.62x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`33.681 ms`** (`31.74 ms` Min) | **`33.886 ms`** | **`18.963 ms`** | `37.132 ms` (`-9.3%`) | `57.275 ms` | `112.723 ms` | `102.403 ms` | **`1.70x Bun` (`3.02x` Warm) / `3.04x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.314 ms`** (`13.48 ms` Min) | **`14.604 ms`** | **`1.378 ms`** | `14.295 ms` (`0.1%`) | `22.219 ms` | `40.051 ms` | `58.710 ms` | **`1.55x Bun` (`16.12x` Warm) / `4.10x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.196 ms`** (`6.64 ms` Min) | **`7.561 ms`** | **`1.413 ms`** | `7.336 ms` (`-1.9%`) | `19.492 ms` | `42.718 ms` | `63.942 ms` | **`2.71x Bun` (`13.79x` Warm) / `8.89x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.692 ms`** (`16.55 ms` Min) | **`17.806 ms`** | **`4.946 ms`** | `17.845 ms` (`-0.9%`) | `21.204 ms` | `52.218 ms` | `93.673 ms` | **`1.20x Bun` (`4.29x` Warm) / `5.29x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`15.300 ms`** (`14.81 ms` Min) | **`16.199 ms`** | **`8.507 ms`** | `16.831 ms` (`-9.1%`) | `19.548 ms` | `45.081 ms` | `85.973 ms` | **`1.28x Bun` (`2.30x` Warm) / `5.62x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`13.841 ms`** (`13.04 ms` Min) | **`14.677 ms`** | **`0.882 ms`** | `14.495 ms` (`-4.5%`) | `35.429 ms` | `50.547 ms` | `81.473 ms` | **`2.56x Bun` (`40.17x` Warm) / `5.89x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.151 ms`** (`28.17 ms` Min) | **`29.674 ms`** | **`13.190 ms`** | `33.795 ms` (`-13.7%`) | `44.423 ms` | `67.147 ms` | `112.483 ms` | **`1.52x Bun` (`3.37x` Warm) / `3.86x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`30.124 ms`** (`27.38 ms` Min) | **`29.001 ms`** | **`12.840 ms`** | `30.292 ms` (`-0.6%`) | `30.958 ms` | `73.644 ms` | `89.784 ms` | **`1.07x Bun` (`2.41x` Warm) / `3.10x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.812 ms`** (`15.67 ms` Min) | **`17.091 ms`** | **`2.036 ms`** | `16.578 ms` (`1.4%`) | `17.336 ms` | `43.170 ms` | `63.917 ms` | **`1.03x Bun` (`8.51x` Warm) / `3.80x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.965 ms`** (`12.08 ms` Min) | **`13.010 ms`** | **`4.515 ms`** | `12.470 ms` (`4.0%`) | `17.425 ms` | `52.938 ms` | `85.136 ms` | **`1.34x Bun` (`3.86x` Warm) / `6.57x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.818 ms`** (`14.26 ms` Min) | **`15.564 ms`** | **`1.739 ms`** | `14.988 ms` (`-1.1%`) | `21.175 ms` | `44.749 ms` | `65.301 ms` | **`1.43x Bun` (`12.18x` Warm) / `4.41x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.012 ms`** (`8.44 ms` Min) | **`9.347 ms`** | **`2.265 ms`** | `8.830 ms` (`2.1%`) | `21.401 ms` | `68.625 ms` | `83.302 ms` | **`2.37x Bun` (`9.45x` Warm) / `9.24x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,464 KB (14.13 MB)** | 38,912 KB (38.00 MB) | 47,552 KB (46.44 MB) | 71,820 KB (70.14 MB) | **4.97x less than Node / 2.69x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,592 KB (14.25 MB)** | 39,936 KB (39.00 MB) | 51,064 KB (49.87 MB) | 72,580 KB (70.88 MB) | **4.97x less than Node / 2.74x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,488 KB (15.13 MB)** | 37,760 KB (36.88 MB) | 51,344 KB (50.14 MB) | 93,196 KB (91.01 MB) | **6.02x less than Node / 2.44x less than Bun** |
| **App 22: Workers + Sockets** | **23,680 KB (23.13 MB)** | 47,320 KB (46.21 MB) | 64,056 KB (62.55 MB) | 92,824 KB (90.65 MB) | **3.92x less than Node / 2.00x less than Bun** |
| **App 23: Pure-Rust WASM** | **20,096 KB (19.63 MB)** | 38,016 KB (37.13 MB) | 48,280 KB (47.15 MB) | 79,620 KB (77.75 MB) | **3.96x less than Node / 1.89x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,540 KB (39.59 MB) | 50,276 KB (49.10 MB) | 83,284 KB (81.33 MB) | **4.65x less than Node / 2.26x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,104 KB (14.75 MB)** | 40,960 KB (40.00 MB) | 48,060 KB (46.93 MB) | 81,956 KB (80.04 MB) | **5.43x less than Node / 2.71x less than Bun** |
| **App 24: WASM + SSR** | **14,660 KB (14.32 MB)** | 38,272 KB (37.38 MB) | 48,968 KB (47.82 MB) | 80,136 KB (78.26 MB) | **5.47x less than Node / 2.61x less than Bun** |
| **FW 3: Express node:http** | **16,128 KB (15.75 MB)** | 41,600 KB (40.63 MB) | 47,088 KB (45.98 MB) | 81,032 KB (79.13 MB) | **5.02x less than Node / 2.58x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,504 KB (21.00 MB)** | 41,600 KB (40.63 MB) | 53,296 KB (52.05 MB) | 82,228 KB (80.30 MB) | **3.82x less than Node / 1.93x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,560 KB (18.13 MB)** | 37,376 KB (36.50 MB) | 46,824 KB (45.73 MB) | 78,604 KB (76.76 MB) | **4.24x less than Node / 2.01x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,872 KB (15.50 MB)** | 38,016 KB (37.13 MB) | 50,388 KB (49.21 MB) | 87,564 KB (85.51 MB) | **5.52x less than Node / 2.40x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,840 KB (19.38 MB)** | 39,424 KB (38.50 MB) | 49,848 KB (48.68 MB) | 78,088 KB (76.26 MB) | **3.94x less than Node / 1.99x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,848 KB (14.50 MB)** | 38,784 KB (37.88 MB) | 48,896 KB (47.75 MB) | 80,136 KB (78.26 MB) | **5.40x less than Node / 2.61x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **23,040 KB (22.50 MB)** | 49,792 KB (48.63 MB) | 56,764 KB (55.43 MB) | 85,648 KB (83.64 MB) | **3.72x less than Node / 2.16x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`550.56 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`99.79 us`** total (`4.83 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
