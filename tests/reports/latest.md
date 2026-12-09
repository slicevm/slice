# SliceVM - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.17.0` (Commit `3a67403`)
* **Generated Timestamp (UTC):** `2026-12-09T22:39:15Z`
* **Archive File:** [`tests/reports/bench_v0.17.0_20261209_223915Z_3a67403.md`](./bench_v0.17.0_20261209_223915Z_3a67403.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.17.0` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.67 us` / `0.87 us` / `1.44 us`** | **`0.60 us` / `0.80 us` / `3.50 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.15 ms`** (`8.38 MB` RSS) | **`1.27 ms`** (`6.81 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`2.990 ms`** (`63.51 us` in-mem) | **`8.561 ms`** (`219.40 us` in-mem) | **23.5x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.42 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`177,607 req/s`** | **`5.63 us/req`** | **`90.1 ms`** | **`1.69x` faster than `Bun.serve` / `2.86x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`165,975 req/s`** | **`6.03 us/req`** | **`96.4 ms`** | **`1.58x` faster than `Bun.serve` / `2.67x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `108,813 req/s` | `9.19 us/req` | `147.0 ms` | `1.04x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `104,929 req/s` | `9.53 us/req` | `152.5 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `62,081 req/s` | `16.11 us/req` | `257.7 ms` | `0.59x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.574 ms`** (`5.14 ms` Min) | **`5.869 ms`** | **`0.814 ms`** | `5.403 ms` (`3.2%`) | `14.539 ms` | `36.263 ms` | `58.282 ms` | **`2.61x Bun` (`17.86x` Warm) / `10.46x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`12.179 ms`** (`10.75 ms` Min) | **`13.161 ms`** | **`3.513 ms`** | `13.232 ms` (`-8.0%`) | `21.564 ms` | `52.923 ms` | `70.590 ms` | **`1.77x Bun` (`6.14x` Warm) / `5.80x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.121 ms`** (`5.78 ms` Min) | **`6.927 ms`** | **`1.132 ms`** | `6.616 ms` (`-7.5%`) | `15.562 ms` | `42.640 ms` | `61.796 ms` | **`2.54x Bun` (`13.75x` Warm) / `10.10x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.375 ms`** (`5.97 ms` Min) | **`6.854 ms`** | **`1.506 ms`** | `6.481 ms` (`-1.6%`) | `16.385 ms` | `42.145 ms` | `63.302 ms` | **`2.57x Bun` (`10.88x` Warm) / `9.93x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`8.997 ms`** (`8.45 ms` Min) | **`9.543 ms`** | **`4.462 ms`** | `9.208 ms` (`-2.3%`) | `15.915 ms` | `46.672 ms` | `66.347 ms` | **`1.77x Bun` (`3.57x` Warm) / `7.37x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`13.249 ms`** (`10.59 ms` Min) | **`14.114 ms`** | **`5.101 ms`** | `10.957 ms` (`20.9%`) | `18.688 ms` | `49.960 ms` | `66.693 ms` | **`1.41x Bun` (`3.66x` Warm) / `5.03x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.431 ms`** (`7.36 ms` Min) | **`10.016 ms`** | **`3.806 ms`** | `8.014 ms` (`5.2%`) | `16.501 ms` | `43.070 ms` | `63.136 ms` | **`1.96x Bun` (`4.34x` Warm) / `7.49x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.574 ms`** (`5.98 ms` Min) | **`7.067 ms`** | **`1.142 ms`** | `6.400 ms` (`2.7%`) | `17.255 ms` | `49.279 ms` | `74.567 ms` | **`2.62x Bun` (`15.11x` Warm) / `11.34x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.459 ms`** (`12.58 ms` Min) | **`14.634 ms`** | **`6.702 ms`** | `16.122 ms` (`-16.5%`) | `15.053 ms` | `48.428 ms` | `88.325 ms` | **`1.12x Bun` (`2.25x` Warm) / `6.56x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`11.700 ms`** (`9.81 ms` Min) | **`10.650 ms`** | **`3.931 ms`** | `10.130 ms` (`15.5%`) | `16.025 ms` | `49.777 ms` | `88.936 ms` | **`1.50x Bun` (`4.08x` Warm) / `8.35x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.381 ms`** (`8.43 ms` Min) | **`10.412 ms`** | **`3.320 ms`** | `9.796 ms` (`-4.2%`) | `14.342 ms` | `50.543 ms` | `86.917 ms` | **`1.53x Bun` (`4.32x` Warm) / `9.27x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.241 ms`** (`12.72 ms` Min) | **`13.871 ms`** | **`6.990 ms`** | `13.439 ms` (`-1.5%`) | `16.497 ms` | `51.798 ms` | `93.031 ms` | **`1.25x Bun` (`2.36x` Warm) / `7.03x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`11.462 ms`** (`9.95 ms` Min) | **`11.677 ms`** | **`3.578 ms`** | `10.420 ms` (`10.0%`) | `21.322 ms` | `52.209 ms` | `119.828 ms` | **`1.86x Bun` (`5.96x` Warm) / `10.45x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`14.026 ms`** (`12.86 ms` Min) | **`17.912 ms`** | **`7.274 ms`** | `12.952 ms` (`8.3%`) | `22.667 ms` | `54.817 ms` | `116.011 ms` | **`1.62x Bun` (`3.12x` Warm) / `8.27x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.968 ms`** (`11.25 ms` Min) | **`12.131 ms`** | **`3.697 ms`** | `12.119 ms` (`-1.2%`) | `25.708 ms` | `67.609 ms` | `86.252 ms` | **`2.15x Bun` (`6.95x` Warm) / `7.21x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.779 ms`** (`6.26 ms` Min) | **`7.099 ms`** | **`1.285 ms`** | `6.978 ms` (`-2.9%`) | `15.588 ms` | `46.803 ms` | `64.889 ms` | **`2.30x Bun` (`12.13x` Warm) / `9.57x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.258 ms`** (`12.53 ms` Min) | **`16.328 ms`** | **`5.725 ms`** | `16.113 ms` (`-17.7%`) | `23.814 ms` | `54.539 ms` | `111.608 ms` | **`1.80x Bun` (`4.16x` Warm) / `8.42x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`30.063 ms`** (`28.90 ms` Min) | **`30.176 ms`** | **`16.922 ms`** | `30.348 ms` (`-0.9%`) | `34.013 ms` | `76.387 ms` | `78.154 ms` | **`1.13x Bun` (`2.01x` Warm) / `2.60x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.787 ms`** (`8.01 ms` Min) | **`9.309 ms`** | **`1.530 ms`** | `9.227 ms` (`-4.8%`) | `14.526 ms` | `46.975 ms` | `89.356 ms` | **`1.65x Bun` (`9.49x` Warm) / `10.17x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.472 ms`** (`8.95 ms` Min) | **`9.821 ms`** | **`0.426 ms`** | `9.515 ms` (`-0.5%`) | `24.497 ms` | `55.367 ms` | `80.279 ms` | **`2.59x Bun` (`57.50x` Warm) / `8.48x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.424 ms`** (`8.90 ms` Min) | **`9.967 ms`** | **`2.728 ms`** | `9.888 ms` (`-4.7%`) | `21.405 ms` | `51.662 ms` | `117.107 ms` | **`2.27x Bun` (`7.85x` Warm) / `12.43x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`35.496 ms`** (`33.52 ms` Min) | **`36.144 ms`** | **`16.410 ms`** | `39.155 ms` (`-9.3%`) | `60.594 ms` | `113.210 ms` | `112.035 ms` | **`1.71x Bun` (`3.69x` Warm) / `3.16x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.049 ms`** (`13.32 ms` Min) | **`14.580 ms`** | **`1.543 ms`** | `14.138 ms` (`-0.6%`) | `24.804 ms` | `41.551 ms` | `61.466 ms` | **`1.77x Bun` (`16.08x` Warm) / `4.38x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.280 ms`** (`6.73 ms` Min) | **`7.889 ms`** | **`1.457 ms`** | `7.390 ms` (`-1.5%`) | `20.123 ms` | `44.159 ms` | `65.500 ms` | **`2.76x Bun` (`13.81x` Warm) / `9.00x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.601 ms`** (`17.15 ms` Min) | **`21.050 ms`** | **`5.204 ms`** | `18.070 ms` (`-2.6%`) | `26.028 ms` | `56.938 ms` | `100.507 ms` | **`1.48x Bun` (`5.00x` Warm) / `5.71x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`17.038 ms`** (`15.56 ms` Min) | **`17.451 ms`** | **`8.693 ms`** | `17.224 ms` (`-1.1%`) | `20.308 ms` | `55.863 ms` | `90.826 ms` | **`1.19x Bun` (`2.34x` Warm) / `5.33x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.030 ms`** (`13.46 ms` Min) | **`14.521 ms`** | **`0.843 ms`** | `14.499 ms` (`-3.2%`) | `35.501 ms` | `50.506 ms` | `82.985 ms` | **`2.53x Bun` (`42.11x` Warm) / `5.91x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`32.013 ms`** (`28.20 ms` Min) | **`31.428 ms`** | **`13.785 ms`** | `30.419 ms` (`5.2%`) | `45.558 ms` | `70.910 ms` | `113.241 ms` | **`1.45x Bun` (`3.30x` Warm) / `3.60x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`28.562 ms`** (`27.37 ms` Min) | **`28.629 ms`** | **`11.927 ms`** | `30.923 ms` (`-7.6%`) | `30.549 ms` | `77.138 ms` | `91.485 ms` | **`1.07x Bun` (`2.56x` Warm) / `3.20x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.418 ms`** (`15.74 ms` Min) | **`17.193 ms`** | **`2.115 ms`** | `17.182 ms` (`-4.4%`) | `17.989 ms` | `44.364 ms` | `66.175 ms` | **`1.10x Bun` (`8.51x` Warm) / `4.03x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`13.875 ms`** (`12.44 ms` Min) | **`13.369 ms`** | **`5.589 ms`** | `14.486 ms` (`-4.2%`) | `17.648 ms` | `54.866 ms` | `85.973 ms` | **`1.32x Bun` (`3.16x` Warm) / `6.43x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`15.743 ms`** (`14.17 ms` Min) | **`16.111 ms`** | **`1.792 ms`** | `15.995 ms` (`-1.6%`) | `20.334 ms` | `44.217 ms` | `63.303 ms` | **`1.29x Bun` (`11.35x` Warm) / `4.02x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`8.814 ms`** (`8.23 ms` Min) | **`9.655 ms`** | **`2.939 ms`** | `8.940 ms` (`-1.4%`) | `20.379 ms` | `62.878 ms` | `84.592 ms` | **`2.31x Bun` (`6.93x` Warm) / `9.60x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,592 KB (14.25 MB)** | 38,784 KB (37.88 MB) | 47,052 KB (45.95 MB) | 71,816 KB (70.13 MB) | **4.92x less than Node / 2.66x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,848 KB (14.50 MB)** | 39,680 KB (38.75 MB) | 50,656 KB (49.47 MB) | 72,964 KB (71.25 MB) | **4.91x less than Node / 2.67x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,744 KB (15.38 MB)** | 37,496 KB (36.62 MB) | 50,620 KB (49.43 MB) | 93,780 KB (91.58 MB) | **5.96x less than Node / 2.38x less than Bun** |
| **App 22: Workers + Sockets** | **23,424 KB (22.88 MB)** | 47,724 KB (46.61 MB) | 63,852 KB (62.36 MB) | 92,512 KB (90.34 MB) | **3.95x less than Node / 2.04x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,328 KB (18.88 MB)** | 38,528 KB (37.63 MB) | 48,520 KB (47.38 MB) | 79,108 KB (77.25 MB) | **4.09x less than Node / 1.99x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,704 KB (39.75 MB) | 49,780 KB (48.61 MB) | 83,212 KB (81.26 MB) | **4.64x less than Node / 2.27x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,360 KB (15.00 MB)** | 40,960 KB (40.00 MB) | 49,136 KB (47.98 MB) | 82,064 KB (80.14 MB) | **5.34x less than Node / 2.67x less than Bun** |
| **App 24: WASM + SSR** | **14,848 KB (14.50 MB)** | 37,760 KB (36.88 MB) | 48,868 KB (47.72 MB) | 80,140 KB (78.26 MB) | **5.40x less than Node / 2.54x less than Bun** |
| **FW 3: Express node:http** | **16,128 KB (15.75 MB)** | 41,472 KB (40.50 MB) | 46,580 KB (45.49 MB) | 81,032 KB (79.13 MB) | **5.02x less than Node / 2.57x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,120 KB (20.63 MB)** | 41,472 KB (40.50 MB) | 53,348 KB (52.10 MB) | 81,548 KB (79.64 MB) | **3.86x less than Node / 1.96x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,304 KB (17.88 MB)** | 37,604 KB (36.72 MB) | 47,116 KB (46.01 MB) | 79,068 KB (77.21 MB) | **4.32x less than Node / 2.05x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,360 KB (15.00 MB)** | 37,376 KB (36.50 MB) | 49,548 KB (48.39 MB) | 87,692 KB (85.64 MB) | **5.71x less than Node / 2.43x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,840 KB (19.38 MB)** | 39,040 KB (38.13 MB) | 49,788 KB (48.62 MB) | 78,088 KB (76.26 MB) | **3.94x less than Node / 1.97x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,720 KB (14.38 MB)** | 38,784 KB (37.88 MB) | 49,652 KB (48.49 MB) | 80,268 KB (78.39 MB) | **5.45x less than Node / 2.63x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **23,296 KB (22.75 MB)** | 50,432 KB (49.25 MB) | 56,248 KB (54.93 MB) | 85,772 KB (83.76 MB) | **3.68x less than Node / 2.16x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`642.53 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`57.00 us`** total (`4.95 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
