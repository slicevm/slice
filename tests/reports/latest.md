# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.15.4` (Commit `4d78a1b`)
* **Generated Timestamp (UTC):** `2026-12-03T06:11:20Z`
* **Archive File:** [`tests/reports/bench_v0.15.4_20261203_061120Z_4d78a1b.md`](./bench_v0.15.4_20261203_061120Z_4d78a1b.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.15.4` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v27.0.0-alpha.0.1.1` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v27.0.0-alpha.0.1.1`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.82 us` / `0.90 us` / `1.70 us`** | **`0.80 us` / `0.90 us` / `2.50 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.21 ms`** (`8.50 MB` RSS) | **`2.87 ms`** (`6.81 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.153 ms`** (`159.87 us` in-mem) | **`10.853 ms`** (`269.90 us` in-mem) | **22.3x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.25 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`160,633 req/s`** | **`6.23 us/req`** | **`99.6 ms`** | **`1.65x` faster than `Bun.serve` / `2.96x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`165,650 req/s`** | **`6.04 us/req`** | **`96.6 ms`** | **`1.70x` faster than `Bun.serve` / `3.05x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `95,686 req/s` | `10.45 us/req` | `167.2 ms` | `0.98x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `97,518 req/s` | `10.25 us/req` | `164.1 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v27.0.0-alpha.0.1.1`, V8)** | `54,323 req/s` | `18.41 us/req` | `294.5 ms` | `0.56x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v27.0.0-alpha.0.1.1` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.569 ms`** (`5.17 ms` Min) | **`6.128 ms`** | **`0.847 ms`** | `5.369 ms` (`3.7%`) | `15.440 ms` | `41.241 ms` | `60.010 ms` | **`2.77x Bun` (`18.23x` Warm) / `10.78x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`13.946 ms`** (`12.23 ms` Min) | **`14.150 ms`** | **`3.590 ms`** | `11.625 ms` (`20.0%`) | `27.203 ms` | `63.143 ms` | `74.247 ms` | **`1.95x Bun` (`7.58x` Warm) / `5.32x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.628 ms`** (`6.01 ms` Min) | **`7.171 ms`** | **`1.220 ms`** | `6.236 ms` (`6.3%`) | `18.497 ms` | `51.505 ms` | `63.175 ms` | **`2.79x Bun` (`15.16x` Warm) / `9.53x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`7.738 ms`** (`6.71 ms` Min) | **`8.145 ms`** | **`1.406 ms`** | `6.445 ms` (`20.1%`) | `18.251 ms` | `49.004 ms` | `64.741 ms` | **`2.36x Bun` (`12.98x` Warm) / `8.37x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.804 ms`** (`8.78 ms` Min) | **`10.401 ms`** | **`4.560 ms`** | `9.203 ms` (`6.5%`) | `27.143 ms` | `50.431 ms` | `57.871 ms` | **`2.77x Bun` (`5.95x` Warm) / `5.90x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`11.261 ms`** (`10.50 ms` Min) | **`11.675 ms`** | **`4.773 ms`** | `11.113 ms` (`1.3%`) | `18.386 ms` | `49.236 ms` | `61.780 ms` | **`1.63x Bun` (`3.85x` Warm) / `5.49x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`7.995 ms`** (`7.43 ms` Min) | **`8.328 ms`** | **`3.984 ms`** | `7.937 ms` (`0.7%`) | `14.265 ms` | `43.171 ms` | `60.705 ms` | **`1.78x Bun` (`3.58x` Warm) / `7.59x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.540 ms`** (`6.08 ms` Min) | **`7.143 ms`** | **`1.238 ms`** | `6.509 ms` (`0.5%`) | `17.991 ms` | `49.195 ms` | `57.698 ms` | **`2.75x Bun` (`14.53x` Warm) / `8.82x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.564 ms`** (`12.62 ms` Min) | **`14.301 ms`** | **`6.881 ms`** | `13.397 ms` (`1.2%`) | `15.105 ms` | `50.368 ms` | `80.788 ms` | **`1.11x Bun` (`2.20x` Warm) / `5.96x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.336 ms`** (`9.87 ms` Min) | **`10.663 ms`** | **`4.133 ms`** | `10.834 ms` (`-4.6%`) | `15.752 ms` | `48.588 ms` | `80.433 ms` | **`1.52x Bun` (`3.81x` Warm) / `7.78x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.266 ms`** (`8.64 ms` Min) | **`9.752 ms`** | **`3.072 ms`** | `9.162 ms` (`1.1%`) | `14.471 ms` | `48.805 ms` | `83.587 ms` | **`1.56x Bun` (`4.71x` Warm) / `9.02x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.404 ms`** (`12.58 ms` Min) | **`13.956 ms`** | **`6.969 ms`** | `13.648 ms` (`-1.8%`) | `16.507 ms` | `49.724 ms` | `87.003 ms` | **`1.23x Bun` (`2.37x` Warm) / `6.49x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.143 ms`** (`9.54 ms` Min) | **`10.674 ms`** | **`3.817 ms`** | `10.134 ms` (`0.1%`) | `21.129 ms` | `50.925 ms` | `108.115 ms` | **`2.08x Bun` (`5.54x` Warm) / `10.66x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`12.938 ms`** (`12.20 ms` Min) | **`13.617 ms`** | **`7.103 ms`** | `13.321 ms` (`-2.9%`) | `23.204 ms` | `53.632 ms` | `103.607 ms` | **`1.79x Bun` (`3.27x` Warm) / `8.01x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`12.200 ms`** (`11.10 ms` Min) | **`12.098 ms`** | **`4.710 ms`** | `11.709 ms` (`4.2%`) | `25.938 ms` | `66.822 ms` | `80.611 ms` | **`2.14x Bun` (`5.51x` Warm) / `6.66x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.793 ms`** (`6.38 ms` Min) | **`7.754 ms`** | **`1.486 ms`** | `6.910 ms` (`-1.7%`) | `16.295 ms` | `47.004 ms` | `60.419 ms` | **`2.40x Bun` (`10.97x` Warm) / `8.89x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.888 ms`** (`13.01 ms` Min) | **`13.968 ms`** | **`6.427 ms`** | `13.941 ms` (`-0.4%`) | `23.737 ms` | `58.955 ms` | `109.686 ms` | **`1.71x Bun` (`3.69x` Warm) / `7.90x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.681 ms`** (`27.92 ms` Min) | **`30.383 ms`** | **`18.023 ms`** | `29.656 ms` (`0.1%`) | `33.938 ms` | `71.815 ms` | `76.569 ms` | **`1.14x Bun` (`1.88x` Warm) / `2.58x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.877 ms`** (`8.21 ms` Min) | **`9.067 ms`** | **`1.582 ms`** | `8.606 ms` (`3.1%`) | `14.770 ms` | `46.388 ms` | `84.985 ms` | **`1.66x Bun` (`9.34x` Warm) / `9.57x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.370 ms`** (`8.91 ms` Min) | **`9.862 ms`** | **`0.425 ms`** | `9.398 ms` (`-0.3%`) | `23.942 ms` | `54.388 ms` | `67.198 ms` | **`2.56x Bun` (`56.33x` Warm) / `7.17x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.624 ms`** (`8.91 ms` Min) | **`9.894 ms`** | **`2.205 ms`** | `9.706 ms` (`-0.8%`) | `20.766 ms` | `51.632 ms` | `111.670 ms` | **`2.16x Bun` (`9.42x` Warm) / `11.60x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`33.917 ms`** (`32.60 ms` Min) | **`35.521 ms`** | **`16.264 ms`** | `31.534 ms` (`7.6%`) | `56.893 ms` | `113.675 ms` | `94.792 ms` | **`1.68x Bun` (`3.50x` Warm) / `2.79x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.394 ms`** (`13.48 ms` Min) | **`14.711 ms`** | **`1.457 ms`** | `14.103 ms` (`2.1%`) | `22.466 ms` | `43.034 ms` | `59.602 ms` | **`1.56x Bun` (`15.42x` Warm) / `4.14x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.379 ms`** (`6.96 ms` Min) | **`7.707 ms`** | **`1.495 ms`** | `7.213 ms` (`2.3%`) | `19.925 ms` | `43.968 ms` | `61.461 ms` | **`2.70x Bun` (`13.33x` Warm) / `8.33x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.968 ms`** (`17.02 ms` Min) | **`18.782 ms`** | **`5.156 ms`** | `17.746 ms` (`1.3%`) | `22.136 ms` | `53.741 ms` | `91.858 ms` | **`1.23x Bun` (`4.29x` Warm) / `5.11x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`16.115 ms`** (`15.18 ms` Min) | **`16.377 ms`** | **`8.805 ms`** | `15.999 ms` (`0.7%`) | `20.310 ms` | `46.839 ms` | `84.095 ms` | **`1.26x Bun` (`2.31x` Warm) / `5.22x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.094 ms`** (`13.37 ms` Min) | **`16.247 ms`** | **`0.926 ms`** | `16.912 ms` (`-16.7%`) | `35.110 ms` | `51.241 ms` | `80.022 ms` | **`2.49x Bun` (`37.92x` Warm) / `5.68x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.156 ms`** (`28.38 ms` Min) | **`29.932 ms`** | **`13.675 ms`** | `29.059 ms` (`0.3%`) | `45.178 ms` | `74.166 ms` | `114.010 ms` | **`1.55x Bun` (`3.30x` Warm) / `3.91x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`28.894 ms`** (`27.44 ms` Min) | **`30.979 ms`** | **`12.281 ms`** | `29.770 ms` (`-2.9%`) | `30.702 ms` | `73.456 ms` | `84.716 ms` | **`1.06x Bun` (`2.50x` Warm) / `2.93x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.969 ms`** (`16.15 ms` Min) | **`17.776 ms`** | **`2.140 ms`** | `17.292 ms` (`-1.9%`) | `17.853 ms` | `44.491 ms` | `62.694 ms` | **`1.05x Bun` (`8.34x` Warm) / `3.69x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.643 ms`** (`11.83 ms` Min) | **`13.314 ms`** | **`4.424 ms`** | `12.527 ms` (`0.9%`) | `17.989 ms` | `49.082 ms` | `81.097 ms` | **`1.42x Bun` (`4.07x` Warm) / `6.41x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`15.041 ms`** (`14.33 ms` Min) | **`15.582 ms`** | **`1.832 ms`** | `15.486 ms` (`-2.9%`) | `20.261 ms` | `43.724 ms` | `61.568 ms` | **`1.35x Bun` (`11.06x` Warm) / `4.09x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.180 ms`** (`8.53 ms` Min) | **`9.851 ms`** | **`2.398 ms`** | `8.976 ms` (`2.3%`) | `21.081 ms` | `63.546 ms` | `77.765 ms` | **`2.30x Bun` (`8.79x` Warm) / `8.47x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v27.0.0-alpha.0.1.1`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,080 KB (13.75 MB)** | 38,784 KB (37.88 MB) | 47,400 KB (46.29 MB) | 70,344 KB (68.70 MB) | **5.00x less than Node / 2.75x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,336 KB (14.00 MB)** | 39,936 KB (39.00 MB) | 50,808 KB (49.62 MB) | 71,632 KB (69.95 MB) | **5.00x less than Node / 2.79x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,232 KB (14.88 MB)** | 40,148 KB (39.21 MB) | 51,076 KB (49.88 MB) | 93,728 KB (91.53 MB) | **6.15x less than Node / 2.64x less than Bun** |
| **App 22: Workers + Sockets** | **23,424 KB (22.88 MB)** | 48,080 KB (46.95 MB) | 63,264 KB (61.78 MB) | 91,144 KB (89.01 MB) | **3.89x less than Node / 2.05x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,200 KB (18.75 MB)** | 38,016 KB (37.13 MB) | 48,764 KB (47.62 MB) | 78,052 KB (76.22 MB) | **4.07x less than Node / 1.98x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,536 KB (17.13 MB)** | 39,132 KB (38.21 MB) | 49,860 KB (48.69 MB) | 87,656 KB (85.60 MB) | **5.00x less than Node / 2.23x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,232 KB (14.88 MB)** | 40,832 KB (39.88 MB) | 48,784 KB (47.64 MB) | 86,120 KB (84.10 MB) | **5.65x less than Node / 2.68x less than Bun** |
| **App 24: WASM + SSR** | **14,976 KB (14.63 MB)** | 38,144 KB (37.25 MB) | 48,440 KB (47.30 MB) | 78,568 KB (76.73 MB) | **5.25x less than Node / 2.55x less than Bun** |
| **FW 3: Express node:http** | **16,000 KB (15.63 MB)** | 41,344 KB (40.38 MB) | 47,200 KB (46.09 MB) | 80,364 KB (78.48 MB) | **5.02x less than Node / 2.58x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,376 KB (20.88 MB)** | 41,088 KB (40.13 MB) | 53,216 KB (51.97 MB) | 82,000 KB (80.08 MB) | **3.84x less than Node / 1.92x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,168 KB (17.74 MB)** | 37,248 KB (36.38 MB) | 46,276 KB (45.19 MB) | 77,800 KB (75.98 MB) | **4.28x less than Node / 2.05x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,360 KB (15.00 MB)** | 37,504 KB (36.63 MB) | 50,356 KB (49.18 MB) | 86,372 KB (84.35 MB) | **5.62x less than Node / 2.44x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,456 KB (19.00 MB)** | 39,296 KB (38.38 MB) | 48,960 KB (47.81 MB) | 78,440 KB (76.60 MB) | **4.03x less than Node / 2.02x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,464 KB (14.13 MB)** | 39,040 KB (38.13 MB) | 49,780 KB (48.61 MB) | 78,564 KB (76.72 MB) | **5.43x less than Node / 2.70x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,912 KB (22.38 MB)** | 49,792 KB (48.63 MB) | 56,132 KB (54.82 MB) | 84,460 KB (82.48 MB) | **3.69x less than Node / 2.17x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`554.17 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`57.77 us`** total (`2.10 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
