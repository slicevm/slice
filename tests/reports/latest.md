# Slice (Nexus-JS) - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.15.3` (Commit `7a5a18f`)
* **Generated Timestamp (UTC):** `2026-12-01T23:53:26Z`
* **Archive File:** [`tests/reports/bench_v0.15.3_20261201_235326Z_7a5a18f.md`](./bench_v0.15.3_20261201_235326Z_7a5a18f.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.15.3` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v27.0.0-alpha.0.1.1` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v27.0.0-alpha.0.1.1`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.81 us` / `0.86 us` / `2.57 us`** | **`0.80 us` / `1.50 us` / `4.50 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`1.20 ms`** (`8.75 MB` RSS) | **`1.73 ms`** (`6.80 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.259 ms`** (`101.85 us` in-mem) | **`8.151 ms`** (`197.50 us` in-mem) | **21.6x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.74 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`144,593 req/s`** | **`6.92 us/req`** | **`110.7 ms`** | **`1.45x` faster than `Bun.serve` / `2.56x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`145,947 req/s`** | **`6.85 us/req`** | **`109.6 ms`** | **`1.47x` faster than `Bun.serve` / `2.59x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `93,865 req/s` | `10.65 us/req` | `170.5 ms` | `0.94x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `99,591 req/s` | `10.04 us/req` | `160.7 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v27.0.0-alpha.0.1.1`, V8)** | `56,458 req/s` | `17.71 us/req` | `283.4 ms` | `0.57x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v27.0.0-alpha.0.1.1` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.369 ms`** (`4.74 ms` Min) | **`5.755 ms`** | **`0.855 ms`** | `5.588 ms` (`-3.9%`) | `14.633 ms` | `36.660 ms` | `53.519 ms` | **`2.73x Bun` (`17.11x` Warm) / `9.97x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`11.625 ms`** (`10.92 ms` Min) | **`11.876 ms`** | **`3.509 ms`** | `12.055 ms` (`-3.6%`) | `23.333 ms` | `53.276 ms` | `64.586 ms` | **`2.01x Bun` (`6.65x` Warm) / `5.56x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.236 ms`** (`5.95 ms` Min) | **`6.784 ms`** | **`1.112 ms`** | `6.168 ms` (`1.1%`) | `15.397 ms` | `43.086 ms` | `56.658 ms` | **`2.47x Bun` (`13.85x` Warm) / `9.09x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.445 ms`** (`5.94 ms` Min) | **`6.960 ms`** | **`1.396 ms`** | `6.654 ms` (`-3.1%`) | `16.370 ms` | `42.181 ms` | `59.540 ms` | **`2.54x Bun` (`11.73x` Warm) / `9.24x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.203 ms`** (`8.40 ms` Min) | **`9.770 ms`** | **`4.558 ms`** | `8.960 ms` (`2.7%`) | `17.149 ms` | `45.728 ms` | `56.817 ms` | **`1.86x Bun` (`3.76x` Warm) / `6.17x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`11.113 ms`** (`10.45 ms` Min) | **`11.183 ms`** | **`5.404 ms`** | `11.272 ms` (`-1.4%`) | `18.365 ms` | `47.137 ms` | `59.689 ms` | **`1.65x Bun` (`3.40x` Warm) / `5.37x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`7.937 ms`** (`7.49 ms` Min) | **`8.511 ms`** | **`3.534 ms`** | `8.325 ms` (`-4.7%`) | `14.284 ms` | `40.683 ms` | `56.112 ms` | **`1.80x Bun` (`4.04x` Warm) / `7.07x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.509 ms`** (`5.93 ms` Min) | **`7.452 ms`** | **`1.153 ms`** | `6.503 ms` (`0.1%`) | `17.511 ms` | `46.089 ms` | `58.215 ms` | **`2.69x Bun` (`15.19x` Warm) / `8.94x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.397 ms`** (`12.54 ms` Min) | **`13.579 ms`** | **`7.402 ms`** | `13.381 ms` (`0.1%`) | `14.915 ms` | `47.693 ms` | `82.896 ms` | **`1.11x Bun` (`2.01x` Warm) / `6.19x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.834 ms`** (`9.72 ms` Min) | **`11.144 ms`** | **`4.236 ms`** | `10.268 ms` (`5.5%`) | `15.890 ms` | `47.803 ms` | `80.010 ms` | **`1.47x Bun` (`3.75x` Warm) / `7.39x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.162 ms`** (`8.60 ms` Min) | **`9.493 ms`** | **`3.152 ms`** | `9.186 ms` (`-0.3%`) | `14.573 ms` | `49.435 ms` | `80.904 ms` | **`1.59x Bun` (`4.62x` Warm) / `8.83x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.648 ms`** (`12.60 ms` Min) | **`14.041 ms`** | **`7.258 ms`** | `13.683 ms` (`-0.3%`) | `16.792 ms` | `50.438 ms` | `88.568 ms` | **`1.23x Bun` (`2.31x` Warm) / `6.49x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.134 ms`** (`9.51 ms` Min) | **`10.916 ms`** | **`4.115 ms`** | `10.327 ms` (`-1.9%`) | `20.558 ms` | `55.199 ms` | `106.300 ms` | **`2.03x Bun` (`5.00x` Warm) / `10.49x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.321 ms`** (`12.88 ms` Min) | **`13.586 ms`** | **`7.347 ms`** | `12.995 ms` (`2.5%`) | `22.856 ms` | `53.837 ms` | `105.670 ms` | **`1.72x Bun` (`3.11x` Warm) / `7.93x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.709 ms`** (`11.19 ms` Min) | **`12.350 ms`** | **`3.819 ms`** | `11.650 ms` (`0.5%`) | `26.957 ms` | `68.699 ms` | `80.930 ms` | **`2.30x Bun` (`7.06x` Warm) / `6.91x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.910 ms`** (`6.40 ms` Min) | **`7.204 ms`** | **`1.243 ms`** | `6.900 ms` (`0.1%`) | `16.246 ms` | `46.999 ms` | `62.180 ms` | **`2.35x Bun` (`13.07x` Warm) / `9.00x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.941 ms`** (`13.02 ms` Min) | **`14.526 ms`** | **`6.085 ms`** | `13.794 ms` (`1.1%`) | `23.972 ms` | `59.601 ms` | `113.493 ms` | **`1.72x Bun` (`3.94x` Warm) / `8.14x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`29.656 ms`** (`27.63 ms` Min) | **`30.569 ms`** | **`17.362 ms`** | `28.513 ms` (`4.0%`) | `35.256 ms` | `74.915 ms` | `77.816 ms` | **`1.19x Bun` (`2.03x` Warm) / `2.62x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.606 ms`** (`7.91 ms` Min) | **`9.301 ms`** | **`1.555 ms`** | `8.514 ms` (`1.1%`) | `14.825 ms` | `45.496 ms` | `82.899 ms` | **`1.72x Bun` (`9.53x` Warm) / `9.63x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.398 ms`** (`8.86 ms` Min) | **`9.575 ms`** | **`0.407 ms`** | `9.396 ms` (`0.0%`) | `23.896 ms` | `54.044 ms` | `66.753 ms` | **`2.54x Bun` (`58.71x` Warm) / `7.10x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.706 ms`** (`9.16 ms` Min) | **`10.364 ms`** | **`2.201 ms`** | `9.527 ms` (`1.9%`) | `22.284 ms` | `52.467 ms` | `110.753 ms` | **`2.30x Bun` (`10.12x` Warm) / `11.41x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`31.534 ms`** (`29.70 ms` Min) | **`31.720 ms`** | **`2.581 ms`** | `29.817 ms` (`5.8%`) | `58.228 ms` | `117.210 ms` | `94.914 ms` | **`1.85x Bun` (`22.56x` Warm) / `3.01x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.103 ms`** (`13.35 ms` Min) | **`15.648 ms`** | **`1.707 ms`** | `13.272 ms` (`6.3%`) | `22.060 ms` | `41.591 ms` | `58.634 ms` | **`1.56x Bun` (`12.92x` Warm) / `4.16x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.213 ms`** (`6.79 ms` Min) | **`7.718 ms`** | **`1.447 ms`** | `7.144 ms` (`1.0%`) | `19.694 ms` | `42.964 ms` | `62.476 ms` | **`2.73x Bun` (`13.61x` Warm) / `8.66x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`17.746 ms`** (`16.63 ms` Min) | **`18.217 ms`** | **`5.072 ms`** | `17.976 ms` (`-1.3%`) | `21.458 ms` | `53.468 ms` | `90.557 ms` | **`1.21x Bun` (`4.23x` Warm) / `5.10x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`15.999 ms`** (`15.17 ms` Min) | **`16.239 ms`** | **`8.867 ms`** | `17.648 ms` (`-9.3%`) | `20.272 ms` | `50.624 ms` | `87.670 ms` | **`1.27x Bun` (`2.29x` Warm) / `5.48x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`16.912 ms`** (`14.55 ms` Min) | **`15.701 ms`** | **`0.884 ms`** | `14.308 ms` (`18.2%`) | `36.453 ms` | `52.001 ms` | `78.383 ms` | **`2.32x Bun` (`41.24x` Warm) / `4.99x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.059 ms`** (`28.19 ms` Min) | **`29.976 ms`** | **`14.888 ms`** | `31.568 ms` (`-7.9%`) | `46.672 ms` | `73.420 ms` | `106.772 ms` | **`1.61x Bun` (`3.13x` Warm) / `3.67x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`29.770 ms`** (`28.34 ms` Min) | **`30.294 ms`** | **`12.480 ms`** | `29.012 ms` (`2.6%`) | `30.494 ms` | `78.895 ms` | `83.528 ms` | **`1.02x Bun` (`2.44x` Warm) / `2.81x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`17.292 ms`** (`16.21 ms` Min) | **`17.022 ms`** | **`2.068 ms`** | `16.178 ms` (`6.9%`) | `17.450 ms` | `42.545 ms` | `59.365 ms` | **`1.03x Bun` (`8.44x` Warm) / `3.49x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.527 ms`** (`11.71 ms` Min) | **`13.099 ms`** | **`4.353 ms`** | `12.752 ms` (`-1.8%`) | `18.110 ms` | `47.466 ms` | `79.671 ms` | **`1.45x Bun` (`4.16x` Warm) / `6.36x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`15.486 ms`** (`14.29 ms` Min) | **`16.933 ms`** | **`1.762 ms`** | `15.182 ms` (`2.0%`) | `20.334 ms` | `44.568 ms` | `60.823 ms` | **`1.31x Bun` (`11.54x` Warm) / `3.93x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`8.976 ms`** (`8.34 ms` Min) | **`9.456 ms`** | **`2.367 ms`** | `8.845 ms` (`1.5%`) | `21.099 ms` | `62.543 ms` | `80.685 ms` | **`2.35x Bun` (`8.91x` Warm) / `8.99x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v27.0.0-alpha.0.1.1`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,592 KB (14.25 MB)** | 38,656 KB (37.75 MB) | 47,156 KB (46.05 MB) | 70,628 KB (68.97 MB) | **4.84x less than Node / 2.65x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,720 KB (14.38 MB)** | 40,832 KB (39.88 MB) | 51,012 KB (49.82 MB) | 71,272 KB (69.60 MB) | **4.84x less than Node / 2.77x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,104 KB (14.75 MB)** | 37,624 KB (36.74 MB) | 50,680 KB (49.49 MB) | 92,520 KB (90.35 MB) | **6.13x less than Node / 2.49x less than Bun** |
| **App 22: Workers + Sockets** | **23,040 KB (22.50 MB)** | 47,700 KB (46.58 MB) | 63,712 KB (62.22 MB) | 91,472 KB (89.33 MB) | **3.97x less than Node / 2.07x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,584 KB (19.13 MB)** | 38,016 KB (37.13 MB) | 49,316 KB (48.16 MB) | 77,808 KB (75.98 MB) | **3.97x less than Node / 1.94x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,700 KB (39.75 MB) | 50,664 KB (49.48 MB) | 87,536 KB (85.48 MB) | **4.88x less than Node / 2.27x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,360 KB (15.00 MB)** | 40,576 KB (39.63 MB) | 48,748 KB (47.61 MB) | 86,508 KB (84.48 MB) | **5.63x less than Node / 2.64x less than Bun** |
| **App 24: WASM + SSR** | **14,592 KB (14.25 MB)** | 38,016 KB (37.13 MB) | 48,532 KB (47.39 MB) | 78,192 KB (76.36 MB) | **5.36x less than Node / 2.61x less than Bun** |
| **FW 3: Express node:http** | **15,616 KB (15.25 MB)** | 41,344 KB (40.38 MB) | 46,864 KB (45.77 MB) | 80,236 KB (78.36 MB) | **5.14x less than Node / 2.65x less than Bun** |
| **01-tot-autonomous-sre-agent** | **20,992 KB (20.50 MB)** | 40,832 KB (39.88 MB) | 52,968 KB (51.73 MB) | 80,556 KB (78.67 MB) | **3.84x less than Node / 1.95x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,304 KB (17.88 MB)** | 36,864 KB (36.00 MB) | 46,680 KB (45.59 MB) | 77,932 KB (76.11 MB) | **4.26x less than Node / 2.01x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,616 KB (15.25 MB)** | 37,632 KB (36.75 MB) | 49,928 KB (48.76 MB) | 86,632 KB (84.60 MB) | **5.55x less than Node / 2.41x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,712 KB (19.25 MB)** | 39,296 KB (38.38 MB) | 49,504 KB (48.34 MB) | 78,568 KB (76.73 MB) | **3.99x less than Node / 1.99x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,080 KB (13.75 MB)** | 38,912 KB (38.00 MB) | 49,652 KB (48.49 MB) | 78,532 KB (76.69 MB) | **5.58x less than Node / 2.76x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,656 KB (22.13 MB)** | 49,152 KB (48.00 MB) | 56,156 KB (54.84 MB) | 84,332 KB (82.36 MB) | **3.72x less than Node / 2.17x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`738.09 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`57.66 us`** total (`1.92 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
